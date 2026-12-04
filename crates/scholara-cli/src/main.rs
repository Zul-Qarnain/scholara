//! `scholara` CLI: list/add/delete/collections + foreground IPC serve.
//!
//! The daemon (`scholara-d`) is the long-running sibling; this CLI is for
//! one-shot commands. RAM discipline: stream output, never buffer tables.

use clap::{Parser, Subcommand};
use scholara_models::{Collection, Item, ItemFilter};
use std::path::PathBuf;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Ultra-lightweight local-first reference manager.
#[derive(Parser)]
#[command(name = "scholara", version)]
struct Cli {
    /// Library database path.
    #[arg(long, global = true, default_value = "./library.sqlite")]
    db: PathBuf,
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
    /// List items (keyset pages as JSON).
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

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let engine = scholara_core::AppEngine::open(&cli.db).unwrap_or_else(|e| {
        eprintln!("open db {}: {e}", cli.db.display());
        std::process::exit(1);
    });
    match cli.cmd {
        Cmd::Serve { socket } => {
            let sock = socket.unwrap_or_else(default_socket);
            eprintln!("scholara serve {} db={}", sock.display(), cli.db.display());
            if let Err(e) = scholara_ipc::serve(&sock, std::sync::Arc::new(engine)).await {
                eprintln!("serve: {e}");
                std::process::exit(1);
            }
        }
        Cmd::List { query, limit } => {
            let filter = ItemFilter {
                query,
                ..Default::default()
            };
            match engine.list_items(None, limit, &filter) {
                Ok(page) => println!("{}", serde_json::to_string_pretty(&page).unwrap()),
                Err(e) => {
                    eprintln!("list: {e}");
                    std::process::exit(1);
                }
            }
        }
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
            match engine.upsert_item(&item) {
                Ok(entry) => println!(
                    "{}",
                    serde_json::json!({"id": item.id, "hlc": entry.hlc, "deep_link": format!("scholara://item/{}", item.id)})
                ),
                Err(e) => {
                    eprintln!("add: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Delete { id } => match engine.delete_item(&id, now_ms()) {
            Ok(entry) => println!("{}", serde_json::json!({"deleted": id, "hlc": entry.hlc})),
            Err(e) => {
                eprintln!("delete: {e}");
                std::process::exit(1);
            }
        },
        Cmd::Collection { name, parent } => {
            let col = Collection {
                id: ulid_id(),
                name,
                parent_id: parent,
            };
            match engine.upsert_collection(&col, now_ms()) {
                Ok(entry) => println!("{}", serde_json::json!({"id": col.id, "hlc": entry.hlc})),
                Err(e) => {
                    eprintln!("collection: {e}");
                    std::process::exit(1);
                }
            }
        }
    }
}

fn ulid_id() -> String {
    ulid::Ulid::new().to_string()
}
