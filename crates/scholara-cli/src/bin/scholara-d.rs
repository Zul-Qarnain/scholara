//! `scholara-d`: the single-writer daemon. Owns `library.sqlite`, serves the
//! IPC socket, and (via `scholara-mcp` sidecar) the MCP tools. Only ONE
//! `scholara-d` may run per library file.

use clap::Parser;
use std::path::PathBuf;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Scholara single-writer daemon.
#[derive(Parser)]
#[command(name = "scholara-d", version)]
struct Args {
    /// Library database path.
    #[arg(long, default_value = "./library.sqlite")]
    db: PathBuf,
    /// Socket path (default: $XDG_RUNTIME_DIR/scholara.sock or /tmp).
    #[arg(long)]
    socket: Option<PathBuf>,
}

fn default_socket() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("scholara.sock");
    }
    let user = std::env::var("USER").unwrap_or_else(|_| "0".into());
    PathBuf::from(format!("/tmp/scholara-{user}.sock"))
}

fn main() {
    // Windows gives the main thread a 1 MiB stack; the CLI dispatch +
    // engine call chain (add-by-identifier, PDF identification, sync)
    // overflows it in debug builds. Run on a worker thread with a
    // generous stack, like rustc itself does.
    let child = std::thread::Builder::new()
        .name("scholara-main".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime")
                .block_on(run());
        })
        .expect("spawn main thread");
    if child.join().is_err() {
        std::process::exit(1);
    }
}

async fn run() {
    let args = Args::parse();
    let sock = args.socket.unwrap_or_else(default_socket);
    let engine = scholara_core::AppEngine::open(&args.db).unwrap_or_else(|e| {
        eprintln!("open db {}: {e}", args.db.display());
        std::process::exit(1);
    });
    eprintln!(
        "scholara-d ready socket={} db={}",
        sock.display(),
        args.db.display()
    );
    if let Err(e) = scholara_ipc::serve(&sock, std::sync::Arc::new(engine)).await {
        eprintln!("scholara-d: {e}");
        std::process::exit(1);
    }
}
