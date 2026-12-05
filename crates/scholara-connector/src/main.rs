//! `scholara-connector`: browser/Word bridge on 127.0.0.1 (Spec 05).
//!
//! Usage: `scholara-connector [--db PATH] [--port 21984] [--bearer TOKEN] [--socket PATH] [--standalone]`
//! Without `--bearer` (or `SCHOLARA_BEARER`), a random token is generated
//! and printed once — pass it to the extension via `Authorization: Bearer`.
//!
//! Single-writer discipline (AGENTS.md §3.2): by default the connector does
//! NOT open `library.sqlite`. It proxies every operation to the running
//! `scholara-d` daemon over the IPC socket, so there is never a second
//! read-write connection. `--standalone` is the explicit opt-out for a
//! connector that is itself the only writer.

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;

fn usage() -> ! {
    eprintln!(
        "usage: scholara-connector [--db PATH] [--port PORT] [--bearer TOKEN] [--socket PATH] [--standalone]"
    );
    std::process::exit(2);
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
    let mut db = std::path::PathBuf::from("./library.sqlite");
    let mut port: u16 = 21984;
    let mut bearer: Option<String> = None;
    let mut socket: Option<PathBuf> = None;
    let mut standalone = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--db" => {
                db = args
                    .next()
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| usage())
            }
            "--port" => {
                port = args
                    .next()
                    .and_then(|p| p.parse().ok())
                    .unwrap_or_else(|| usage());
            }
            "--bearer" => bearer = Some(args.next().unwrap_or_else(|| usage())),
            "--socket" => {
                socket = Some(
                    args.next()
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|| usage()),
                )
            }
            "--standalone" => standalone = true,
            _ => usage(),
        }
    }
    let bearer = bearer
        .or_else(|| std::env::var("SCHOLARA_BEARER").ok())
        .unwrap_or_else(|| {
            let t = scholara_connector::random_bearer();
            eprintln!("generated bearer token (this run only): {t}");
            t
        });

    // Pick the backend: the daemon over IPC (default), or this process as
    // the sole writer (`--standalone`).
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

    let app = scholara_connector::app_with_backend(backend, bearer);
    let listener = tokio::net::TcpListener::bind((IpAddr::from([127, 0, 0, 1]), port))
        .await
        .unwrap_or_else(|e| {
            eprintln!("bind 127.0.0.1:{port}: {e}");
            std::process::exit(1);
        });
    eprintln!("connector on http://127.0.0.1:{port} db={}", db.display());
    if let Err(e) = axum::serve(listener, app).await {
        eprintln!("connector: {e}");
        std::process::exit(1);
    }
}
