//! Bibliographic interchange through the CLI: import a .bib/.ris file,
//! then export the library in every format. Standalone mode stands in
//! for the daemon (this process is the sole writer), as in the other
//! CLI tests.

use std::process::Command;

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("scholara-bib-{tag}-{}", std::process::id()));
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

#[test]
fn import_bibtex_then_export_every_format() {
    let dir = scratch("bibtex");
    let db = dir.join("library.sqlite");
    let bin = env!("CARGO_BIN_EXE_scholara");

    let bib = dir.join("papers.bib");
    std::fs::write(
        &bib,
        "@article{doe2024widgets,\n  title = {Widgets \\& Gadgets},\n  \
         author = {Doe, Jane and Smith, John Q.},\n  year = {2024},\n  \
         doi = {10.1000/example.1},\n}\n",
    )
    .unwrap();
    let (ok, stdout, stderr) = run(bin, &db, &["import", bib.to_str().unwrap()]);
    assert!(ok, "import failed: {stderr}");
    assert!(stdout.contains("\"imported\":1"), "got: {stdout}");

    // Default export stays BibLaTeX.
    let (ok, stdout, stderr) = run(bin, &db, &["export"]);
    assert!(ok, "export failed: {stderr}");
    assert!(stdout.contains("Widgets"), "got: {stdout}");
    assert!(stdout.contains("Doe"), "got: {stdout}");

    for (format, needle) in [
        ("bibtex", "@article{doe2024widgets"),
        ("ris", "TY  - JOUR"),
        ("csl-json", "\"article-journal\""),
        ("csv", "id,type,title,authors"),
    ] {
        let (ok, stdout, stderr) = run(bin, &db, &["export", "--format", format]);
        assert!(ok, "export {format} failed: {stderr}");
        assert!(stdout.contains(needle), "export {format} got: {stdout}");
        assert!(
            stdout.contains("10.1000/example.1"),
            "export {format}: {stdout}"
        );
    }

    // --output writes the file and reports instead of printing it.
    let out_file = dir.join("out.ris");
    let (ok, stdout, stderr) = run(
        bin,
        &db,
        &[
            "export",
            "--format",
            "ris",
            "--output",
            out_file.to_str().unwrap(),
        ],
    );
    assert!(ok, "export --output failed: {stderr}");
    assert!(stdout.contains("\"items\":1"), "got: {stdout}");
    assert!(
        std::fs::read_to_string(&out_file)
            .unwrap()
            .contains("ER  -")
    );

    // A bad format is rejected before anything is read.
    let (ok, _, _) = run(bin, &db, &["export", "--format", "yaml"]);
    assert!(!ok);
}

#[test]
fn import_ris_and_reject_malformed() {
    let dir = scratch("ris");
    let db = dir.join("library.sqlite");
    let bin = env!("CARGO_BIN_EXE_scholara");

    let ris = dir.join("papers.ris");
    std::fs::write(
        &ris,
        "TY  - BOOK\nTI  - The Widget Book\nAU  - Doe, Jane\nPY  - 2020\nER  - \n",
    )
    .unwrap();
    let (ok, stdout, stderr) = run(bin, &db, &["import", ris.to_str().unwrap()]);
    assert!(ok, "import ris failed: {stderr}");
    assert!(stdout.contains("\"imported\":1"), "got: {stdout}");

    let (ok, stdout, _) = run(bin, &db, &["export", "--format", "bibtex"]);
    assert!(ok);
    assert!(stdout.contains("@book{doe2020the"), "got: {stdout}");

    // Malformed input fails and imports nothing.
    let bad = dir.join("bad.bib");
    std::fs::write(&bad, "@article{key, title = {Unclosed").unwrap();
    let (ok, _, stderr) = run(bin, &db, &["import", bad.to_str().unwrap()]);
    assert!(!ok, "malformed import succeeded");
    assert!(stderr.contains("parse error"), "got: {stderr}");

    let (ok, stdout, _) = run(bin, &db, &["list"]);
    assert!(ok);
    assert_eq!(
        stdout.matches("The Widget Book").count(),
        1,
        "got: {stdout}"
    );
}

#[test]
fn import_csl_json_and_csv_with_dedupe() {
    let dir = scratch("csl-csv");
    let db = dir.join("library.sqlite");
    let bin = env!("CARGO_BIN_EXE_scholara");

    // CSL-JSON auto-detected from the .json extension.
    let json = dir.join("papers.json");
    std::fs::write(
        &json,
        r#"[{"type":"article-journal","title":"Widgets & Gadgets",
             "author":[{"family":"Doe","given":"Jane"}],
             "issued":{"date-parts":[[2024,3,15]]},
             "container-title":"Journal of Examples","volume":"12",
             "DOI":"10.1000/example.1","keyword":"widgets, gadgets"}]"#,
    )
    .unwrap();
    let (ok, stdout, stderr) = run(bin, &db, &["import", json.to_str().unwrap()]);
    assert!(ok, "import csl-json failed: {stderr}");
    assert!(stdout.contains("\"format\":\"csl-json\""), "got: {stdout}");
    assert!(stdout.contains("\"imported\":1"), "got: {stdout}");

    // Re-importing the same file is a no-op: duplicate by DOI.
    let (ok, stdout, stderr) = run(bin, &db, &["import", json.to_str().unwrap()]);
    assert!(ok, "re-import failed: {stderr}");
    assert!(stdout.contains("\"imported\":0"), "got: {stdout}");
    assert!(stdout.contains("\"duplicates\":1"), "got: {stdout}");

    // CSV: one good row, one malformed row (reported, not fatal),
    // one duplicate of the CSL record by title.
    let csv = dir.join("papers.csv");
    std::fs::write(
        &csv,
        "type,title,authors,year,doi,tags\n\
         book,\"The Widget Book\",\"Doe, Jane\",2020,10.1000/book.1,\"widgets; books\"\n\
         book,Short Row,2020\n\
         journal_article,Widgets & Gadgets,\"Doe, Jane\",2024,,\n",
    )
    .unwrap();
    let (ok, stdout, stderr) = run(bin, &db, &["import", csv.to_str().unwrap()]);
    assert!(ok, "import csv failed: {stderr}");
    assert!(stdout.contains("\"format\":\"csv\""), "got: {stdout}");
    assert!(stdout.contains("\"imported\":1"), "got: {stdout}");
    assert!(stdout.contains("\"duplicates\":1"), "got: {stdout}");
    assert!(stdout.contains("record 3"), "got: {stdout}");
    assert!(stderr.contains("record 3"), "got: {stderr}");

    // Explicit --format works on an extension-less file.
    let bare = dir.join("papers");
    std::fs::write(&bare, "title,year\nAnother Widget Paper,2022\n").unwrap();
    let (ok, stdout, stderr) = run(
        bin,
        &db,
        &["import", bare.to_str().unwrap(), "--format", "csv"],
    );
    assert!(ok, "import --format csv failed: {stderr}");
    assert!(stdout.contains("\"imported\":1"), "got: {stdout}");

    // Export -> import round-trip into a fresh library, both formats.
    for format in ["csl-json", "csv"] {
        let (ok, exported, stderr) = run(bin, &db, &["export", "--format", format]);
        assert!(ok, "export {format} failed: {stderr}");
        let ext = if format == "csv" { "csv" } else { "json" };
        let file = dir.join(format!("roundtrip.{ext}"));
        std::fs::write(&file, &exported).unwrap();
        let fresh = dir.join(format!("fresh-{format}.sqlite"));
        let (ok, stdout, stderr) = run(bin, &fresh, &["import", file.to_str().unwrap()]);
        assert!(ok, "round-trip import {format} failed: {stderr}");
        assert!(stdout.contains("\"imported\":3"), "{format} got: {stdout}");
        let (ok, stdout, _) = run(bin, &fresh, &["export", "--format", "bibtex"]);
        assert!(ok);
        assert!(stdout.contains("10.1000/example.1"), "{format}: {stdout}");
        assert!(stdout.contains("The Widget Book"), "{format}: {stdout}");
    }
}
