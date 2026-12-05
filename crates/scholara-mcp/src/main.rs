//! `scholara-mcp` binary: MCP server over stdio (default).
//!
//! Usage: `scholara-mcp [--db library.sqlite] [--socket PATH] [--standalone]`
//!
//! Single-writer discipline (AGENTS.md §3.2): by default this server does
//! NOT open `library.sqlite`. It proxies every operation to the running
//! `scholara-d` daemon over the IPC socket, so there is never a second
//! read-write connection. `--standalone` is the explicit opt-out for a
//! server that is itself the only writer.

use std::path::PathBuf;
use std::sync::Arc;

fn usage() -> ! {
    eprintln!("usage: scholara-mcp [--db PATH] [--socket PATH] [--standalone]");
    std::process::exit(2);
}

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn default_socket() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("scholara.sock");
    }
    let user = std::env::var("USER").unwrap_or_else(|_| "0".into());
    PathBuf::from(format!("/tmp/scholara-{user}.sock"))
}

#[tokio::main]
async fn main() {
    let mut db = std::path::PathBuf::from("./library.sqlite");
    let mut socket: Option<PathBuf> = None;
    let mut standalone = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--db" => {
                db = args
                    .next()
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| usage());
            }
            "--socket" => {
                socket = Some(
                    args.next()
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|| usage()),
                );
            }
            "--standalone" => standalone = true,
            _ => usage(),
        }
    }

    let backend: Arc<dyn scholara_ipc::backend::LibraryBackend> = if standalone {
        eprintln!(
            "standalone mode: this process is the single writer for {}",
            db.display()
        );
        let engine = Arc::new(scholara_core::AppEngine::open(&db).unwrap_or_else(|e| {
            eprintln!("open db {}: {e}", db.display());
            std::process::exit(1);
        }));
        Arc::new(scholara_ipc::backend::LocalBackend::new(engine))
    } else {
        let sock = socket.unwrap_or_else(default_socket);
        let client = scholara_ipc::Client::connect(&sock).await.unwrap_or_else(|e| {
            eprintln!(
                "no scholara-d listening on {} ({e})\nhint: start the daemon, or pass --standalone to write directly",
                sock.display()
            );
            std::process::exit(1);
        });
        Arc::new(scholara_ipc::backend::IpcBackend::from_client(sock, client))
    };

    if let Err(e) = scholara_mcp::serve_stdio_with_backend(backend).await {
        eprintln!("mcp: {e}");
        std::process::exit(1);
    }
}
