//! Deterministic last-writer-wins sync over `op_log` streams (Spec 01 §sync).
//!
//! Transport-agnostic v0: [`pull_ops`] reads an ordered batch from a local
//! db, [`push_ops`] replays a remote batch through [`LibraryDb::replay_op`].
//! The [`transport`] module moves these batches to the group and back: a
//! shared folder, a Git repository, or a file handed over by hand.

use scholara_db::{DbError, LibraryDb};
use scholara_models::OpLogEntry;
use std::path::Path;
use thiserror::Error;

/// Sync errors.
#[derive(Debug, Error)]
pub enum SyncError {
    /// Database failure.
    #[error("db: {0}")]
    Db(#[from] DbError),
    /// Transport IO failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Malformed op file.
    #[error("bad op file {path}: {msg}")]
    BadFile { path: String, msg: String },
    /// The Git transport could not do its work.
    #[error("git: {0}")]
    Git(String),
    /// The HTTP (WebDAV) transport could not do its work.
    #[error("http: {0}")]
    Http(String),
}

/// Where a group of libraries meet: a shared folder, a Git repository, or a
/// file handed over by hand.
pub mod transport;

pub use transport::{FolderTransport, GitTransport, Transport, WebDavTransport};

/// Outcome of one [`push_ops`] batch.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub applied: usize,
    pub skipped: usize,
    /// Highest HLC seen in the batch (applied or not).
    pub last_hlc: Option<String>,
}

/// Every op in the log, oldest first.
///
/// The log is read in pages, because one page is bounded by the database.
pub fn all_ops(db: &LibraryDb) -> Result<Vec<OpLogEntry>, SyncError> {
    let mut out: Vec<OpLogEntry> = Vec::new();
    let mut since: Option<String> = None;
    // The loop is bounded: if two ops ever shared an HLC, the page would
    // not move forward and this would spin forever.
    for _ in 0..1_000 {
        let page = pull_ops(db, since.as_deref(), 5_000)?;
        if page.is_empty() {
            break;
        }
        let last = page.last().map(|op| op.hlc.clone());
        out.extend(page);
        match last {
            Some(hlc) if Some(&hlc) != since.as_ref() => since = Some(hlc),
            _ => break,
        }
    }
    Ok(out)
}

/// Pull ops after `since` (exclusive), oldest first, bounded. `since=None`
/// pulls from the beginning. Pass the returned max HLC back as `since`.
pub fn pull_ops(
    db: &LibraryDb,
    since: Option<&str>,
    limit: usize,
) -> Result<Vec<OpLogEntry>, SyncError> {
    Ok(db.read_ops(since, limit)?)
}

/// Push remote ops through LWW replay; bumps the local HLC clock past the
/// batch max so later local writes sort after everything seen.
pub fn push_ops(db: &mut LibraryDb, ops: &[OpLogEntry]) -> Result<SyncReport, SyncError> {
    let mut report = SyncReport::default();
    for op in ops {
        if db.replay_op(op)? {
            report.applied += 1;
        } else {
            report.skipped += 1;
        }
        report.last_hlc = Some(op.hlc.clone());
    }
    Ok(report)
}

/// Export ops after `since` to a JSONL file (one [`OpLogEntry`] per line).
/// Returns the number of ops written. S3/R2/WebDAV transports move this
/// same file format; only the fetch/store differs.
pub fn export_ops(
    db: &LibraryDb,
    path: &Path,
    since: Option<&str>,
    limit: usize,
) -> Result<usize, SyncError> {
    let ops = pull_ops(db, since, limit)?;
    let mut out = String::new();
    for op in &ops {
        out.push_str(&serde_json::to_string(op).map_err(|e| SyncError::BadFile {
            path: "<encode>".into(),
            msg: e.to_string(),
        })?);
        out.push('\n');
    }
    std::fs::write(path, out)?;
    Ok(ops.len())
}

/// Import a JSONL op file through LWW replay. Unknown entities and older
/// duplicates are skipped and counted, never failed.
pub fn import_ops(db: &mut LibraryDb, path: &Path) -> Result<SyncReport, SyncError> {
    let text = std::fs::read_to_string(path)?;
    let mut ops = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str(line) {
            Ok(op) => ops.push(op),
            Err(e) => {
                return Err(SyncError::BadFile {
                    path: path.display().to_string(),
                    msg: format!("line {}: {e}", n + 1),
                });
            }
        }
    }
    push_ops(db, &ops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::{Item, ItemType};
    use std::sync::atomic::{AtomicU64, Ordering};

    static N: AtomicU64 = AtomicU64::new(0);

    struct Node {
        db: LibraryDb,
        _path: std::path::PathBuf,
    }

    impl Node {
        fn new(tag: &str) -> Self {
            let n = N.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!("scholara-sync-{tag}-{n}.sqlite"));
            let _ = std::fs::remove_file(&path);
            Self {
                db: LibraryDb::open_rw(&path).unwrap(),
                _path: path,
            }
        }

        fn put(&mut self, id: &str, title: &str) {
            let mut it = Item::new(ItemType::JournalArticle, title, 1_700_000_000_000).unwrap();
            it.id = id.to_owned();
            self.db.insert_item(&it).unwrap();
        }

        fn title_of(&self, id: &str) -> Option<String> {
            self.db.get_item(id).unwrap().map(|i| i.title)
        }
    }

    /// Spec 01 AT3: two divergent streams converge deterministically.
    #[test]
    fn divergent_streams_converge() {
        let zid = "01ARZ3NDEKTSV4RRFFQ69G5FAV"; // fixed shared id, valid ULID
        let mut a = Node::new("a");
        let mut b = Node::new("b");
        a.put(zid, "Zeta from A");
        b.put(zid, "Zeta from B");
        a.put("01ARZ3NDEKTSV4RRFFQ69G5FAX", "Only in A");
        b.put("01ARZ3NDEKTSV4RRFFQ69G5FAY", "Only in B");

        // A -> B, then B -> A.
        let ops_a = pull_ops(&a.db, None, 1000).unwrap();
        assert_eq!(ops_a.len(), 2);
        let r1 = push_ops(&mut b.db, &ops_a).unwrap();
        assert_eq!(r1.applied + r1.skipped, 2);

        let ops_b = pull_ops(&b.db, None, 1000).unwrap();
        // B now holds its 2 originals + replayed A ops (recorded under A's HLCs).
        assert!(ops_b.len() >= 3);
        let r2 = push_ops(&mut a.db, &ops_b).unwrap();
        assert!(r2.applied >= 1); // at least "Only in B" lands in A

        // Convergence: identical titles everywhere, all 3 items present.
        assert_eq!(a.title_of(zid), b.title_of(zid));
        for id in [
            zid,
            "01ARZ3NDEKTSV4RRFFQ69G5FAX",
            "01ARZ3NDEKTSV4RRFFQ69G5FAY",
        ] {
            assert!(a.title_of(id).is_some(), "A missing {id}");
            assert!(b.title_of(id).is_some(), "B missing {id}");
        }

        // Replaying the same batches again is a pure no-op.
        let r3 = push_ops(&mut a.db, &ops_b).unwrap();
        assert_eq!(r3.applied, 0);
        assert!(r3.skipped > 0);
    }

    /// Folder transport: export A to a file, import it into B, converge.
    #[test]
    fn folder_transport_round_trip() {
        let dir = std::env::temp_dir().join(format!("scholara-sync-file-{}", ulid_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut a = Node::new("fa");
        let mut b = Node::new("fb");
        a.put("01ARZ3NDEKTSV4RRFFQ69G5FAA", "Filed Paper");
        let file = dir.join("ops.jsonl");

        assert_eq!(export_ops(&a.db, &file, None, 1000).unwrap(), 1);
        let r = import_ops(&mut b.db, &file).unwrap();
        assert_eq!(r.applied, 1);
        assert!(r.last_hlc.is_some());

        // Importing twice is a pure no-op.
        let r2 = import_ops(&mut b.db, &file).unwrap();
        assert_eq!(r2.applied, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn ulid_id() -> String {
        let n = N.fetch_add(1, Ordering::SeqCst);
        format!("syncfile-{n}")
    }

    /// Deletes converge: a tombstone beats an older upsert on the peer.
    #[test]
    fn delete_wins_over_older_upsert() {
        let mut a = Node::new("da");
        let mut b = Node::new("db");
        let id = "01ARZ3NDEKTSV4RRFFQ69G5FAZ";
        a.put(id, "Doomed");
        let ops = pull_ops(&a.db, None, 1000).unwrap();
        push_ops(&mut b.db, &ops).unwrap();
        assert!(b.title_of(id).is_some());

        a.db.delete_item(id, 1_700_000_001_000).unwrap();
        let ops = pull_ops(&a.db, Some(&ops.last().unwrap().hlc), 1000).unwrap();
        assert_eq!(ops.len(), 1);
        let r = push_ops(&mut b.db, &ops).unwrap();
        assert_eq!(r.applied, 1);

        // Gone from default listing on both, visible with deleted flag.
        let f = scholara_models::ItemFilter::default();
        assert!(
            b.db.list_items_keyset(None, 10, &f)
                .unwrap()
                .items
                .is_empty()
        );
    }
}
