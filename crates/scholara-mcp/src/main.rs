//! `scholara-mcp` binary: MCP server over stdio (default).
//!
//! Usage: `scholara-mcp [--db library.sqlite]`

use std::sync::Arc;

fn usage() -> ! {
    eprintln!("usage: scholara-mcp [--db PATH]");
    std::process::exit(2);
}

#[tokio::main]
async fn main() {
    let mut db = std::path::PathBuf::from("./library.sqlite");
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--db" {
            db = args
                .next()
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| usage());
        } else {
            usage();
        }
    }
    let engine = Arc::new(scholara_core::AppEngine::open(&db).unwrap_or_else(|e| {
        eprintln!("open db {}: {e}", db.display());
        std::process::exit(1);
    }));
    if let Err(e) = scholara_mcp::serve_stdio(engine).await {
        eprintln!("mcp: {e}");
        std::process::exit(1);
    }
}
