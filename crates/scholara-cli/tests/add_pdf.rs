//! `scholara add --pdf <file>`: a dropped PDF is identified from its
//! first pages and attached, or kept as a stub when identification
//! fails — never lost. Standalone mode stands in for the daemon, as
//! in the other CLI tests; the IPC method itself is covered in
//! `scholara-ipc`, and identification/resolution in `scholara-core`
//! and `scholara-ingest` against a mock resolver.

use std::process::Command;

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

#[test]
fn add_pdf_keeps_an_unidentifiable_file_as_a_stub() {
    let dir = std::env::temp_dir().join(format!("scholara-add-pdf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("library.sqlite");
    let bin = env!("CARGO_BIN_EXE_scholara");

    // Not a parseable PDF, so no identifier can be read from it: the
    // file must still land, as a stub titled from the filename.
    let pdf = dir.join("mystery-paper.pdf");
    std::fs::write(&pdf, b"%PDF-1.7 not really a pdf").unwrap();
    let (ok, stdout, stderr) = run(bin, &db, &["add", "--pdf", pdf.to_str().unwrap()]);
    assert!(ok, "add --pdf failed: {stderr}");
    assert!(stdout.contains(r#""status": "stub""#), "got: {stdout}");
    assert!(
        stdout.contains(r#""title": "mystery-paper""#),
        "got: {stdout}"
    );
    assert!(
        stdout.contains(r#""filename": "mystery-paper.pdf""#),
        "got: {stdout}"
    );
    assert!(stderr.contains("as"), "stub message missing: {stderr}");
    assert!(stderr.contains("mystery-paper"), "got: {stderr}");

    // The stub is a real library item.
    let (ok, stdout, _) = run(bin, &db, &["list"]);
    assert!(ok);
    assert!(stdout.contains("mystery-paper"), "got: {stdout}");

    // Dropping the same file again attaches to the existing record
    // instead of creating a second stub.
    let (ok, stdout, stderr) = run(bin, &db, &["add", "--pdf", pdf.to_str().unwrap()]);
    assert!(ok, "re-add failed: {stderr}");
    assert!(stdout.contains(r#""status": "duplicate""#), "got: {stdout}");
    let (ok, stdout, _) = run(bin, &db, &["list"]);
    assert!(ok);
    assert_eq!(stdout.matches("mystery-paper").count(), 1, "got: {stdout}");

    // --pdf takes no manual fields, and a missing file adds nothing.
    let (ok, _, stderr) = run(
        bin,
        &db,
        &["add", "A Title", "--pdf", pdf.to_str().unwrap()],
    );
    assert!(!ok, "title + --pdf accepted");
    assert!(stderr.contains("--pdf takes no"), "got: {stderr}");
    let missing = dir.join("nope.pdf");
    let (ok, _, stderr) = run(bin, &db, &["add", "--pdf", missing.to_str().unwrap()]);
    assert!(!ok, "missing PDF accepted");
    assert!(stderr.contains("cannot read PDF source"), "got: {stderr}");

    let _ = std::fs::remove_dir_all(&dir);
}
