//! `scholara-connector`: browser/Word bridge on 127.0.0.1 (Spec 05).
//!
//! Usage: `scholara-connector [--db PATH] [--port 21984] [--bearer TOKEN]`
//! Without `--bearer` (or `SCHOLARA_BEARER`), a random token is generated
//! and printed once — pass it to the extension via `Authorization: Bearer`.

use std::net::IpAddr;
use std::sync::Arc;

fn usage() -> ! {
    eprintln!("usage: scholara-connector [--db PATH] [--port PORT] [--bearer TOKEN]");
    std::process::exit(2);
}

#[tokio::main]
async fn main() {
    let mut db = std::path::PathBuf::from("./library.sqlite");
    let mut port: u16 = 21984;
    let mut bearer: Option<String> = None;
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
    let engine = Arc::new(scholara_core::AppEngine::open(&db).unwrap_or_else(|e| {
        eprintln!("open db {}: {e}", db.display());
        std::process::exit(1);
    }));
    let app = scholara_connector::app(engine, bearer);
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
