//! `scholara-desktop`: the native GPUI window.
//!
//! Usage: `scholara-desktop [--db <path>]`
//!
//! `--db` points at a `library.sqlite` file. It defaults to `$SCHOLARA_DB`,
//! then to `./library.sqlite` — the same default the CLI and the daemon use.
//! The app opens the library READ-ONLY; `scholara-d` remains the single writer.

use std::path::PathBuf;

use gpui::{App, AppContext, Bounds, WindowBounds, px};
use gpui_component as gpui_comp;
use scholara_ui::app::ScholaraApp;

/// AGENTS.md §3.4: every binary uses mimalloc.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> anyhow::Result<()> {
    let db_path = parse_args();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let db_path = db_path.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_comp::init(cx);

        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                gpui::Point::default(),
                gpui::size(px(1440.), px(900.)),
            ))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(format!("Scholara {}", env!("CARGO_PKG_VERSION")).into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        cx.open_window(options, |window, cx| {
            cx.new(|cx| ScholaraApp::new(db_path.clone(), window, cx))
        })
        .map_err(|e| anyhow::anyhow!("failed to open the Scholara window: {e}"))
        .expect("the Scholara window could not be opened");
    });

    Ok(())
}

/// `--db <path>`, else `$SCHOLARA_DB`, else `./library.sqlite`.
fn parse_args() -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => {
                if let Some(path) = args.next() {
                    return PathBuf::from(path);
                }
            }
            other if other.starts_with("--db=") => {
                return PathBuf::from(&other["--db=".len()..]);
            }
            "--help" | "-h" => {
                println!("scholara-desktop [--db <path>]");
                std::process::exit(0);
            }
            _ => {}
        }
    }
    std::env::var_os("SCHOLARA_DB")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./library.sqlite"))
}
