//! `scholara` CLI: list/add/delete/collections + foreground IPC serve.
//!
//! Single-writer discipline (AGENTS.md §3.2): `scholara-d` owns
//! `library.sqlite` for writing. This CLI therefore ROUTES EVERY MUTATION
//! over `scholara-ipc` to the running daemon and never opens a competing
//! read-write connection. `--standalone` is the explicit escape hatch for
//! one-off use with no daemon running — it makes THIS process the sole
//! writer for the library file.
//!
//! Reads are always safe: they open the database READ-ONLY, which does not
//! conflict with the daemon's writer.

use clap::{Parser, Subcommand};
use scholara_models::{Collection, Item, ItemFilter, OpLogEntry, deep_link};
use std::path::{Path, PathBuf};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Ultra-lightweight local-first reference manager.
#[derive(Parser)]
#[command(name = "scholara", version)]
struct Cli {
    /// Library database path.
    #[arg(long, global = true, default_value = "./library.sqlite")]
    db: PathBuf,
    /// IPC socket of the running `scholara-d` daemon.
    #[arg(long, global = true)]
    socket: Option<PathBuf>,
    /// Write directly to the database instead of routing through the daemon.
    ///
    /// Use this ONLY when no `scholara-d` is running: it makes this process
    /// the single writer for the library file.
    #[arg(long, global = true)]
    standalone: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the IPC daemon in the foreground (same as `scholara-d`).
    Serve {
        /// Socket path (default: $XDG_RUNTIME_DIR/scholara.sock or /tmp).
        #[arg(long)]
        socket: Option<PathBuf>,
    },
    /// List items (keyset pages as JSON). Read-only.
    List {
        #[arg(long)]
        query: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Add a paper stub.
    Add {
        title: String,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        year: Option<i32>,
    },
    /// Soft-delete an item (tombstone + op_log).
    Delete { id: String },
    /// Upsert a collection.
    Collection {
        name: String,
        #[arg(long)]
        parent: Option<String>,
    },
}

/// Where a mutation is routed.
enum Writer {
    /// Routed to the running daemon over IPC — the daemon is the single writer.
    Daemon(scholara_ipc::Client),
    /// This process is the single writer (explicit `--standalone`).
    Local(scholara_core::AppEngine),
}

impl Writer {
    async fn upsert_item(&mut self, item: &Item) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request("library.upsert", serde_json::json!({ "item": item }))
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e.upsert_item(item).map_err(|e| e.to_string()),
        }
    }

    async fn delete_item(&mut self, id: &str, now_millis: i64) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.delete",
                        serde_json::json!({ "id": id, "now_millis": now_millis }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e.delete_item(id, now_millis).map_err(|e| e.to_string()),
        }
    }

    async fn upsert_collection(
        &mut self,
        col: &Collection,
        now_millis: i64,
    ) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.collections.upsert",
                        serde_json::json!({ "collection": col, "now_millis": now_millis }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e
                .upsert_collection(col, now_millis)
                .map_err(|e| e.to_string()),
        }
    }
}

/// Everything the command handlers need, split out of `Cli` so the
/// subcommand's own fields can be moved without borrowing the whole CLI.
struct Ctx {
    db: PathBuf,
    socket: Option<PathBuf>,
    standalone: bool,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn default_socket() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("scholara.sock");
    }
    let user = std::env::var("USER").unwrap_or_else(|_| "0".into());
    PathBuf::from(format!("/tmp/scholara-{user}.sock"))
}

/// Connect to the running daemon, with an actionable error when it is down.
async fn connect_daemon(sock: &Path, db: &Path) -> Result<scholara_ipc::Client, String> {
    match scholara_ipc::Client::connect(sock).await {
        Ok(c) => Ok(c),
        Err(e) => Err(format!(
            "no scholara-d listening on {} ({e})\n\
             hint: start the daemon with `scholara-d --db {}`, or pass --standalone to write directly",
            sock.display(),
            db.display()
        )),
    }
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let Cli {
        db,
        socket,
        standalone,
        cmd,
    } = cli;
    let ctx = Ctx {
        db,
        socket,
        standalone,
    };
    match cmd {
        // `serve` IS the daemon: it owns the write connection by definition.
        Cmd::Serve { socket } => {
            let sock = socket.unwrap_or_else(default_socket);
            let engine = scholara_core::AppEngine::open(&ctx.db).unwrap_or_else(|e| {
                eprintln!("open db {}: {e}", ctx.db.display());
                std::process::exit(1);
            });
            eprintln!("scholara serve {} db={}", sock.display(), ctx.db.display());
            if let Err(e) = scholara_ipc::serve(&sock, std::sync::Arc::new(engine)).await {
                eprintln!("serve: {e}");
                std::process::exit(1);
            }
        }
        // Reads are read-only: never conflicts with the daemon's writer.
        Cmd::List { query, limit } => {
            let filter = ItemFilter {
                query,
                ..Default::default()
            };
            // With an explicit socket the daemon serves the read too: it owns
            // the library file, so it knows what the other writers see.
            if let Some(sock) = ctx.socket.clone() {
                let mut client = match connect_daemon(&sock, &ctx.db).await {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1);
                    }
                };
                let page = client
                    .request(
                        "library.list",
                        serde_json::json!({ "limit": limit, "filter": filter }),
                    )
                    .await
                    .unwrap_or_else(|e| {
                        eprintln!("list: {e}");
                        std::process::exit(1);
                    });
                println!("{}", serde_json::to_string_pretty(&page).unwrap());
                return;
            }
            let engine = scholara_core::AppEngine::open_ro(&ctx.db).unwrap_or_else(|e| {
                eprintln!(
                    "open db {} read-only: {e}\nhint: create it first with `scholara-d --db {}`",
                    ctx.db.display(),
                    ctx.db.display()
                );
                std::process::exit(1);
            });
            match engine.list_items(None, limit, &filter) {
                Ok(page) => println!("{}", serde_json::to_string_pretty(&page).unwrap()),
                Err(e) => {
                    eprintln!("list: {e}");
                    std::process::exit(1);
                }
            }
        }
        // Mutations: route through the daemon unless --standalone.
        Cmd::Add { title, kind, year } => {
            let item_type = match kind.as_deref() {
                None => scholara_models::ItemType::Preprint,
                Some(s) => match s.parse() {
                    Ok(t) => t,
                    Err(_) => {
                        eprintln!("bad --kind (try preprint, journal_article, book)");
                        std::process::exit(2);
                    }
                },
            };
            let mut item = Item::new(item_type, &title, now_ms()).unwrap_or_else(|e| {
                eprintln!("add: {e}");
                std::process::exit(2);
            });
            item.year = year;
            let mut writer = open_writer(&ctx).await;
            match writer.upsert_item(&item).await {
                Ok(entry) => println!(
                    "{}",
                    serde_json::json!({"id": item.id, "hlc": entry.hlc, "deep_link": deep_link(&item.id)})
                ),
                Err(e) => {
                    eprintln!("add: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Delete { id } => {
            let mut writer = open_writer(&ctx).await;
            match writer.delete_item(&id, now_ms()).await {
                Ok(entry) => println!("{}", serde_json::json!({"deleted": id, "hlc": entry.hlc})),
                Err(e) => {
                    eprintln!("delete: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Collection { name, parent } => {
            let col = Collection {
                id: ulid_id(),
                name,
                parent_id: parent,
            };
            let mut writer = open_writer(&ctx).await;
            match writer.upsert_collection(&col, now_ms()).await {
                Ok(entry) => println!("{}", serde_json::json!({"id": col.id, "hlc": entry.hlc})),
                Err(e) => {
                    eprintln!("collection: {e}");
                    std::process::exit(1);
                }
            }
        }
    }
}

/// Build the mutation writer: the daemon over IPC, or this process when
/// `--standalone` says it is the only writer.
async fn open_writer(ctx: &Ctx) -> Writer {
    if ctx.standalone {
        let engine = scholara_core::AppEngine::open(&ctx.db).unwrap_or_else(|e| {
            eprintln!("open db {}: {e}", ctx.db.display());
            std::process::exit(1);
        });
        eprintln!(
            "standalone mode: this process is the single writer for {}",
            ctx.db.display()
        );
        return Writer::Local(engine);
    }
    let sock = ctx.socket.clone().unwrap_or_else(default_socket);
    match connect_daemon(&sock, &ctx.db).await {
        Ok(c) => Writer::Daemon(c),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

fn ulid_id() -> String {
    ulid::Ulid::new().to_string()
}
