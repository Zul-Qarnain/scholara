//! Deterministic last-writer-wins sync over `op_log` streams (Spec 01 §sync).
//!
//! Transport-agnostic v0: [`pull_ops`] reads an ordered batch from a local
//! db, [`push_ops`] replays a remote batch through [`LibraryDb::replay_op`].
//! Entities that sync: items (incl. trash/restore/purge), collections,
//! saved searches, tags, related-item links, favourites
//! (`item_favorites`), reading status/priority (`item_reading`),
//! notes (`notes`), annotations (`annotations`) and attachment rows
//! (`attachments`) — each last-writer-wins by HLC against its own
//! row HLC, deletes tombstoned. Attachment BYTES travel beside the
//! op log in the transport's content-addressed `blobs/` area (folder,
//! Git, WebDAV and S3; the single-file exchange carries rows only, shown
//! not-downloaded). Feed settings, the retraction cache and the
//! last-read PDF page stay local. Unknown entities are skipped on
//! replay, so older and newer peers can share a group.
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
pub mod s3;
pub mod transport;

pub use s3::{S3Config, S3Transport};
pub use transport::{
    BlobSyncReport, FolderTransport, GitTransport, MAX_SYNC_BLOB_BYTES, Transport, WebDavTransport,
};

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
/// Returns the number of ops written. This single-file exchange
/// carries ops only, never attachment bytes: embedding them would
/// break older peers' import, so attachments arrive as rows shown
/// not-downloaded until a folder/Git/WebDAV/S3 sync fetches the blobs.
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

    fn sync_both(a: &mut Node, b: &mut Node) {
        let ops_a = all_ops(&a.db).unwrap();
        push_ops(&mut b.db, &ops_a).unwrap();
        let ops_b = all_ops(&b.db).unwrap();
        push_ops(&mut a.db, &ops_b).unwrap();
        // One more pass so ops recorded during the second push land too.
        let ops_a = all_ops(&a.db).unwrap();
        push_ops(&mut b.db, &ops_a).unwrap();
    }

    fn note(id: &str, item_id: &str, body: &str, at: i64) -> scholara_models::Note {
        scholara_models::Note {
            id: id.to_owned(),
            item_id: item_id.to_owned(),
            body: body.to_owned(),
            created_at: at,
            updated_at: at,
        }
    }

    /// Issue #33: favourites + reading status/priority sync, conflict
    /// is deterministic HLC last-writer-wins, a concurrent metadata
    /// edit is not clobbered, and the last-read page stays local.
    #[test]
    fn favorites_and_reading_converge_with_lww_conflict() {
        let id = "01ARZ3NDEKTSV4RRFFQ69G5FAA";
        let mut a = Node::new("fra");
        let mut b = Node::new("frb");
        a.put(id, "Starred Paper");
        sync_both(&mut a, &mut b);

        // Concurrent, unsynced: A retitles, B stars. Both must survive
        // (separate last-writer HLCs), in either sync direction.
        a.put(id, "Retitled Paper");
        b.db.set_favorite(id, true).unwrap();
        sync_both(&mut a, &mut b);
        for node in [&a, &b] {
            assert_eq!(node.title_of(id).as_deref(), Some("Retitled Paper"));
            assert!(node.db.is_favorite(id).unwrap());
        }

        // Concurrent conflict: A stars + reading/2, then B (later HLC,
        // still unsynced) unstars + read/3. B is the last writer and
        // wins entire on both libraries.
        a.db.set_favorite(id, true).unwrap();
        a.db.set_reading_state(id, Some("reading"), Some(2))
            .unwrap();
        // Separate the HLC milliseconds: within one millisecond the
        // counter/node tie-break decides, which is deterministic but
        // not wall-clock order.
        std::thread::sleep(std::time::Duration::from_millis(3));
        b.db.set_favorite(id, false).unwrap();
        b.db.set_reading_state(id, Some("read"), Some(3)).unwrap();
        sync_both(&mut a, &mut b);
        for node in [&a, &b] {
            assert!(!node.db.is_favorite(id).unwrap());
            assert_eq!(
                node.db.reading_state(id).unwrap(),
                Some(("read".into(), 3, None))
            );
        }

        // Partial edit carries the full pair: priority-only on A
        // keeps B's status.
        a.db.set_reading_state(id, None, Some(1)).unwrap();
        sync_both(&mut a, &mut b);
        assert_eq!(
            b.db.reading_state(id).unwrap(),
            Some(("read".into(), 1, None))
        );

        // Last-read page is device-local: each side keeps its own
        // through a sync, even while reading state moves.
        a.db.set_last_read_page(id, 7).unwrap();
        b.db.set_last_read_page(id, 3).unwrap();
        a.db.set_reading_state(id, Some("reading"), None).unwrap();
        sync_both(&mut a, &mut b);
        assert_eq!(
            a.db.reading_state(id).unwrap(),
            Some(("reading".into(), 1, Some(7)))
        );
        assert_eq!(
            b.db.reading_state(id).unwrap(),
            Some(("reading".into(), 1, Some(3)))
        );

        // Replaying everything again is a pure no-op.
        let ops = all_ops(&a.db).unwrap();
        assert_eq!(push_ops(&mut b.db, &ops).unwrap().applied, 0);
    }

    /// Issue #33: notes create/edit/delete sync with tombstones,
    /// concurrent edits resolve whole-note HLC LWW, a note on a
    /// trashed item is preserved, and a note whose item is missing
    /// is skipped safely until the item arrives.
    #[test]
    fn notes_converge_edit_delete_trash_and_missing_item() {
        let id = "01ARZ3NDEKTSV4RRFFQ69G5FAB";
        let n1 = "01ARZ3NDEKTSV4RRFFQ69G5FAC";
        let n2 = "01ARZ3NDEKTSV4RRFFQ69G5FAD";
        let mut a = Node::new("na");
        let mut b = Node::new("nb");
        a.put(id, "Noted Paper");
        a.db.upsert_note(&note(n1, id, "first draft", 10)).unwrap();
        sync_both(&mut a, &mut b);
        assert_eq!(b.db.list_notes(id).unwrap()[0].body, "first draft");
        assert_eq!(b.db.list_notes(id).unwrap()[0].created_at, 10);

        // Concurrent edits: B edits, then A edits later (higher HLC)
        // without seeing B's. A's whole note wins on both; the
        // original created_at survives every save.
        b.db.upsert_note(&note(n1, id, "B edit", 20)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        a.db.upsert_note(&note(n1, id, "A edit", 30)).unwrap();
        sync_both(&mut a, &mut b);
        for node in [&a, &b] {
            let notes = node.db.list_notes(id).unwrap();
            assert_eq!(notes.len(), 1);
            assert_eq!(notes[0].body, "A edit");
            assert_eq!(notes[0].created_at, 10);
        }

        // Delete syncs as a tombstone and beats replaying the older
        // upserts; a later edit (higher HLC than the delete) is a
        // deliberate resurrection and wins.
        a.db.upsert_note(&note(n2, id, "to delete", 40)).unwrap();
        sync_both(&mut a, &mut b);
        let stale = all_ops(&a.db).unwrap();
        assert!(b.db.delete_note(n2).unwrap());
        sync_both(&mut a, &mut b);
        assert_eq!(a.db.list_notes(id).unwrap().len(), 1);
        assert_eq!(push_ops(&mut a.db, &stale).unwrap().applied, 0);
        assert_eq!(a.db.list_notes(id).unwrap().len(), 1);
        a.db.upsert_note(&note(n2, id, "resurrected", 50)).unwrap();
        sync_both(&mut a, &mut b);
        assert_eq!(b.db.list_notes(id).unwrap().len(), 2);

        // Trash on A while B edits the note: the item converges to
        // trashed, the note row is preserved on both, restore
        // revives item + note together.
        a.db.delete_item(id, 1_700_000_002_000).unwrap();
        b.db.upsert_note(&note(n1, id, "edited while trashed", 60))
            .unwrap();
        sync_both(&mut a, &mut b);
        for node in [&a, &b] {
            assert!(node.db.get_item(id).unwrap().unwrap().deleted);
            assert_eq!(node.db.list_notes(id).unwrap().len(), 2);
        }
        a.db.restore_item(id, 1_700_000_003_000).unwrap();
        sync_both(&mut a, &mut b);
        assert!(!b.db.get_item(id).unwrap().unwrap().deleted);
        assert!(
            b.db.list_notes(id)
                .unwrap()
                .iter()
                .any(|n| n.body == "edited while trashed")
        );

        // A note op arriving before its item (partial batch) is
        // skipped, not an error; once the item lands, re-pushing
        // the same op applies it.
        let mut c = Node::new("nc");
        let note_ops: Vec<_> = all_ops(&a.db)
            .unwrap()
            .into_iter()
            .filter(|op| op.entity == "notes" && op.entity_id == n1)
            .collect();
        let latest = note_ops.last().unwrap().clone();
        let r = push_ops(&mut c.db, std::slice::from_ref(&latest)).unwrap();
        assert_eq!(r.applied, 0);
        assert!(c.db.list_notes(id).unwrap().is_empty());
        sync_both(&mut a, &mut c);
        assert_eq!(c.db.list_notes(id).unwrap().len(), 2);
    }

    /// Issue #33 backfill: a pre-change library (favourite/reading/
    /// notes in rows only, no ops for them) propagates that state
    /// after the first upgraded open, exactly once.
    #[test]
    fn pre_change_library_backfills_and_propagates() {
        let id = "01ARZ3NDEKTSV4RRFFQ69G5FAE";
        let mut a = Node::new("backa");
        a.put(id, "Legacy Paper");
        let path = a._path.clone();
        drop(a);
        // Rewrite the file the way the old build left it: state in
        // rows, no favourite/reading/note ops, no backfill flag.
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(&format!(
                "UPDATE items SET is_favorite = 1, reading_status = 'reading',
                   priority = 2, favorite_hlc = '', reading_hlc = ''
                 WHERE id = '{id}';
                 INSERT INTO notes (id, item_id, body, created_at, updated_at, hlc)
                 VALUES ('01ARZ3NDEKTSV4RRFFQ69G5FAF', '{id}', 'legacy note', 5, 6, '');
                 DELETE FROM meta WHERE key = 'sync_state_backfill_v1';"
            ))
            .unwrap();
        }
        // First upgraded open backfills one op per piece of state.
        let a = Node {
            db: LibraryDb::open_rw(&path).unwrap(),
            _path: path.clone(),
        };
        let entities: Vec<String> = all_ops(&a.db)
            .unwrap()
            .into_iter()
            .map(|op| op.entity)
            .collect();
        assert_eq!(
            entities,
            ["items", "item_favorites", "item_reading", "notes"]
        );
        // Reopening does not backfill again.
        drop(a);
        let mut a = Node {
            db: LibraryDb::open_rw(&path).unwrap(),
            _path: path,
        };
        assert_eq!(all_ops(&a.db).unwrap().len(), 4);

        let mut b = Node::new("backb");
        sync_both(&mut a, &mut b);
        assert!(b.db.is_favorite(id).unwrap());
        assert_eq!(
            b.db.reading_state(id).unwrap(),
            Some(("reading".into(), 2, None))
        );
        let notes = b.db.list_notes(id).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].body, "legacy note");
    }

    fn annotation(
        id: &str,
        item_id: &str,
        text: &str,
        note: &str,
        at: i64,
    ) -> scholara_models::Annotation {
        scholara_models::Annotation {
            id: id.to_owned(),
            item_id: item_id.to_owned(),
            chunk_id: None,
            page: Some(2),
            bbox: "[[10,20,110,40]]".into(),
            text: text.to_owned(),
            note: note.to_owned(),
            color: Some("yellow".into()),
            created_at: at,
            updated_at: at,
        }
    }

    /// Issue #33: annotations create/edit/delete sync with
    /// tombstones, concurrent edits resolve whole-annotation HLC
    /// LWW, `chunk_id` (a local rowid) never travels, a highlight
    /// on a trashed item is preserved, and one arriving before its
    /// item is skipped safely until the item lands.
    #[test]
    fn annotations_converge_edit_delete_trash_and_missing_item() {
        let id = "01ARZ3NDEKTSV4RRFFQ69G5FAJ";
        let h1 = "01ARZ3NDEKTSV4RRFFQ69G5FAK";
        let h2 = "01ARZ3NDEKTSV4RRFFQ69G5FAM";
        let mut a = Node::new("anna");
        let mut b = Node::new("annb");
        a.put(id, "Highlighted Paper");
        // A real local chunk grounding: its rowid must stay local.
        let chunk_id =
            a.db.insert_chunk(id, 0, "key claim", "[[10,20,110,40]]")
                .unwrap();
        let mut first = annotation(h1, id, "key claim", "", 10);
        first.chunk_id = Some(chunk_id);
        a.db.upsert_annotation(&first).unwrap();
        assert_eq!(
            a.db.list_annotations(id).unwrap()[0].chunk_id,
            Some(chunk_id)
        );
        sync_both(&mut a, &mut b);
        let got = b.db.list_annotations(id).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].text, "key claim");
        assert_eq!(got[0].page, Some(2));
        assert_eq!(got[0].bbox, "[[10,20,110,40]]");
        assert_eq!(got[0].color.as_deref(), Some("yellow"));
        assert_eq!(got[0].chunk_id, None, "local chunk rowid must not travel");
        assert_eq!(got[0].created_at, 10);

        // Concurrent edits: B comments, then A edits later (higher
        // HLC) without seeing B's. A's whole annotation wins.
        b.db.upsert_annotation(&annotation(h1, id, "key claim", "B comment", 20))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        a.db.upsert_annotation(&annotation(h1, id, "key claim!", "A comment", 30))
            .unwrap();
        sync_both(&mut a, &mut b);
        for node in [&a, &b] {
            let anns = node.db.list_annotations(id).unwrap();
            assert_eq!(anns.len(), 1);
            assert_eq!(anns[0].text, "key claim!");
            assert_eq!(anns[0].note, "A comment");
            assert_eq!(anns[0].created_at, 10);
        }

        // Delete syncs as a tombstone and beats replaying the older
        // upserts; a later re-create resurrects deliberately.
        a.db.upsert_annotation(&annotation(h2, id, "to delete", "", 40))
            .unwrap();
        sync_both(&mut a, &mut b);
        let stale = all_ops(&a.db).unwrap();
        assert!(b.db.delete_annotation(h2).unwrap());
        sync_both(&mut a, &mut b);
        assert_eq!(a.db.list_annotations(id).unwrap().len(), 1);
        assert_eq!(push_ops(&mut a.db, &stale).unwrap().applied, 0);
        assert_eq!(a.db.list_annotations(id).unwrap().len(), 1);
        a.db.upsert_annotation(&annotation(h2, id, "resurrected", "", 50))
            .unwrap();
        sync_both(&mut a, &mut b);
        assert_eq!(b.db.list_annotations(id).unwrap().len(), 2);

        // Trash on A while B edits the highlight: preserved on
        // both, restore revives item + highlight together.
        a.db.delete_item(id, 1_700_000_002_000).unwrap();
        b.db.upsert_annotation(&annotation(h1, id, "edited while trashed", "", 60))
            .unwrap();
        sync_both(&mut a, &mut b);
        for node in [&a, &b] {
            assert!(node.db.get_item(id).unwrap().unwrap().deleted);
            assert_eq!(node.db.list_annotations(id).unwrap().len(), 2);
        }
        a.db.restore_item(id, 1_700_000_003_000).unwrap();
        sync_both(&mut a, &mut b);
        assert!(
            b.db.list_annotations(id)
                .unwrap()
                .iter()
                .any(|x| x.text == "edited while trashed")
        );

        // An annotation op arriving before its item is skipped, not
        // an error; once the item lands, re-pushing applies it.
        let mut c = Node::new("annc");
        let latest = all_ops(&a.db)
            .unwrap()
            .into_iter()
            .rfind(|op| op.entity == "annotations" && op.entity_id == h1)
            .unwrap();
        let r = push_ops(&mut c.db, std::slice::from_ref(&latest)).unwrap();
        assert_eq!(r.applied, 0);
        assert!(c.db.list_annotations(id).unwrap().is_empty());
        sync_both(&mut a, &mut c);
        assert_eq!(c.db.list_annotations(id).unwrap().len(), 2);
    }

    /// Issue #33: attachment rows (link, filename, unlink) sync as
    /// ops with size/mime; the peer holds the row before any bytes
    /// arrive. A malformed blob hash in an op is skipped, never
    /// stored; a row arriving before its item applies on re-push.
    #[test]
    fn attachment_rows_converge_rename_delete_and_bad_hash() {
        let id = "01ARZ3NDEKTSV4RRFFQ69G5FAN";
        let mut a = Node::new("atta");
        let mut b = Node::new("attb");
        a.put(id, "Paper With PDF");
        let dir = std::env::temp_dir().join(format!("scholara-att-sync-{}", ulid_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("paper.pdf");
        std::fs::write(&src, b"%PDF-1.4 fake attachment bytes").unwrap();
        let store = dir.join("a-blobs");
        let (hash, _) = a.db.ingest_blob(&src, &store).unwrap();
        let att = a.db.insert_attachment(id, &hash, "paper.pdf").unwrap();
        a.db.link_blob(id, &hash).unwrap();

        sync_both(&mut a, &mut b);
        let got = b.db.list_attachments(id).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, att.id);
        assert_eq!(got[0].filename, "paper.pdf");
        assert_eq!(got[0].blob_hash.as_deref(), Some(hash.as_str()));
        assert_eq!(got[0].blob_size, Some(30));
        assert_eq!(got[0].mime.as_deref(), Some("application/pdf"));
        assert!(!got[0].downloaded, "row synced, bytes have not");

        // Rename syncs as a fresh snapshot (whole-row LWW).
        a.db.rename_attachment(&att.id, "renamed.pdf").unwrap();
        sync_both(&mut a, &mut b);
        assert_eq!(
            b.db.list_attachments(id).unwrap()[0].filename,
            "renamed.pdf"
        );

        // Delete syncs as a tombstone; stale upserts cannot
        // resurrect the row.
        let stale = all_ops(&a.db).unwrap();
        assert!(b.db.delete_attachment(&att.id).unwrap());
        sync_both(&mut a, &mut b);
        assert!(a.db.list_attachments(id).unwrap().is_empty());
        assert_eq!(push_ops(&mut a.db, &stale).unwrap().applied, 0);
        assert!(a.db.list_attachments(id).unwrap().is_empty());

        // A peer op with a path-traversal "hash" is skipped whole.
        let evil = OpLogEntry {
            hlc: "1999999999999-000000-evilnode".into(),
            node_id: "evilnode".into(),
            entity: "attachments".into(),
            entity_id: "01ARZ3NDEKTSV4RRFFQ69G5FAP".into(),
            op: serde_json::json!({
                "id": "01ARZ3NDEKTSV4RRFFQ69G5FAP", "item_id": id,
                "blob_hash": "../../etc/passwd", "filename": "evil.pdf",
                "blob_size": 1, "mime": "application/pdf"
            }),
            ts: 1_999_999_999_999,
        };
        let r = push_ops(&mut b.db, std::slice::from_ref(&evil)).unwrap();
        assert_eq!(r.applied, 0);
        assert!(b.db.list_attachments(id).unwrap().is_empty());

        // Row before item: skipped safely, applies on re-push.
        let att2 = a.db.insert_attachment(id, &hash, "again.pdf").unwrap();
        let mut c = Node::new("attc");
        let latest = all_ops(&a.db)
            .unwrap()
            .into_iter()
            .rfind(|op| op.entity == "attachments" && op.entity_id == att2.id)
            .unwrap();
        assert_eq!(
            push_ops(&mut c.db, std::slice::from_ref(&latest))
                .unwrap()
                .applied,
            0
        );
        sync_both(&mut a, &mut c);
        assert_eq!(c.db.list_attachments(id).unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Issue #33 backfill: a pre-change library (annotations and
    /// attachments in rows only, no ops for them) propagates both
    /// after the first upgraded open, exactly once — including a
    /// library that already took the favourites/notes backfill.
    #[test]
    fn pre_change_annotations_and_attachments_backfill() {
        let id = "01ARZ3NDEKTSV4RRFFQ69G5FAQ";
        let mut a = Node::new("bfilla");
        a.put(id, "Legacy Highlighted Paper");
        let path = a._path.clone();
        drop(a);
        let hash = blake3::hash(b"legacy pdf").to_hex().to_string();
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(&format!(
                "INSERT INTO annotations
                   (id, item_id, chunk_id, page, bbox, text, note, color,
                    created_at, updated_at, hlc)
                 VALUES ('01ARZ3NDEKTSV4RRFFQ69G5FAR', '{id}', NULL, 0,
                         '[[1,2,3,4]]', 'legacy highlight', '', 'green', 5, 6, '');
                 INSERT INTO blobs (hash, size, mime, created_at)
                 VALUES ('{hash}', 10, 'application/pdf', 5);
                 INSERT INTO attachments (id, item_id, blob_hash, filename, hlc)
                 VALUES ('01ARZ3NDEKTSV4RRFFQ69G5FAS', '{id}', '{hash}', 'legacy.pdf', '');
                 DELETE FROM meta
                  WHERE key = 'sync_annotations_attachments_backfill_v1';"
            ))
            .unwrap();
        }
        let a = Node {
            db: LibraryDb::open_rw(&path).unwrap(),
            _path: path.clone(),
        };
        let entities: Vec<String> = all_ops(&a.db)
            .unwrap()
            .into_iter()
            .map(|op| op.entity)
            .collect();
        assert_eq!(entities, ["items", "annotations", "attachments"]);
        drop(a);
        let mut a = Node {
            db: LibraryDb::open_rw(&path).unwrap(),
            _path: path,
        };
        assert_eq!(all_ops(&a.db).unwrap().len(), 3, "backfill runs once");

        let mut b = Node::new("bfillb");
        sync_both(&mut a, &mut b);
        assert_eq!(
            b.db.list_annotations(id).unwrap()[0].text,
            "legacy highlight"
        );
        let atts = b.db.list_attachments(id).unwrap();
        assert_eq!(atts[0].filename, "legacy.pdf");
        assert_eq!(atts[0].blob_size, Some(10));
    }

    /// Backward/forward compatibility: an old peer's item snapshot
    /// (no rich fields) still replays, and entities this build does
    /// not know (e.g. a future feed-settings op) are skipped, never
    /// an error that breaks the batch.
    #[test]
    fn old_snapshots_and_unknown_entities_replay_safely() {
        let mut b = Node::new("compat");
        let old_item = OpLogEntry {
            hlc: "1700000000000-000000-oldnode".into(),
            node_id: "oldnode".into(),
            entity: "items".into(),
            entity_id: "01ARZ3NDEKTSV4RRFFQ69G5FAG".into(),
            op: serde_json::json!({
                "id": "01ARZ3NDEKTSV4RRFFQ69G5FAG", "item_type": "book",
                "title": "Old Book", "date": null, "year": 2001,
                "doi": null, "url": null, "creators": [], "tags": [],
                "collections": [], "created_at": 1, "updated_at": 1,
                "deleted": false
            }),
            ts: 1_700_000_000_000,
        };
        let future = OpLogEntry {
            hlc: "1700000000001-000000-futurenode".into(),
            node_id: "futurenode".into(),
            entity: "feed_settings".into(),
            entity_id: "01ARZ3NDEKTSV4RRFFQ69G5FAH".into(),
            op: serde_json::json!({"op": "upsert"}),
            ts: 1_700_000_000_001,
        };
        let r = push_ops(&mut b.db, &[old_item, future]).unwrap();
        assert_eq!(r.applied, 1);
        assert_eq!(r.skipped, 1);
        assert_eq!(
            b.title_of("01ARZ3NDEKTSV4RRFFQ69G5FAG").as_deref(),
            Some("Old Book")
        );
        // Defaults, not a crash, for the never-synced state.
        assert!(!b.db.is_favorite("01ARZ3NDEKTSV4RRFFQ69G5FAG").unwrap());
        assert_eq!(
            b.db.reading_state("01ARZ3NDEKTSV4RRFFQ69G5FAG").unwrap(),
            Some(("unread".into(), 0, None))
        );
    }
}
