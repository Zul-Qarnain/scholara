//! `scholara-desktop`: the native GPUI window.
//!
//! Usage: `scholara-desktop [--db <path>]`
//!
//! `--db` points at a `library.sqlite` file. It defaults to `$SCHOLARA_DB`,
//! then to `./library.sqlite` — the same default the CLI and the daemon use.
//! The app opens the library READ-ONLY; `scholara-d` remains the single writer
//! and is started automatically when nobody is listening on its socket.

// A release build on Windows is a GUI app: no console window pops up behind
// the desktop window. Debug builds keep the console for logs and panics.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gpui::{App, AppContext, Bounds, SharedString, WindowBounds, px};
use gpui_component as gpui_comp;
use scholara_ui::app::{AppFonts, ScholaraApp};
use scholara_ui::socket_path;

/// AGENTS.md §3.4: every binary uses mimalloc.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// How long the app waits for a freshly started daemon to answer.
const DAEMON_START_TIMEOUT: Duration = Duration::from_secs(2);

/// How often the app checks whether the daemon came up.
const DAEMON_POLL_INTERVAL: Duration = Duration::from_millis(50);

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
    let (db_path, pdf_path) = parse_args();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // `scholara-d` owns the library file for writing; the app only reads it
    // and sends its mutations over IPC. When no daemon is listening, the app
    // starts one, so the first mutation does not fail with a connection
    // error. A failure here is reported in the status line, not fatal.
    let daemon_note = ensure_daemon(&db_path);

    let db_path = db_path.clone();
    let pdf_path = pdf_path.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_comp::init(cx);
        // The scheme the user picked last time. It is applied before the
        // window opens, so the app never flashes the wrong colours; the
        // default is the dark-slate scheme of docs/app-ui-mockup.png.
        let saved = scholara_ui::settings::load();
        match saved.active_custom() {
            Some(custom) => {
                scholara_ui::theme::set_active_custom_theme(custom);
            }
            None => scholara_ui::theme::set_active_theme(saved.theme),
        }
        gpui_comp::theme::Theme::change(scholara_ui::theme::component_theme_mode(), None, cx);
        let fonts = resolve_fonts(cx);

        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                gpui::Point::default(),
                gpui::size(px(1440.), px(900.)),
            ))),
            // Issue #17: the sidebar (248px) and inspector (340px) hold
            // their width, so below ~1024px the centre pane was crushed
            // to nothing. 1024x640 leaves it ~436px and keeps the top
            // bar, tab strip and a few cards usable. `window_min_size`
            // is the pinned gpui-pre 0.3.14 `WindowOptions` field.
            window_min_size: Some(gpui::size(px(1024.), px(640.))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(format!("Scholara {}", env!("CARGO_PKG_VERSION")).into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                let mut app =
                    ScholaraApp::new(db_path.clone(), fonts.clone(), pdf_path.clone(), window, cx);
                if let Some(note) = daemon_note.clone() {
                    app.set_status_message(note, cx);
                }
                app
            })
        })
        .map_err(|e| anyhow::anyhow!("failed to open the Scholara window: {e}"))
        .expect("the Scholara window could not be opened");
    });

    Ok(())
}

/// Make sure the single-writer daemon is running.
///
/// The desktop app never opens `library.sqlite` for writing (AGENTS.md §3.2):
/// `scholara-d` owns it. When nobody is listening on the daemon socket, the
/// app starts the daemon as a detached child process with the same `--db`
/// path and waits for it to answer, so the first mutation does not race the
/// daemon's start-up.
///
/// Returns the message to show in the status line when the daemon could not
/// be reached; `None` when it is running.
fn ensure_daemon(db_path: &Path) -> Option<String> {
    let socket = socket_path();
    if daemon_is_listening(&socket) {
        return None;
    }

    let program = daemon_program();
    let mut command = Command::new(&program);
    command
        .arg("--db")
        .arg(db_path)
        .arg("--socket")
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // The daemon outlives the app and must not share the app's terminal: it
    // gets its own process group, so a Ctrl+C in the terminal does not take
    // it down with the app.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    // Windows: scholara-d is a console binary, and the desktop app is a GUI
    // (release builds set `windows_subsystem = "windows"` above), so spawning
    // it normally would flash a console window behind the app. CREATE_NO_WINDOW
    // keeps the daemon invisible; its stdio is already nulled.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            return Some(format!(
                "Could not start {}: {e}. Run `scholara-d --db {}` — changes fail until the daemon runs.",
                program.display(),
                db_path.display()
            ));
        }
    };
    // Reap the daemon when it exits, so a daemon that dies right away does
    // not leave a zombie behind.
    std::thread::spawn(move || {
        let _ = child.wait();
    });

    // Wait for the daemon to answer, so the first mutation does not race its
    // start-up.
    let deadline = Instant::now() + DAEMON_START_TIMEOUT;
    while Instant::now() < deadline {
        if daemon_is_listening(&socket) {
            return None;
        }
        std::thread::sleep(DAEMON_POLL_INTERVAL);
    }
    Some(format!(
        "The Scholara daemon did not answer on {}. Changes fail until `scholara-d --db {}` runs.",
        socket.display(),
        db_path.display()
    ))
}

/// Whether a daemon is listening on the socket.
///
/// The socket file can be left behind by a daemon that died, so the
/// connection is what decides. The IPC client maps the path to the
/// platform endpoint (Unix socket, Windows named pipe), so the same probe
/// works on every desktop OS.
fn daemon_is_listening(socket: &Path) -> bool {
    scholara_ipc::is_listening(socket)
}

/// The `scholara-d` binary to start.
///
/// The daemon is built from the same workspace as the desktop app, so it
/// sits next to the desktop binary; when it is not there, `scholara-d` is
/// looked up on `PATH`.
///
/// `SCHOLARA_DAEMON` overrides all of that. A packaged build uses it: an
/// AppImage runs from a temporary FUSE mount, and a daemon started from
/// there keeps that mount alive for as long as it runs, which would pin
/// `/tmp/.mount_*` open and stop the image from being removed.
fn daemon_program() -> PathBuf {
    if let Some(path) = std::env::var_os("SCHOLARA_DAEMON") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return path;
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for name in ["scholara-d", "scholara-d.exe"] {
            let sibling = dir.join(name);
            if sibling.is_file() {
                return sibling;
            }
        }
    }
    PathBuf::from("scholara-d")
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

/// `--db <path>` (else `$SCHOLARA_DB`, else `./library.sqlite`) and the
/// optional `--pdf <path>` to open in the centre workspace.
fn parse_args() -> (PathBuf, Option<PathBuf>) {
    let mut db_path = std::env::var_os("SCHOLARA_DB")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./library.sqlite"));
    let mut pdf_path = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => {
                if let Some(path) = args.next() {
                    db_path = PathBuf::from(path);
                }
            }
            "--pdf" => {
                if let Some(path) = args.next() {
                    pdf_path = Some(PathBuf::from(path));
                }
            }
            other if other.starts_with("--db=") => {
                db_path = PathBuf::from(&other["--db=".len()..]);
            }
            other if other.starts_with("--pdf=") => {
                pdf_path = Some(PathBuf::from(&other["--pdf=".len()..]));
            }
            "--help" | "-h" => {
                println!("scholara-desktop [--db <path>] [--pdf <path>]");
                std::process::exit(0);
            }
            _ => {}
        }
    }
    (db_path, pdf_path)
}
