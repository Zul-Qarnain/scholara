//! The CLI's semantic search ranks the library by embedding similarity.
//!
//! The embedding is deterministic and local, so the result is the same on
//! every machine and needs no model download.

use std::process::Command;

fn db_path(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("scholara-cli-{tag}-{}.sqlite", std::process::id()))
}

#[test]
fn semantic_search_ranks_the_closer_paper_first() {
    let db = db_path("semantic");
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
    let bin = env!("CARGO_BIN_EXE_scholara");
    let db_str = db.to_str().unwrap();

    for title in [
        "Attention Is All You Need",
        "Soil salinity in coastal farmland",
    ] {
        let out = Command::new(bin)
            .args([
                "--db",
                db_str,
                "--standalone",
                "add",
                title,
                "--kind",
                "preprint",
            ])
            .output()
            .expect("run scholara add");
        assert!(
            out.status.success(),
            "add failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let out = Command::new(bin)
        .args([
            "--db",
            db_str,
            "search",
            "--semantic",
            "transformer attention",
            "--limit",
            "2",
        ])
        .output()
        .expect("run scholara search");
    assert!(
        out.status.success(),
        "search failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let hits: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json output");
    let hits = hits.as_array().expect("an array of hits");
    assert_eq!(hits.len(), 2, "got: {hits:?}");
    assert_eq!(hits[0]["title"], "Attention Is All You Need");
    // The score of a hit is between -1 and 1, and the best one is first.
    let best = hits[0]["score"].as_f64().expect("a score");
    let second = hits[1]["score"].as_f64().expect("a score");
    assert!(best >= second, "the best match must come first");
    assert!((best.abs() <= 1.0), "the score must be a cosine");

    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
}
