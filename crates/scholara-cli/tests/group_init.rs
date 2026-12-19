//! Setting up a group: the local copy of the group's repository, the remote
//! and the README a new member reads.

use std::process::Command;

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("scholara-group-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_group_can_be_set_up_and_asked_about() {
    let dir = scratch("init");
    let bare = dir.join("group.git");
    let local = dir.join("papers-group");
    let bin = env!("CARGO_BIN_EXE_scholara");

    // The group's repository: a bare one, like a hosted repo.
    let out = Command::new("git")
        .args(["init", "--bare", "-b", "main"])
        .arg(&bare)
        .output()
        .expect("run git");
    assert!(out.status.success(), "git init --bare failed");

    let remote = bare.to_string_lossy().replace('\\', "/");

    let out = Command::new(bin)
        .args([
            "group",
            "init",
            local.to_str().unwrap(),
            "--remote",
            &remote,
            "--branch",
            "main",
        ])
        .output()
        .expect("run scholara group init");
    assert!(
        out.status.success(),
        "group init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // The repository exists, the remote is registered, and the README tells
    // the next member how to join.
    assert!(
        local.join(".git").exists(),
        "the repository was not created"
    );
    let readme = std::fs::read_to_string(local.join("README.md")).expect("a README");
    assert!(readme.contains("Scholara group"), "got: {readme}");
    assert!(readme.contains(&remote), "the README must name the remote");

    let remotes = Command::new("git")
        .args(["-C", local.to_str().unwrap(), "remote", "-v"])
        .output()
        .expect("run git remote");
    assert!(
        String::from_utf8_lossy(&remotes.stdout).contains("origin"),
        "the remote was not registered"
    );

    // The status tells what the group holds and what the library has.
    let db = dir.join("library.sqlite");
    let out = Command::new(bin)
        .args([
            "--db",
            db.to_str().unwrap(),
            "--standalone",
            "group",
            "status",
            local.to_str().unwrap(),
            "--remote",
            &remote,
            "--branch",
            "main",
        ])
        .output()
        .expect("run scholara group status");
    assert!(
        out.status.success(),
        "group status failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("the status prints json");
    assert_eq!(report["transport"], "git");
    assert_eq!(report["group_ops"], 0);
    assert_eq!(report["local_ops"], 0);

    let _ = std::fs::remove_dir_all(&dir);
}
