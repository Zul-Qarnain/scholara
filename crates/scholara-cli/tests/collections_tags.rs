//! Multi-tag filtering and subcollections through the CLI:
//! `list --tag a --tag b [--tag-mode any|all]`, and
//! `collection create --parent`, `collection list|rename|delete`
//! (plus the older flat `collection "NAME"` create form).
//! Standalone mode stands in for the daemon, as in the other CLI tests.

use std::process::Command;

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "scholara-collections-tags-{tag}-{}",
        std::process::id()
    ));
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

/// The `"id":"…"` of a compact-JSON reply.
fn reply_id(stdout: &str) -> String {
    let start = stdout.find(r#""id":""#).expect("reply carries an id") + 6;
    let rest = &stdout[start..];
    rest[..rest.find('"').expect("id is quoted")].to_string()
}

#[test]
fn multi_tag_list_and_subcollection_tree() {
    let dir = scratch("tree");
    let db = dir.join("library.sqlite");
    let bin = env!("CARGO_BIN_EXE_scholara");

    for (title, tags) in [
        ("Both Tags Paper", vec!["--tag", "ml", "--tag", "vision"]),
        ("Ml Only Paper", vec!["--tag", "ml"]),
        ("Vision Only Paper", vec!["--tag", "vision"]),
    ] {
        let mut args = vec!["add", title];
        args.extend(tags);
        let (ok, _, stderr) = run(bin, &db, &args);
        assert!(ok, "add {title} failed: {stderr}");
    }

    // All (default): only the paper carrying both tags.
    let (ok, stdout, stderr) = run(bin, &db, &["list", "--tag", "ml", "--tag", "vision"]);
    assert!(ok, "list all failed: {stderr}");
    assert!(stdout.contains("Both Tags Paper"), "got: {stdout}");
    assert!(!stdout.contains("Ml Only Paper"), "got: {stdout}");
    assert!(!stdout.contains("Vision Only Paper"), "got: {stdout}");

    // Any: every paper carrying at least one.
    let (ok, stdout, stderr) = run(
        bin,
        &db,
        &[
            "list",
            "--tag",
            "ml",
            "--tag",
            "vision",
            "--tag-mode",
            "any",
        ],
    );
    assert!(ok, "list any failed: {stderr}");
    for title in ["Both Tags Paper", "Ml Only Paper", "Vision Only Paper"] {
        assert!(stdout.contains(title), "missing {title}: {stdout}");
    }

    // A bad mode is refused, not silently treated as all.
    let (ok, _, _) = run(bin, &db, &["list", "--tag", "ml", "--tag-mode", "some"]);
    assert!(!ok, "accepted a bad --tag-mode");

    // Tree: root -> child -> grandchild, plus the flat legacy create.
    let (ok, stdout, stderr) = run(bin, &db, &["collection", "create", "Root"]);
    assert!(ok, "create root failed: {stderr}");
    let root = reply_id(&stdout);
    let (ok, stdout, stderr) = run(
        bin,
        &db,
        &["collection", "create", "Child", "--parent", &root],
    );
    assert!(ok, "create child failed: {stderr}");
    let child = reply_id(&stdout);
    let (ok, stdout, stderr) = run(
        bin,
        &db,
        &["collection", "create", "Grandchild", "--parent", &child],
    );
    assert!(ok, "create grandchild failed: {stderr}");
    let grandchild = reply_id(&stdout);
    let (ok, _, stderr) = run(bin, &db, &["collection", "Legacy Flat", "--parent", &root]);
    assert!(ok, "flat create failed: {stderr}");

    // A missing parent and a cycle are both refused.
    let (ok, _, stderr) = run(
        bin,
        &db,
        &["collection", "create", "Orphan", "--parent", "no-such-id"],
    );
    assert!(!ok, "created under a missing parent");
    assert!(stderr.contains("no parent collection"), "got: {stderr}");
    let (ok, _, stderr) = run(
        bin,
        &db,
        &[
            "collection",
            "rename",
            &root,
            "Root",
            "--parent",
            &grandchild,
        ],
    );
    assert!(!ok, "moved a collection under its own grandchild");
    assert!(stderr.contains("cycle"), "got: {stderr}");

    // List prints tree order with depths.
    let (ok, stdout, stderr) = run(bin, &db, &["collection", "list"]);
    assert!(ok, "collection list failed: {stderr}");
    let root_at = stdout.find("Root").unwrap();
    let child_at = stdout.find("Child").unwrap();
    let grandchild_at = stdout.find("Grandchild").unwrap();
    assert!(
        root_at < child_at && child_at < grandchild_at,
        "got: {stdout}"
    );
    assert!(stdout.contains(r#""depth": 2"#), "got: {stdout}");

    // Rename keeps the parent; delete reparents the grandchild to root.
    let (ok, _, stderr) = run(bin, &db, &["collection", "rename", &child, "Renamed Child"]);
    assert!(ok, "rename failed: {stderr}");
    let (ok, _, stderr) = run(bin, &db, &["collection", "delete", &child]);
    assert!(ok, "delete failed: {stderr}");
    let (ok, stdout, _) = run(bin, &db, &["collection", "list"]);
    assert!(ok);
    assert!(!stdout.contains("Renamed Child"), "got: {stdout}");
    assert!(stdout.contains("Grandchild"), "got: {stdout}");
    assert!(
        stdout.contains(&format!(r#""parent_id": "{root}""#)),
        "grandchild did not move up to root: {stdout}"
    );
    // Papers are untouched by collection deletes.
    let (ok, stdout, _) = run(bin, &db, &["list"]);
    assert!(ok);
    assert!(stdout.contains("Both Tags Paper"), "got: {stdout}");
}
