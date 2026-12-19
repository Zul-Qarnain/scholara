//! Two libraries over a shared folder: the group converges.
//!
//! The CLI is the single writer here (`--standalone`), so the exchange
//! happens in this process.

use std::process::Command;

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("scholara-cli-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_group_over_a_shared_folder() {
    let dir = scratch("group");
    let group = dir.join("group");
    let alice = dir.join("alice.sqlite");
    let bob = dir.join("bob.sqlite");
    let bin = env!("CARGO_BIN_EXE_scholara");

    let run = |args: &[&str]| -> (bool, String, String) {
        let out = Command::new(bin).args(args).output().expect("run scholara");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    let (ok, _, err) = run(&[
        "--db",
        alice.to_str().unwrap(),
        "--standalone",
        "add",
        "Group Paper",
        "--kind",
        "preprint",
    ]);
    assert!(ok, "add failed: {err}");

    // Alice pushes to the group.
    let (ok, out, err) = run(&[
        "--db",
        alice.to_str().unwrap(),
        "--standalone",
        "sync",
        group.to_str().unwrap(),
        "--transport",
        "folder",
    ]);
    assert!(ok, "sync failed: {err}");
    let value: serde_json::Value = serde_json::from_str(&out).expect("the sync prints json");
    assert_eq!(value["transport"], "folder");
    assert_eq!(value["exported"], 1, "got: {out}");

    // Bob pulls it in.
    let (ok, out, err) = run(&[
        "--db",
        bob.to_str().unwrap(),
        "--standalone",
        "sync",
        group.to_str().unwrap(),
        "--transport",
        "folder",
    ]);
    assert!(ok, "sync failed: {err}");
    let value: serde_json::Value = serde_json::from_str(&out).expect("the sync prints json");
    assert_eq!(value["applied"], 1, "got: {out}");

    // The paper is in Bob's library.
    let (ok, out, err) = run(&["--db", bob.to_str().unwrap(), "--standalone", "list"]);
    assert!(ok, "list failed: {err}");
    assert!(out.contains("Group Paper"), "got: {out}");

    // A second exchange changes nothing.
    let (ok, out, err) = run(&[
        "--db",
        bob.to_str().unwrap(),
        "--standalone",
        "sync",
        group.to_str().unwrap(),
        "--transport",
        "folder",
    ]);
    assert!(ok, "sync failed: {err}");
    let value: serde_json::Value = serde_json::from_str(&out).expect("the sync prints json");
    assert_eq!(value["exported"], 0, "got: {out}");
    assert_eq!(value["applied"], 0, "got: {out}");

    let _ = std::fs::remove_dir_all(&dir);
}
