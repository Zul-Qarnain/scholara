//! `scholara-desktop`: the native GPUI window.
//!
//! Usage: `scholara-desktop [--db <path>]`
//!
//! `--db` points at a `library.sqlite` file. It defaults to `$SCHOLARA_DB`,
//! then to `./library.sqlite` — the same default the CLI and the daemon use.
//! The app opens the library READ-ONLY; `scholara-d` remains the single writer.

use std::path::PathBuf;

use gpui::{App, AppContext, Bounds, SharedString, WindowBounds, px};
use gpui_component as gpui_comp;
use scholara_ui::app::{AppFonts, ScholaraApp};

/// AGENTS.md §3.4: every binary uses mimalloc.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// UI families, best first. The first one that is installed wins.
const UI_FONT_CANDIDATES: &[&str] = &[
    "Inter",
    "Ubuntu",
    "Noto Sans",
    "DejaVu Sans",
    "Liberation Sans",
    "Segoe UI",
    "Helvetica",
    "Arial",
];

/// Monospace families, best first.
const MONO_FONT_CANDIDATES: &[&str] = &[
    "JetBrains Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "SF Mono",
    "Menlo",
    "Consolas",
    "Courier New",
];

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
        // The shell is dark slate (docs/app-ui-mockup.png); the component
        // library defaults to a light theme.
        gpui_comp::theme::Theme::change(gpui_comp::theme::ThemeMode::Dark, None, cx);
        let fonts = resolve_fonts(cx);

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
            cx.new(|cx| ScholaraApp::new(db_path.clone(), fonts.clone(), window, cx))
        })
        .map_err(|e| anyhow::anyhow!("failed to open the Scholara window: {e}"))
        .expect("the Scholara window could not be opened");
    });

    Ok(())
}

/// Pick the UI and monospace families that this machine actually has.
///
/// GPUI resolves `.SystemUIFont` through the platform text system and warns
/// (then draws nothing) when it cannot map it to an installed family — the
/// usual case in a bare container. Asking the text system what is installed
/// and naming a concrete family keeps the window painted everywhere.
fn resolve_fonts(cx: &mut App) -> AppFonts {
    let installed = cx.text_system().all_font_names();
    let pick = |candidates: &[&str]| -> Option<SharedString> {
        candidates
            .iter()
            .find(|candidate| {
                installed
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(candidate))
            })
            .map(|candidate| SharedString::from(*candidate))
    };

    let ui = pick(UI_FONT_CANDIDATES).unwrap_or_else(|| SharedString::from("DejaVu Sans"));
    let mono = pick(MONO_FONT_CANDIDATES).unwrap_or_else(|| SharedString::from("DejaVu Sans Mono"));

    // The component library draws with the theme's families.
    gpui_comp::theme::Theme::update(cx, |theme| {
        theme.font_family = ui.clone();
        theme.mono_font_family = mono.clone();
    });

    AppFonts { ui, mono }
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
