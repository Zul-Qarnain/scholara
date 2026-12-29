//! The trash through the CLI: delete -> trash -> restore, and
//! delete -> delete-permanent (alias `purge`). Standalone mode stands
//! in for the daemon (this process is the sole writer), as in the
//! other CLI tests; the IPC methods themselves are covered in
//! `scholara-ipc`.

use std::process::Command;

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("scholara-trash-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(bin: &str, db: &std::path::Path, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(bin)
        .args(["--db", db.to_str().unwrap(), "--standalone"])
        .args(args)
        .output()
        .expect("run scholara");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The `"id":"…"` of a compact-JSON `add` reply.
fn added_id(stdout: &str) -> String {
    let start = stdout.find(r#""id":""#).expect("add reply carries an id") + 6;
    let rest = &stdout[start..];
    rest[..rest.find('"').expect("id is quoted")].to_string()
}

#[test]
fn delete_trash_restore_and_purge_round_trip() {
    let dir = scratch("round-trip");
    let db = dir.join("library.sqlite");
    let bin = env!("CARGO_BIN_EXE_scholara");

    let (ok, stdout, stderr) = run(
        bin,
        &db,
        &[
            "add",
            "A Paper About Widgets",
            "--year",
            "2024",
            "--author",
            "Doe, Jane",
        ],
    );
    assert!(ok, "add failed: {stderr}");
    let id = added_id(&stdout);

    // Permanent delete is trash-only: a live item is refused.
    let (ok, _, stderr) = run(bin, &db, &["delete-permanent", &id]);
    assert!(!ok, "purged a live item");
    assert!(stderr.contains("not in the trash"), "got: {stderr}");

    // Delete moves it to the trash: gone from `list`, present in `trash`.
    let (ok, _, stderr) = run(bin, &db, &["delete", &id]);
    assert!(ok, "delete failed: {stderr}");
    let (ok, stdout, _) = run(bin, &db, &["list"]);
    assert!(ok);
    assert!(!stdout.contains("Widgets"), "still listed: {stdout}");
    let (ok, stdout, stderr) = run(bin, &db, &["trash"]);
    assert!(ok, "trash failed: {stderr}");
    assert!(stdout.contains("A Paper About Widgets"), "got: {stdout}");
    assert!(stdout.contains(&id), "got: {stdout}");
    assert!(stdout.contains("Doe"), "got: {stdout}");

    // Restore brings it back; the trash empties.
    let (ok, stdout, stderr) = run(bin, &db, &["restore", &id]);
    assert!(ok, "restore failed: {stderr}");
    assert!(stdout.contains(r#""restored""#), "got: {stdout}");
    let (ok, stdout, _) = run(bin, &db, &["list"]);
    assert!(ok);
    assert!(stdout.contains("A Paper About Widgets"), "got: {stdout}");
    let (ok, stdout, _) = run(bin, &db, &["trash"]);
    assert!(ok);
    assert!(!stdout.contains("Widgets"), "trash not empty: {stdout}");

    // Restoring a live item errors instead of silently succeeding.
    let (ok, _, _) = run(bin, &db, &["restore", &id]);
    assert!(!ok, "restored a live item");

    // Delete again, then purge via the alias: gone for good.
    let (ok, _, stderr) = run(bin, &db, &["delete", &id]);
    assert!(ok, "second delete failed: {stderr}");
    let (ok, stdout, stderr) = run(bin, &db, &["purge", &id]);
    assert!(ok, "purge failed: {stderr}");
    assert!(stdout.contains(r#""deleted_permanent""#), "got: {stdout}");
    let (ok, stdout, _) = run(bin, &db, &["trash"]);
    assert!(ok);
    assert!(!stdout.contains("Widgets"), "still in trash: {stdout}");
    let (ok, _, _) = run(bin, &db, &["restore", &id]);
    assert!(!ok, "restored a purged item");
}
