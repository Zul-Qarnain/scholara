//! Backup/restore, themes and multi-delete through the CLI.
//!
//! Everything runs against a scratch library and an explicit
//! `--settings` file, with fake example papers only.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "scholara-backup-theme-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Cli {
    bin: &'static str,
    db: PathBuf,
    settings: PathBuf,
}

impl Cli {
    fn run(&self, args: &[&str]) -> (bool, String, String) {
        self.run_with(&["--standalone"], args)
    }

    fn run_with(&self, mode: &[&str], args: &[&str]) -> (bool, String, String) {
        let out = Command::new(self.bin)
            .args([
                "--db",
                self.db.to_str().unwrap(),
                "--settings",
                self.settings.to_str().unwrap(),
            ])
            .args(mode)
            .args(args)
            .output()
            .expect("run scholara");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn add(&self, title: &str) -> String {
        let (ok, stdout, stderr) = self.run(&["add", title, "--tag", "example"]);
        assert!(ok, "add {title} failed: {stderr}");
        let start = stdout.find(r#""id":""#).expect("add id") + 6;
        let rest = &stdout[start..];
        rest[..rest.find('"').expect("id quoted")].to_string()
    }
}

#[test]
fn backup_restore_and_theme_round_trip() {
    let dir = scratch("round-trip");
    let cli = Cli {
        bin: env!("CARGO_BIN_EXE_scholara"),
        db: dir.join("library.sqlite"),
        settings: dir.join("settings.json"),
    };
    let keep = cli.add("Example Paper One");
    let _second = cli.add("Example Paper Two");
    let (ok, _, stderr) = cli.run(&["collection", "create", "Examples"]);
    assert!(ok, "collection: {stderr}");

    // Theme: export a built-in, rename it, import, apply, list, delete.
    let theme_file = dir.join("sunset.json");
    let (ok, _, stderr) = cli.run(&["theme", "export", "Ink", theme_file.to_str().unwrap()]);
    assert!(ok, "theme export: {stderr}");
    let text = std::fs::read_to_string(&theme_file).unwrap();
    assert!(text.contains(r#""name": "Ink""#), "got: {text}");
    std::fs::write(&theme_file, text.replace(r#""Ink""#, r#""Sunset Example""#)).unwrap();
    let (ok, stdout, stderr) = cli.run(&["theme", "import", theme_file.to_str().unwrap()]);
    assert!(ok, "theme import: {stderr}");
    assert!(stdout.contains("Sunset Example"), "got: {stdout}");
    let (ok, _, stderr) = cli.run(&["theme", "apply", "Sunset Example"]);
    assert!(ok, "theme apply: {stderr}");
    let (ok, stdout, _) = cli.run(&["theme", "list"]);
    assert!(ok);
    assert!(stdout.contains("Sunset Example"), "got: {stdout}");
    assert!(stdout.contains(r#""active": true"#), "got: {stdout}");
    let settings_text = std::fs::read_to_string(&cli.settings).unwrap();
    assert!(
        settings_text.contains(r#""active_custom_theme": "Sunset Example""#),
        "got: {settings_text}"
    );
    assert!(settings_text.contains(r#""custom_themes""#));

    // Backup, then wipe the paper and the theme selection.
    let archive = dir.join("backup.zip");
    let (ok, stdout, stderr) = cli.run(&["backup", archive.to_str().unwrap()]);
    assert!(ok, "backup: {stderr}");
    assert!(
        stdout.contains(r#""settings_included": true"#),
        "got: {stdout}"
    );
    let (ok, _, stderr) = cli.run(&["delete", &keep]);
    assert!(ok, "delete: {stderr}");
    let (ok, _, stderr) = cli.run(&["delete-permanent", &keep]);
    assert!(ok, "purge: {stderr}");
    let (ok, _, stderr) = cli.run(&["theme", "apply", "Parchment"]);
    assert!(ok, "apply parchment: {stderr}");

    // Restore needs --yes, and says what it would do without it.
    let (ok, _, stderr) = cli.run(&["restore", archive.to_str().unwrap()]);
    assert!(!ok, "restore without --yes must refuse");
    assert!(stderr.contains("--yes"), "got: {stderr}");

    let (ok, stdout, stderr) = cli.run(&["restore", archive.to_str().unwrap(), "--yes"]);
    assert!(ok, "restore: {stderr}");
    assert!(stdout.contains("safety_db"), "got: {stdout}");
    assert!(stdout.contains("pre-restore"), "got: {stdout}");

    let (ok, stdout, _) = cli.run(&["list"]);
    assert!(ok);
    assert!(stdout.contains("Example Paper One"), "got: {stdout}");
    assert!(stdout.contains("Example Paper Two"), "got: {stdout}");
    let (ok, stdout, _) = cli.run(&["theme", "list"]);
    assert!(ok);
    // The restored settings make Sunset Example active again.
    let sunset = stdout.find("Sunset Example").expect("custom theme back");
    assert!(
        stdout[sunset..].contains(r#""active": true"#),
        "got: {stdout}"
    );

    // Deleting the active custom theme falls back to a built-in, and
    // built-ins themselves cannot be deleted.
    let (ok, _, stderr) = cli.run(&["theme", "delete", "Midnight"]);
    assert!(!ok, "deleted a built-in: {stderr}");
    let (ok, _, stderr) = cli.run(&["theme", "delete", "Sunset Example"]);
    assert!(ok, "theme delete: {stderr}");
    let (ok, stdout, _) = cli.run(&["theme", "list"]);
    assert!(ok);
    assert!(!stdout.contains("Sunset Example"), "got: {stdout}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn multi_delete_reports_each_paper() {
    let dir = scratch("multi-delete");
    let cli = Cli {
        bin: env!("CARGO_BIN_EXE_scholara"),
        db: dir.join("library.sqlite"),
        settings: dir.join("settings.json"),
    };
    let a = cli.add("Example A");
    let b = cli.add("Example B");
    let (ok, stdout, stderr) = cli.run(&["delete", &a, "ghost-id", &b]);
    assert!(!ok, "a ghost id must fail the command: {stdout} {stderr}");
    assert!(stdout.contains(&a) && stdout.contains(&b), "got: {stdout}");
    assert!(stdout.contains("ghost-id"), "got: {stdout}");
    let (ok, stdout, _) = cli.run(&["trash", "--count"]);
    assert!(ok);
    assert!(stdout.contains(r#""trash":2"#), "got: {stdout}");
    // Restore still works per paper afterwards.
    let (ok, _, stderr) = cli.run(&["restore", &a]);
    assert!(ok, "restore paper: {stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn backup_and_restore_route_through_the_daemon() {
    let dir = scratch("daemon");
    let cli = Cli {
        bin: env!("CARGO_BIN_EXE_scholara"),
        db: dir.join("library.sqlite"),
        settings: dir.join("settings.json"),
    };
    let keep = cli.add("Daemon Example Paper");
    let socket = dir.join("scholara.sock");
    let daemon = Daemon(
        Command::new(cli.bin)
            .args([
                "--db",
                cli.db.to_str().unwrap(),
                "serve",
                "--socket",
                socket.to_str().unwrap(),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn daemon"),
    );
    // Wait for the daemon to accept: on Windows the socket is a named
    // pipe with no filesystem entry, so poll the IPC instead.
    let mut up = false;
    for _ in 0..100 {
        let (ok, _, _) = cli.run_with(&["--socket", socket.to_str().unwrap()], &["list"]);
        if ok {
            up = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(up, "daemon socket never appeared");
    let via_daemon = ["--socket", socket.to_str().unwrap()];

    let archive = dir.join("daemon-backup.zip");
    let (ok, stdout, stderr) = cli.run_with(&via_daemon, &["backup", archive.to_str().unwrap()]);
    assert!(ok, "daemon backup: {stderr}");
    assert!(archive.is_file(), "got: {stdout}");

    // Standalone restore is refused while the daemon listens.
    let (ok, _, stderr) = cli.run_with(
        &["--standalone", "--socket", socket.to_str().unwrap()],
        &["restore", archive.to_str().unwrap(), "--yes"],
    );
    assert!(!ok, "standalone restore raced the daemon");
    assert!(stderr.contains("daemon"), "got: {stderr}");

    // Delete through the daemon, then restore through it: the paper
    // comes back and the daemon keeps serving.
    let (ok, _, stderr) = cli.run_with(&via_daemon, &["delete", &keep]);
    assert!(ok, "daemon delete: {stderr}");
    let (ok, _, stderr) = cli.run_with(&via_daemon, &["delete-permanent", &keep]);
    assert!(ok, "daemon purge: {stderr}");
    let (ok, stdout, stderr) = cli.run_with(
        &via_daemon,
        &["restore", archive.to_str().unwrap(), "--yes"],
    );
    assert!(ok, "daemon restore: {stderr}");
    assert!(stdout.contains("safety_db"), "got: {stdout}");
    let (ok, stdout, stderr) = cli.run_with(&via_daemon, &["list"]);
    assert!(ok, "list after restore: {stderr}");
    assert!(stdout.contains("Daemon Example Paper"), "got: {stdout}");

    drop(daemon);
    let _ = std::fs::remove_dir_all(&dir);
}

fn _unused(_: &Path) {}
