//! AppEngine — single-writer mutation gateway (ARCHITECTURE.md Data Flow).
//!
//! Every mutation funnels through here: validate → `LibraryDb` write
//! (same-transaction `op_log`) → broadcast `DomainEvent` to all connected
//! clients (GPUI, MCP, browser connector). Heavy work (hashing, PDF parsing)
//! runs on a bounded pool (`max_concurrency = 2`) so RSS stays flat.
//!
//! Blocking contract: all `&self` methods take a short-lived std mutex and
//! perform one quick SQLite transaction. Call them directly from sync code;
//! from async daemons, either call inline (fast) or wrap in `spawn_blocking`.

pub mod backup;
pub mod settings_file;
pub mod update;

use scholara_db::{DbError, LibraryDb};
// The importer trait has to be in scope: `import` is a trait method.
use scholara_ingest::ZoteroImporter;
use scholara_ingest::identify::{PdfIdentification, PdfLine};
use scholara_ingest::resolvers::{self, Identifier, MetadataEnricher, ResolverBases};
use scholara_models::{
    AddIdentifierOutcome, AddPdfOutcome, AddPdfStatus, Annotation, Attachment, Collection, Creator,
    DomainEvent, Feed, FeedRefreshReport, FullTextHit, IndexReport, Item, ItemFilter,
    ItemMetadataPatch, ItemSort, ItemSummary, ItemType, Note, OpLogEntry, Page, PdfStatus,
    RetractionCheck, RetractionReport, SavedSearch, SavedSearchSummary, TagCount, TagOutcome,
};
use scholara_sync::{SyncError, Transport};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use thiserror::Error;
use tokio::sync::{Semaphore, broadcast};

/// Core errors.
#[derive(Debug, Error)]
pub enum CoreError {
    /// Database failure.
    #[error("db: {0}")]
    Db(#[from] DbError),
    /// IO failure.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Background task failure.
    #[error("task: {0}")]
    Task(#[from] tokio::task::JoinError),
    /// A Zotero import failed.
    #[error("import: {0}")]
    Import(#[from] scholara_ingest::IngestError),
    /// An identifier could not be parsed or resolved; nothing was added.
    #[error("{0}")]
    Identifier(String),
    /// A backup or restore was refused or failed.
    #[error("{0}")]
    Backup(#[from] backup::BackupError),
}

/// Result of one op-log exchange with a peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncOutcome {
    /// Peer ops applied by LWW replay.
    pub applied: usize,
    /// Peer ops skipped as older or duplicate.
    pub skipped: usize,
    /// Ops written back to the peer file.
    pub exported: usize,
    /// Attachment blobs uploaded to the group this sync.
    pub blobs_uploaded: usize,
    /// Attachment blobs downloaded from the group this sync.
    pub blobs_downloaded: usize,
    /// Attachments whose blob bytes are still not on this device
    /// after the sync (not held by the group, or the transport —
    /// the single file — does not carry bytes). Their rows are
    /// present and shown not-downloaded.
    pub blobs_missing: usize,
    /// Blobs refused because their bytes did not hash to their
    /// name. Nothing corrupt was stored or sent.
    pub blobs_rejected: usize,
    /// Blobs over the transport size cap, left where they are.
    pub blobs_skipped_too_large: usize,
}

/// `(wanted hashes, held (hash, path) pairs)` for one blob sync.
type BlobSyncSets = (Vec<String>, Vec<(String, std::path::PathBuf)>);

/// Content-addressed blob root for a library file: `<db dir>/blobs`.
///
/// The daemon and the desktop app must agree on this location, otherwise
/// the app cannot find an attached PDF on disk.
fn storage_root_for(db_path: &Path) -> PathBuf {
    LibraryDb::storage_root_for(db_path)
}

/// Expand a leading `~` into the user's home directory.
///
/// The desktop app shows `~/.zotero/zotero.sqlite` as the placeholder for the
/// Zotero database, so a path that starts with `~` has to work when the user
/// types it. Only `~` and `~/` are expanded — `~someone` is left alone,
/// because it names another user's home and guessing at it would be wrong.
fn expand_home(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let Some(rest) = raw.strip_prefix('~') else {
        return path.to_path_buf();
    };
    // `~someone` names another user's home: it is left exactly as it is.
    if !rest.is_empty() && !rest.starts_with(['/', '\\']) {
        return path.to_path_buf();
    }
    let Some(home) = home_dir() else {
        return path.to_path_buf();
    };
    let rest = rest.trim_start_matches(['/', '\\']);
    if rest.is_empty() {
        home
    } else {
        home.join(rest)
    }
}

/// The user's home directory.
///
/// `std::env::home_dir` is deprecated, and the environment variable is the
/// honest way to ask on both platforms.
fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// Extract chunk rows from one PDF: per page, sentence-window chunks
/// with the page number and a bounding box unioned from the page lines
/// the chunk covers (coordinate-grounded passages). Page cap keeps a
/// pathological file from eating the daemon.
fn extract_pdf_chunks(path: &Path) -> Result<Vec<scholara_db::ChunkRow>, String> {
    // PDFium when available, the pure-Rust text fallback when its shared
    // library is missing (issue #18): indexing must not silently stop
    // working on a machine without PDFium.
    let backend = scholara_pdf::open_best(path).map_err(|e| e.to_string())?;
    let pages = backend.page_count().min(2000) as u32;
    let mut out = Vec::new();
    let mut idx: i64 = 0;
    for page in 0..pages {
        let page_text = match backend.extract_text(page) {
            Ok(t) => t,
            Err(_) => continue,
        };
        let lines = page_text.lines();
        for chunk in scholara_ai::chunk_text(&page_text.text, 220, 40) {
            let text = chunk.text.trim().to_owned();
            if text.is_empty() {
                continue;
            }
            // Union the boxes of lines whose text the chunk covers.
            let mut bbox: Option<[f32; 4]> = None;
            for line in &lines {
                let needle = line.text.trim();
                if needle.len() >= 8 && text.contains(needle) {
                    let b = line.bbox;
                    bbox = Some(match bbox {
                        None => [b.left, b.top, b.right, b.bottom],
                        Some([l, t, r, bo]) => [
                            l.min(b.left),
                            t.min(b.top),
                            r.max(b.right),
                            bo.max(b.bottom),
                        ],
                    });
                }
            }
            let bbox_json = match bbox {
                Some([l, t, r, b]) => format!("[[{l:.1},{t:.1},{r:.1},{b:.1}]]"),
                None => "[]".to_owned(),
            };
            let embedding = scholara_ai::embed(&text);
            out.push((idx, text, bbox_json, Some(page as i32), Some(embedding)));
            idx += 1;
        }
    }
    Ok(out)
}

/// Trim/clear/normalise a metadata patch in place; error writes nothing.
fn validate_metadata_patch(patch: &mut ItemMetadataPatch, old: &Item) -> Result<(), CoreError> {
    fn clean(value: &mut Option<String>) {
        *value = value
            .take()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty());
    }
    patch.title = patch.title.trim().to_owned();
    if patch.title.is_empty() {
        return Err(CoreError::Identifier("title must not be empty".into()));
    }
    for creator in &patch.creators {
        if creator.family_name.trim().is_empty() {
            return Err(CoreError::Identifier(
                "every creator needs a family name".into(),
            ));
        }
    }
    for field in [
        &mut patch.date,
        &mut patch.url,
        &mut patch.container_title,
        &mut patch.volume,
        &mut patch.issue,
        &mut patch.pages,
        &mut patch.publisher,
        &mut patch.edition,
        &mut patch.abstract_text,
    ] {
        clean(field);
    }
    if let Some(year) = patch.year
        && !(1000..=2100).contains(&year)
    {
        return Err(CoreError::Identifier(format!(
            "year {year} is out of range"
        )));
    }
    // Keep date/year coherent when only the year changed.
    if patch.year != old.year
        && patch.date == old.date
        && (old.date.is_none() || old.date.as_deref() == old.year.map(|y| y.to_string()).as_deref())
    {
        patch.date = patch.year.map(|y| y.to_string());
    }
    clean(&mut patch.doi);
    if let Some(doi) = &patch.doi {
        patch.doi = Some(
            resolvers::normalize_doi(doi)
                .ok_or_else(|| CoreError::Identifier(format!("invalid DOI {doi:?}")))?,
        );
    }
    clean(&mut patch.isbn);
    if let Some(isbn) = &patch.isbn {
        patch.isbn = Some(
            resolvers::normalize_isbn(isbn)
                .ok_or_else(|| CoreError::Identifier(format!("invalid ISBN {isbn:?}")))?,
        );
    }
    clean(&mut patch.arxiv_id);
    if let Some(arxiv) = &patch.arxiv_id {
        patch.arxiv_id = Some(
            resolvers::normalize_arxiv_id(arxiv)
                .ok_or_else(|| CoreError::Identifier(format!("invalid arXiv id {arxiv:?}")))?,
        );
    }
    clean(&mut patch.pmid);
    if let Some(pmid) = &patch.pmid {
        let digits = pmid.trim().trim_start_matches("pmid:").trim();
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return Err(CoreError::Identifier(format!("invalid PMID {pmid:?}")));
        }
        patch.pmid = Some(digits.to_owned());
    }
    clean(&mut patch.issn);
    if let Some(issn) = &patch.issn {
        let compact: String = issn.chars().filter(|c| *c != '-').collect();
        let valid = compact.len() == 8
            && compact[..7].chars().all(|c| c.is_ascii_digit())
            && compact[7..]
                .chars()
                .all(|c| c.is_ascii_digit() || c == 'X' || c == 'x');
        if !valid {
            return Err(CoreError::Identifier(format!("invalid ISSN {issn:?}")));
        }
        patch.issn = Some(format!("{}-{}", &compact[..4], compact[4..].to_uppercase()));
    }
    if let Some(url) = &patch.url
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Err(CoreError::Identifier(format!(
            "URL must start with http:// or https://, got {url:?}"
        )));
    }
    Ok(())
}

/// Map a sync failure onto the core error type.
///
/// A malformed op file is an IO-class problem for the caller: the file lives
/// on disk and cannot be replayed.
fn map_sync_err(e: SyncError) -> CoreError {
    match e {
        SyncError::Db(d) => CoreError::Db(d),
        SyncError::Io(i) => CoreError::Io(i),
        SyncError::BadFile { path, msg } => {
            CoreError::Io(std::io::Error::other(format!("bad op file {path}: {msg}")))
        }
        // A transport that cannot do its work — no git, no access to the
        // shared folder — is an IO-class problem for the caller.
        SyncError::Git(msg) => CoreError::Io(std::io::Error::other(msg)),
        SyncError::Http(msg) => CoreError::Io(std::io::Error::other(msg)),
    }
}

/// Attachment filename for a downloaded PDF: first author + year, else
/// the identifier, always filesystem-safe.
fn pdf_filename(item: &Item, id: &Identifier) -> String {
    let mut stem = String::new();
    if let Some(first) = item.creators.first() {
        stem.push_str(&first.family_name);
    }
    if let Some(year) = item.year {
        if !stem.is_empty() {
            stem.push('-');
        }
        stem.push_str(&year.to_string());
    }
    if stem.is_empty() {
        stem = id.label().replace([' ', ':', '/'], "-");
    }
    let safe: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("{safe}.pdf")
}

/// Extract the lines of a PDF's first pages for identification:
/// page 1 carries the title and usually the identifier, page 2 the
/// rest of a book's front matter, page 3 is slack for a cover sheet.
/// `None` when no backend can read the file (PDFium missing *and* the
/// pure-Rust fallback fails, issue #18) — identification then fails
/// soft and the caller saves a stub, so a scanned or corrupt PDF is
/// still never lost.
fn extract_first_pages_lines(path: &Path) -> Option<Vec<PdfLine>> {
    let backend = scholara_pdf::open_best(path).ok()?;
    let pages = backend.page_count().min(3) as u32;
    let mut lines = Vec::new();
    for page in 0..pages {
        let Ok(page_text) = backend.extract_text(page) else {
            continue;
        };
        lines.extend(group_glyph_lines(&page_text));
        // A page whose glyphs carry no geometry still has text.
        if lines.is_empty() && !page_text.text.trim().is_empty() {
            lines.extend(page_text.text.lines().map(|text| PdfLine {
                text: text.to_owned(),
                height: 0.0,
            }));
        }
    }
    (!lines.is_empty()).then_some(lines)
}

/// Group a page's glyphs into visual lines for identification.
///
/// `PageText::lines` groups by baseline centre, which fragments a
/// line wherever a descender (`g`, `y`) or a capital shifts the
/// centre — fine for bounding-box unions, useless for reading a
/// title. Here a glyph joins the current line when their vertical
/// spans overlap substantially, so a whole typeset line stays one
/// line and its height is the largest glyph height on it (the
/// font-size proxy: the title is set in the biggest type).
fn group_glyph_lines(page_text: &scholara_pdf::PageText) -> Vec<PdfLine> {
    let mut lines: Vec<PdfLine> = Vec::new();
    let mut text = String::new();
    let (mut top, mut bottom, mut height) = (0.0f32, 0.0f32, 0.0f32);
    fn flush(text: &mut String, height: f32, lines: &mut Vec<PdfLine>) {
        if text.trim().is_empty() {
            text.clear();
        } else {
            lines.push(PdfLine {
                text: std::mem::take(text),
                height,
            });
        }
    }
    for glyph in &page_text.chars {
        if glyph.ch == '\n' || glyph.ch == '\r' {
            flush(&mut text, height, &mut lines);
            height = 0.0;
            continue;
        }
        let bbox = glyph.bbox;
        if text.is_empty() {
            top = bbox.top;
            bottom = bbox.bottom;
            height = bbox.height();
            text.push(glyph.ch);
            continue;
        }
        let overlap = bottom.min(bbox.bottom) - top.max(bbox.top);
        let joins = if bbox.height() <= 0.0 {
            // Spaces carry no height: they belong to the line whose
            // span contains their centre.
            let centre = (bbox.top + bbox.bottom) / 2.0;
            centre >= top - 2.0 && centre <= bottom + 2.0
        } else {
            overlap > 0.4 * bbox.height().min(height.max(1.0))
        };
        if joins {
            top = top.min(bbox.top);
            bottom = bottom.max(bbox.bottom);
            height = height.max(bbox.height());
            text.push(glyph.ch);
        } else {
            flush(&mut text, height, &mut lines);
            top = bbox.top;
            bottom = bbox.bottom;
            height = bbox.height();
            text.push(glyph.ch);
        }
    }
    flush(&mut text, height, &mut lines);
    lines
}

/// Stub title from a filename: the stem verbatim, so the user
/// recognises the file they dropped.
fn filename_title(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().trim().to_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "Untitled PDF".to_owned())
}

/// Stamp every identifier the PDF itself carried onto an item that
/// is missing it (the resolved record may omit the arXiv id of the
/// published version, and vice versa).
fn stamp_pdf_identifiers(item: &mut Item, found: &PdfIdentification) {
    if item.doi.is_none() {
        item.doi = found.doi.clone();
    }
    if item.arxiv_id.is_none() {
        item.arxiv_id = found.arxiv_id.clone();
    }
    if item.isbn.is_none() {
        item.isbn = found.isbn.clone();
    }
}

/// The single writer. Share with `Arc<AppEngine>`; never construct two
/// engines on the same `library.sqlite`.
pub struct AppEngine {
    db: Arc<Mutex<LibraryDb>>,
    events: broadcast::Sender<DomainEvent>,
    heavy: Arc<Semaphore>,
    /// The library file this engine owns (backup/restore need it).
    db_path: PathBuf,
    /// Root of the content-addressed blob store (`<db dir>/blobs`).
    storage_root: PathBuf,
    /// Metadata resolver for the magic-wand add-by-identifier flow.
    enricher: MetadataEnricher,
}

impl AppEngine {
    /// Open (or create) `library.sqlite` for writing.
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, CoreError> {
        Self::open_with_resolvers(db_path, ResolverBases::default())
    }

    /// Open with explicit resolver bases (tests point them at a mock
    /// server; production uses the public free APIs).
    pub fn open_with_resolvers(
        db_path: impl AsRef<Path>,
        bases: ResolverBases,
    ) -> Result<Self, CoreError> {
        let path = db_path.as_ref();
        Ok(Self {
            db: Arc::new(Mutex::new(LibraryDb::open_rw(path)?)),
            events: broadcast::channel(64).0,
            heavy: Arc::new(Semaphore::new(2)),
            db_path: path.to_path_buf(),
            storage_root: storage_root_for(path),
            enricher: MetadataEnricher::new(bases),
        })
    }

    /// Open `library.sqlite` READ-ONLY for fast, lock-free reads.
    ///
    /// A reader never writes, so it is safe to run alongside the daemon's
    /// writer — this is the path the CLI and the desktop app use for list
    /// queries. The file must already exist (created by [`AppEngine::open`]);
    /// a read-only open cannot create the schema.
    pub fn open_ro(db_path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let path = db_path.as_ref();
        Ok(Self {
            db: Arc::new(Mutex::new(LibraryDb::open_ro(path)?)),
            events: broadcast::channel(64).0,
            heavy: Arc::new(Semaphore::new(2)),
            db_path: path.to_path_buf(),
            storage_root: storage_root_for(path),
            enricher: MetadataEnricher::new(ResolverBases::default()),
        })
    }

    /// Root directory of the content-addressed blob store.
    #[must_use]
    pub fn storage_root(&self) -> &Path {
        &self.storage_root
    }

    /// The library file this engine owns.
    #[must_use]
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Back up this library to one `.zip` archive (docs/BACKUP.md).
    ///
    /// The snapshot is taken under the writer lock, so the database and
    /// its attachment list are the same instant; zipping the immutable
    /// blobs happens after the lock is released.
    pub fn create_backup(
        &self,
        output: &Path,
        settings_path: Option<&Path>,
    ) -> Result<backup::BackupReport, CoreError> {
        let snapshot = {
            let guard = self.db.lock().expect("db mutex poisoned");
            backup::snapshot_library(&guard)?
        };
        Ok(backup::write_backup_archive(
            &snapshot,
            &self.storage_root,
            settings_path,
            output,
            env!("CARGO_PKG_VERSION"),
        )?)
    }

    /// Restore a backup over this library, as the single writer.
    ///
    /// The archive is validated in staging first; then, under the
    /// writer lock, the live connection is closed, safety copies are
    /// made and the restored files installed, and a fresh writer
    /// connection is opened on the restored database. Other clients
    /// keep talking to this engine throughout — this is the safe route
    /// while the daemon is running, and the only restore route the
    /// desktop app uses.
    pub fn restore_backup(
        &self,
        archive: &Path,
        settings_path: Option<&Path>,
    ) -> Result<backup::RestoreReport, CoreError> {
        let staged = backup::stage_restore(archive)?;
        let mut guard = self.db.lock().expect("db mutex poisoned");
        // Park a read-only handle on the staged copy in the slot while
        // the live file is replaced: dropping the writer connection
        // checkpoints and closes it, so the rename cannot fight an
        // open handle (Windows) or a live WAL.
        let parked = LibraryDb::open_ro(staged.db_file())?;
        let old = std::mem::replace(&mut *guard, parked);
        drop(old);
        let installed =
            backup::install_staged_restore(&staged, archive, &self.db_path, settings_path);
        // Whatever happened, the engine must end up with a writer on
        // the library file: the restored one on success, the previous
        // one (still in place, or its safety copy) on failure.
        match LibraryDb::open_rw(&self.db_path) {
            Ok(db) => *guard = db,
            Err(open_error) => {
                tracing::error!(
                    path = %self.db_path.display(),
                    error = %open_error,
                    "could not reopen the library after restore"
                );
                if installed.is_ok() {
                    return Err(CoreError::Db(open_error));
                }
            }
        }
        let report = installed?;
        let _ = self.events.send(DomainEvent {
            kind: "library.restored".into(),
            entity_id: String::new(),
            hlc: String::new(),
        });
        Ok(report)
    }

    /// Move several papers to the trash, one op-log entry each.
    /// Returns `(deleted ids, (id, error) failures)` — a failure on one
    /// paper does not stop the rest.
    pub fn delete_items(
        &self,
        ids: &[String],
        now_millis: i64,
    ) -> (Vec<String>, Vec<(String, String)>) {
        let mut deleted = Vec::new();
        let mut failed = Vec::new();
        for id in ids {
            // `delete_item` alone treats a ghost id as a no-op success;
            // a batch caller needs to know which ids were not papers.
            match self.get_item(id) {
                Ok(Some(item)) if !item.deleted => {}
                Ok(_) => {
                    failed.push((id.clone(), format!("no live paper {id}")));
                    continue;
                }
                Err(e) => {
                    failed.push((id.clone(), e.to_string()));
                    continue;
                }
            }
            match self.delete_item(id, now_millis) {
                Ok(_) => deleted.push(id.clone()),
                Err(e) => failed.push((id.clone(), e.to_string())),
            }
        }
        (deleted, failed)
    }

    /// Subscribe to `DomainEvent`s broadcast after every committed mutation.
    pub fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.events.subscribe()
    }

    /// Insert or replace an item; broadcasts `item.upserted`.
    pub fn upsert_item(&self, item: &Item) -> Result<OpLogEntry, CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .insert_item(item)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.upserted".into(),
            entity_id: entry.entity_id.clone(),
            hlc: entry.hlc.clone(),
        });
        Ok(entry)
    }

    /// Soft-delete an item (move it to the trash); broadcasts
    /// `item.deleted`. Relations, notes, attachments and chunks are
    /// preserved for restore.
    pub fn delete_item(&self, id: &str, now_millis: i64) -> Result<OpLogEntry, CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .delete_item(id, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.deleted".into(),
            entity_id: entry.entity_id.clone(),
            hlc: entry.hlc.clone(),
        });
        Ok(entry)
    }

    /// One keyset page of the trash, most recently trashed first.
    pub fn list_trashed_items(
        &self,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<ItemSummary>, CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_trashed_items(cursor, limit)?)
    }

    /// Restore a trashed item; broadcasts `item.restored`.
    pub fn restore_item(&self, id: &str, now_millis: i64) -> Result<OpLogEntry, CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .restore_item(id, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.restored".into(),
            entity_id: entry.entity_id.clone(),
            hlc: entry.hlc.clone(),
        });
        Ok(entry)
    }

    /// Permanently delete a trashed item; broadcasts
    /// `item.deleted_permanent`. Live items are refused — trash first.
    pub fn delete_item_permanent(
        &self,
        id: &str,
        now_millis: i64,
    ) -> Result<OpLogEntry, CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .delete_item_permanent(id, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.deleted_permanent".into(),
            entity_id: entry.entity_id.clone(),
            hlc: entry.hlc.clone(),
        });
        Ok(entry)
    }

    /// Insert or replace a collection; broadcasts `collection.upserted`.
    pub fn upsert_collection(
        &self,
        col: &Collection,
        now_millis: i64,
    ) -> Result<OpLogEntry, CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .upsert_collection(col, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "collection.upserted".into(),
            entity_id: entry.entity_id.clone(),
            hlc: entry.hlc.clone(),
        });
        Ok(entry)
    }

    /// Delete a collection; broadcasts `collection.deleted`.
    ///
    /// The papers in it stay in the library — only the filing decision is
    /// undone.
    pub fn delete_collection(&self, id: &str, now_millis: i64) -> Result<OpLogEntry, CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .delete_collection(id, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "collection.deleted".into(),
            entity_id: entry.entity_id.clone(),
            hlc: entry.hlc.clone(),
        });
        Ok(entry)
    }

    /// Insert or replace a saved search (smart collection); broadcasts
    /// `saved_search.upserted`. The definition syncs through the op log.
    pub fn upsert_saved_search(
        &self,
        search: &SavedSearch,
        now_millis: i64,
    ) -> Result<OpLogEntry, CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .upsert_saved_search(search, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "saved_search.upserted".into(),
            entity_id: entry.entity_id.clone(),
            hlc: entry.hlc.clone(),
        });
        Ok(entry)
    }

    /// Delete a saved search; broadcasts `saved_search.deleted`.
    pub fn delete_saved_search(&self, id: &str, now_millis: i64) -> Result<OpLogEntry, CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .delete_saved_search(id, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "saved_search.deleted".into(),
            entity_id: entry.entity_id.clone(),
            hlc: entry.hlc.clone(),
        });
        Ok(entry)
    }

    /// Saved searches with live counts (read).
    pub fn saved_search_summaries(&self) -> Result<Vec<SavedSearchSummary>, CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .saved_search_summaries()?)
    }

    /// One keyset page of a saved search's live results (read).
    pub fn saved_search_items(
        &self,
        id: &str,
        cursor: Option<&str>,
        limit: usize,
        sort: ItemSort,
    ) -> Result<Page<ItemSummary>, CoreError> {
        let guard = self.db.lock().expect("db mutex poisoned");
        let search = guard
            .get_saved_search(id)?
            .ok_or_else(|| CoreError::Identifier(format!("no saved search {id}")))?;
        Ok(guard.list_saved_search_items(&search, cursor, limit, sort)?)
    }

    /// The groups of records that look like the same paper.
    ///
    /// This is a read, so it is served straight from the database.
    /// Merge one duplicate into another (see `LibraryDb::merge_items`).
    pub fn merge_items(
        &self,
        keep_id: &str,
        drop_id: &str,
        now_millis: i64,
    ) -> Result<Item, CoreError> {
        let merged = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .merge_items(keep_id, drop_id, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.merged".into(),
            entity_id: keep_id.to_owned(),
            hlc: String::new(),
        });
        Ok(merged)
    }

    /// The existing record `item` duplicates, if any: `(id, title,
    /// matched_on)` where matched_on is `doi`/`isbn`/`arxiv`/`pmid`/
    /// `title`. Capture paths check this before inserting so saving
    /// the same paper twice files onto the record already owned.
    pub fn find_existing_duplicate(
        &self,
        item: &Item,
    ) -> Result<Option<(String, String, String)>, CoreError> {
        let hit = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .find_existing_duplicate(item)?;
        Ok(hit.map(|(id, title, matched)| (id, title, matched.to_owned())))
    }

    pub fn find_duplicates(&self) -> Result<Vec<scholara_models::DuplicateGroup>, CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .find_duplicates()?)
    }

    /// Import a Zotero library.
    ///
    /// This is the daemon's job, not the app's: the import writes to
    /// `library.sqlite`, and the daemon is the only writer of that file
    /// (AGENTS.md §3.2). It is also heavy — every attachment is hashed and
    /// copied — so it takes one of the two heavy slots.
    ///
    /// This is a blocking call: it must be made from a blocking thread
    /// (the IPC layer runs it on one), never from a Tokio worker.
    pub fn import_zotero(
        &self,
        zotero_sqlite: &Path,
        zotero_storage: &Path,
    ) -> Result<scholara_ingest::ImportReport, CoreError> {
        let _permit = self
            .heavy
            .blocking_acquire()
            .map_err(|_| CoreError::Io(std::io::Error::other("the heavy work pool is closed")))?;
        let report = {
            let mut db = self.db.lock().expect("db mutex poisoned");
            scholara_ingest::zotero::ZoteroSqliteImporter::import(
                &expand_home(zotero_sqlite),
                &expand_home(zotero_storage),
                &mut db,
                &self.storage_root,
            )?
        };
        // Imported PDFs index in the background like attached ones.
        if let Ok(attachments) = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_all_attachments()
        {
            for attachment in attachments {
                let count = self
                    .db
                    .lock()
                    .expect("db mutex poisoned")
                    .attachment_chunk_count(&attachment.id)
                    .unwrap_or(0);
                if count == 0 {
                    self.queue_index(attachment);
                }
            }
        }
        Ok(report)
    }

    /// Keyset item listing (delegates to `LibraryDb`; never full-scans).
    /// The stored text chunks of one item, oldest first.
    pub fn item_chunks(&self, item_id: &str) -> Result<Vec<scholara_models::ItemChunk>, CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_item_chunks(item_id)?)
    }

    /// Edit one paper's metadata (inspector form / CLI `edit`).
    ///
    /// The daemon loads the current record and applies only metadata
    /// fields, so tags, collections, favourite, notes and attachments
    /// can never be clobbered by a stale form. Identifiers are
    /// normalised and validated; an invalid one writes nothing.
    pub fn update_item_metadata(
        &self,
        id: &str,
        mut patch: ItemMetadataPatch,
        now_millis: i64,
    ) -> Result<Item, CoreError> {
        let mut db = self.db.lock().expect("db mutex poisoned");
        let mut item = db
            .get_item(id)?
            .ok_or_else(|| DbError::ItemNotFound(id.to_owned()))?;
        if item.deleted {
            return Err(CoreError::Identifier("item is in the trash".into()));
        }
        validate_metadata_patch(&mut patch, &item)?;
        item.item_type = patch.item_type;
        item.title = patch.title;
        item.creators = patch.creators;
        item.date = patch.date;
        item.year = patch.year;
        item.doi = patch.doi;
        item.url = patch.url;
        item.container_title = patch.container_title;
        item.volume = patch.volume;
        item.issue = patch.issue;
        item.pages = patch.pages;
        item.publisher = patch.publisher;
        item.isbn = patch.isbn;
        item.issn = patch.issn;
        item.edition = patch.edition;
        item.arxiv_id = patch.arxiv_id;
        item.pmid = patch.pmid;
        item.abstract_text = patch.abstract_text;
        item.updated_at = now_millis;
        let entry = db.insert_item(&item)?;
        drop(db);
        let _ = self.events.send(DomainEvent {
            kind: "item.upserted".into(),
            entity_id: entry.entity_id,
            hlc: entry.hlc,
        });
        Ok(item)
    }

    /// Set reading status/priority; syncs through the op log as one
    /// LWW pair (issue #33).
    pub fn set_reading_state(
        &self,
        id: &str,
        status: Option<&str>,
        priority: Option<i64>,
    ) -> Result<(), CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .set_reading_state(id, status, priority)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.reading.updated".into(),
            entity_id: id.to_owned(),
            hlc: entry.hlc,
        });
        Ok(())
    }

    /// Remember the last-read PDF page (device-local by design; see
    /// `LibraryDb::set_last_read_page`).
    pub fn set_last_read_page(&self, id: &str, page: i32) -> Result<(), CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .set_last_read_page(id, page)?)
    }

    /// `(reading_status, priority, last_read_page)`.
    pub fn reading_state(&self, id: &str) -> Result<Option<(String, i64, Option<i32>)>, CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .reading_state(id)?)
    }

    /// Check one paper's DOI against CrossRef update notices.
    /// Offline/404/no-DOI preserves the previously recorded state.
    pub async fn check_retraction(&self, id: &str) -> Result<RetractionCheck, CoreError> {
        let item = self
            .get_item(id)?
            .ok_or_else(|| CoreError::Identifier(format!("no paper {id}")))?;
        if item.deleted {
            return Err(CoreError::Identifier("paper is in the trash".into()));
        }
        let prior = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .retraction_state(id)?;
        let (prior_retracted, prior_note, prior_checked) = prior.unwrap_or((false, None, None));
        let Some(doi) = item.doi.clone().filter(|d| !d.trim().is_empty()) else {
            return Ok(RetractionCheck {
                item_id: id.to_owned(),
                doi: None,
                checked: false,
                retracted: prior_retracted,
                note: prior_note,
                notices: Vec::new(),
                checked_at: prior_checked,
            });
        };
        let notices = match self.enricher.retraction_notices(&doi).await {
            Ok(notices) => notices,
            Err(_) => {
                return Ok(RetractionCheck {
                    item_id: id.to_owned(),
                    doi: Some(doi),
                    checked: false,
                    retracted: prior_retracted,
                    note: prior_note,
                    notices: Vec::new(),
                    checked_at: prior_checked,
                });
            }
        };
        let retracted = notices
            .iter()
            .any(|n| matches!(n.kind.as_str(), "retraction" | "withdrawal"));
        let note = if notices.is_empty() {
            None
        } else {
            Some(
                notices
                    .iter()
                    .map(|n| {
                        let mut text = n.kind.replace('_', " ");
                        if let Some(date) = &n.date {
                            text.push_str(&format!(" {date}"));
                        }
                        if let Some(doi) = &n.notice_doi {
                            text.push_str(&format!(" (notice DOI {doi})"));
                        }
                        if let Some(source) = &n.source {
                            text.push_str(&format!(" via {source}"));
                        }
                        text
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        };
        let checked_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        self.db
            .lock()
            .expect("db mutex poisoned")
            .set_retraction_state(id, retracted, note.as_deref(), checked_at)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.retraction.updated".into(),
            entity_id: id.to_owned(),
            hlc: String::new(),
        });
        Ok(RetractionCheck {
            item_id: id.to_owned(),
            doi: Some(doi),
            checked: true,
            retracted,
            note,
            notices,
            checked_at: Some(checked_at),
        })
    }

    /// Check up to `limit` DOI papers, oldest check first.
    pub async fn check_retractions(&self, limit: usize) -> Result<RetractionReport, CoreError> {
        let targets = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_doi_items(limit)?;
        let mut report = RetractionReport::default();
        for (id, _title, _doi) in targets {
            match self.check_retraction(&id).await {
                Ok(result) => {
                    if result.checked {
                        report.checked += 1;
                    } else {
                        report.skipped += 1;
                    }
                    if result.retracted {
                        report.retracted += 1;
                    }
                    report.results.push(result);
                }
                Err(e) => report.errors.push(format!("{id}: {e}")),
            }
        }
        Ok(report)
    }

    /// Link two papers as related (synced).
    pub fn link_items(&self, a: &str, b: &str, now_millis: i64) -> Result<OpLogEntry, CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .link_items(a, b, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.related.updated".into(),
            entity_id: a.to_owned(),
            hlc: entry.hlc.clone(),
        });
        Ok(entry)
    }
    /// Remove a related-items link (synced).
    pub fn unlink_items(&self, a: &str, b: &str, now_millis: i64) -> Result<OpLogEntry, CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .unlink_items(a, b, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.related.updated".into(),
            entity_id: a.to_owned(),
            hlc: entry.hlc.clone(),
        });
        Ok(entry)
    }
    /// Live papers related to `id`.
    pub fn list_related(&self, id: &str) -> Result<Vec<ItemSummary>, CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_related(id)?)
    }

    /// List local RSS/Atom subscriptions.
    pub fn list_feeds(&self) -> Result<Vec<Feed>, CoreError> {
        Ok(self.db.lock().expect("db mutex poisoned").list_feeds()?)
    }

    /// Subscribe to a feed, filing entries into a collection (created
    /// from the feed name when no collection id is given).
    pub fn add_feed(
        &self,
        name: &str,
        url: &str,
        collection_id: Option<&str>,
        now_millis: i64,
    ) -> Result<Feed, CoreError> {
        scholara_ingest::feeds::validate_feed_url(url)?;
        let name = name.trim();
        if name.is_empty() {
            return Err(CoreError::Identifier("feed needs a name".into()));
        }
        let collection_id = match collection_id {
            Some(id) if !id.trim().is_empty() => id.to_owned(),
            _ => {
                let existing = self
                    .db
                    .lock()
                    .expect("db mutex poisoned")
                    .list_collections()?;
                if let Some(col) = existing.iter().find(|c| c.name.eq_ignore_ascii_case(name)) {
                    col.id.clone()
                } else {
                    let col = Collection {
                        id: ulid::Ulid::new().to_string(),
                        name: name.to_owned(),
                        parent_id: None,
                    };
                    let id = col.id.clone();
                    self.upsert_collection(&col, now_millis)?;
                    id
                }
            }
        };
        let feed = Feed {
            id: ulid::Ulid::new().to_string(),
            name: name.to_owned(),
            url: url.trim().to_owned(),
            collection_id,
            created_at: now_millis,
            last_refreshed_at: None,
            last_error: None,
        };
        let saved = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .upsert_feed(&feed)?;
        let _ = self.events.send(DomainEvent {
            kind: "feed.upserted".into(),
            entity_id: saved.id.clone(),
            hlc: String::new(),
        });
        Ok(saved)
    }

    /// Remove a feed subscription (papers already saved stay).
    pub fn delete_feed(&self, id: &str) -> Result<bool, CoreError> {
        let deleted = self.db.lock().expect("db mutex poisoned").delete_feed(id)?;
        if deleted {
            let _ = self.events.send(DomainEvent {
                kind: "feed.deleted".into(),
                entity_id: id.to_owned(),
                hlc: String::new(),
            });
        }
        Ok(deleted)
    }

    /// Refresh one feed: new entries become unread papers in its
    /// collection; known entries and duplicates are skipped/filed.
    pub async fn refresh_feed(&self, id: &str) -> Result<FeedRefreshReport, CoreError> {
        let feed = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .get_feed(id)?
            .ok_or_else(|| CoreError::Identifier(format!("no feed {id}")))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let entries = match scholara_ingest::feeds::fetch_feed(&feed.url).await {
            Ok(entries) => entries,
            Err(e) => {
                let _ = self
                    .db
                    .lock()
                    .expect("db mutex poisoned")
                    .set_feed_refresh_state(id, now, Some(&e.to_string()));
                return Err(CoreError::Identifier(format!("feed refresh failed: {e}")));
            }
        };
        let mut report = FeedRefreshReport {
            feed_id: id.to_owned(),
            fetched: entries.len(),
            ..Default::default()
        };
        for entry in entries {
            let seen = self
                .db
                .lock()
                .expect("db mutex poisoned")
                .feed_entry_seen(id, &entry.key)?;
            if seen {
                report.skipped += 1;
                continue;
            }
            let mut item = match Item::new(ItemType::JournalArticle, entry.title.clone(), now) {
                Ok(item) => item,
                Err(e) => {
                    report.errors.push(e.to_string());
                    continue;
                }
            };
            item.url = entry.link.clone();
            item.abstract_text = entry.summary.clone();
            item.doi = entry.doi.clone();
            item.arxiv_id = entry.arxiv_id.clone();
            item.date = entry.date.clone();
            item.year = entry
                .date
                .as_deref()
                .and_then(|d| {
                    d.split(|c: char| !c.is_ascii_digit())
                        .find(|part| part.len() == 4)
                        .and_then(|part| part.parse::<i32>().ok())
                })
                .filter(|y| (1000..=2100).contains(y));
            if let Some(author) = &entry.author {
                let (given, family) = match author.split_once(',') {
                    Some((family, given)) => (given.trim().to_owned(), family.trim().to_owned()),
                    None => {
                        let mut parts = author.rsplitn(2, ' ');
                        let family = parts.next().unwrap_or("").to_owned();
                        let given = parts.next().unwrap_or("").to_owned();
                        (given, family)
                    }
                };
                if !family.is_empty() {
                    item.creators.push(Creator {
                        id: ulid::Ulid::new().to_string(),
                        given_name: given,
                        family_name: family,
                        role: "author".into(),
                    });
                }
            }
            item.collections = vec![feed.collection_id.clone()];
            let existing = self
                .db
                .lock()
                .expect("db mutex poisoned")
                .find_existing_duplicate(&item)?;
            let item_id = if let Some((existing_id, _title, _matched)) = existing {
                report.duplicates += 1;
                self.db
                    .lock()
                    .expect("db mutex poisoned")
                    .add_item_to_collection(&existing_id, &feed.collection_id, now)?;
                existing_id
            } else {
                let item_id = item.id.clone();
                self.upsert_item(&item)?;
                // New items default to unread/priority 0; no reading
                // op is emitted for that default state.
                report.added += 1;
                item_id
            };
            self.db.lock().expect("db mutex poisoned").mark_feed_entry(
                id,
                &entry.key,
                Some(&item_id),
                now,
            )?;
        }
        self.db
            .lock()
            .expect("db mutex poisoned")
            .set_feed_refresh_state(id, now, None)?;
        let _ = self.events.send(DomainEvent {
            kind: "feed.refreshed".into(),
            entity_id: id.to_owned(),
            hlc: String::new(),
        });
        Ok(report)
    }

    /// Exact trash count.
    pub fn trash_count(&self) -> Result<i64, CoreError> {
        Ok(self.db.lock().expect("db mutex poisoned").trash_count()?)
    }

    /// Empty the trash permanently; one event per purged paper.
    pub fn empty_trash(&self, now_millis: i64) -> Result<usize, CoreError> {
        let entries = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .empty_trash(now_millis)?;
        for entry in &entries {
            let _ = self.events.send(DomainEvent {
                kind: "item.deleted_permanent".into(),
                entity_id: entry.entity_id.clone(),
                hlc: entry.hlc.clone(),
            });
        }
        Ok(entries.len())
    }

    /// Every collection (flat, name order; `parent_id` builds the tree).
    pub fn list_collections(&self) -> Result<Vec<Collection>, CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_collections()?)
    }

    /// Every tag with colour + live count.
    pub fn list_tags(&self) -> Result<Vec<TagCount>, CoreError> {
        Ok(self.db.lock().expect("db mutex poisoned").list_tags()?)
    }

    /// Rename / merge / recolour a tag; broadcasts `tag.updated`.
    pub fn update_tag(
        &self,
        old: &str,
        new: &str,
        color: Option<Option<&str>>,
        now_millis: i64,
    ) -> Result<TagOutcome, CoreError> {
        let (entry, outcome) = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .update_tag(old, new, color, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "tag.updated".into(),
            entity_id: outcome.tag.clone(),
            hlc: entry.hlc,
        });
        Ok(outcome)
    }

    /// Delete a tag; broadcasts `tag.deleted`.
    pub fn delete_tag(&self, name: &str, now_millis: i64) -> Result<TagOutcome, CoreError> {
        let (entry, outcome) = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .delete_tag(name, now_millis)?;
        let _ = self.events.send(DomainEvent {
            kind: "tag.deleted".into(),
            entity_id: outcome.tag.clone(),
            hlc: entry.hlc,
        });
        Ok(outcome)
    }

    /// Replace one paper's tags (add/remove in the inspector), adopting
    /// the existing vocabulary spelling case-insensitively. Syncs as an
    /// ordinary item snapshot; favourite/notes/attachments untouched.
    pub fn set_item_tags(
        &self,
        id: &str,
        tags: Vec<String>,
        now_millis: i64,
    ) -> Result<Item, CoreError> {
        let mut db = self.db.lock().expect("db mutex poisoned");
        let mut item = db
            .get_item(id)?
            .ok_or_else(|| DbError::ItemNotFound(id.to_owned()))?;
        if item.deleted {
            return Err(CoreError::Identifier("item is in the trash".into()));
        }
        let vocab = db.list_tags()?;
        let mut clean: Vec<String> = Vec::new();
        for tag in tags {
            let tag = tag.split_whitespace().collect::<Vec<_>>().join(" ");
            if tag.is_empty() || tag.chars().count() > 64 {
                continue;
            }
            let adopted = vocab
                .iter()
                .find(|t| t.tag.eq_ignore_ascii_case(&tag))
                .map(|t| t.tag.clone())
                .unwrap_or(tag);
            if !clean.iter().any(|t| t.eq_ignore_ascii_case(&adopted)) {
                clean.push(adopted);
            }
        }
        item.tags = clean;
        item.updated_at = now_millis;
        let entry = db.insert_item(&item)?;
        drop(db);
        let _ = self.events.send(DomainEvent {
            kind: "item.upserted".into(),
            entity_id: entry.entity_id,
            hlc: entry.hlc,
        });
        Ok(item)
    }

    /// Full-text search inside indexed PDFs: BM25 over chunk text fused
    /// (RRF) with hashed-embedding cosine, returning grounded passages
    /// with page numbers. Falls back to BM25 alone when the vector
    /// table is unavailable.
    pub fn search_full_text(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<FullTextHit>, CoreError> {
        let limit = limit.clamp(1, 100);
        let db = self.db.lock().expect("db mutex poisoned");
        let ranked = scholara_ai::hybrid_search(&db, query, &scholara_ai::embed(query), limit)
            .or_else(|_| {
                db.fts_chunks(query, limit)
                    .map(|rows| rows.into_iter().map(|(id, r)| (id, f64::from(r))).collect())
            })?;
        Ok(db.chunk_hits(&ranked, query)?)
    }

    /// Index one attachment now (blocking): extract per-page text with
    /// PDFium, chunk it, embed each chunk, replace the attachment's
    /// stored chunks atomically. Returns chunks written.
    pub fn index_attachment(&self, attachment: &Attachment) -> Result<usize, CoreError> {
        let Some(hash) = attachment.blob_hash.as_deref() else {
            return Ok(0);
        };
        let path = LibraryDb::blob_path(&self.storage_root, hash);
        if !path.exists() {
            // Synced row, bytes not here yet: not-downloaded is a
            // state, not corruption. Say so plainly.
            return Err(CoreError::Io(std::io::Error::other(format!(
                "attachment {} is not downloaded yet (sync to fetch its file)",
                attachment.filename
            ))));
        }
        let chunks =
            extract_pdf_chunks(&path).map_err(|e| CoreError::Io(std::io::Error::other(e)))?;
        let written = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .replace_attachment_chunks(&attachment.item_id, &attachment.id, &chunks)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.indexed".into(),
            entity_id: attachment.item_id.clone(),
            hlc: String::new(),
        });
        Ok(written)
    }

    /// Queue one attachment for background indexing (daemon-side; the
    /// caller — attach, download, import — never waits for PDFium).
    fn queue_index(&self, attachment: Attachment) {
        let db = self.db.clone();
        let storage_root = self.storage_root.clone();
        let events = self.events.clone();
        std::thread::spawn(move || {
            let Some(hash) = attachment.blob_hash.as_deref() else {
                return;
            };
            let path = LibraryDb::blob_path(&storage_root, hash);
            if !path.exists() {
                return; // Not downloaded yet; a later sync queues it.
            }
            match extract_pdf_chunks(&path) {
                Ok(chunks) => {
                    let written = db
                        .lock()
                        .expect("db mutex poisoned")
                        .replace_attachment_chunks(&attachment.item_id, &attachment.id, &chunks);
                    match written {
                        Ok(_) => {
                            let _ = events.send(DomainEvent {
                                kind: "item.indexed".into(),
                                entity_id: attachment.item_id.clone(),
                                hlc: String::new(),
                            });
                        }
                        Err(e) => {
                            tracing::warn!(attachment = %attachment.id, error = %e, "index write failed");
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(attachment = %attachment.id, error = %e, "PDF indexing skipped");
                }
            }
        });
    }

    /// Backfill: index every attachment that has no chunks yet (or all
    /// of them with `force`). Blocking; callers run it on a blocking
    /// thread. Extraction failures are reported, never fatal.
    pub fn index_backfill(&self, force: bool) -> Result<IndexReport, CoreError> {
        let attachments = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_all_attachments()?;
        let mut report = IndexReport::default();
        for attachment in attachments {
            if !force {
                let count = self
                    .db
                    .lock()
                    .expect("db mutex poisoned")
                    .attachment_chunk_count(&attachment.id)?;
                if count > 0 {
                    report.attachments_skipped += 1;
                    continue;
                }
            }
            match self.index_attachment(&attachment) {
                Ok(n) => {
                    report.attachments_indexed += 1;
                    report.chunks_written += n;
                }
                Err(e) => report.errors.push(format!("{}: {e}", attachment.filename)),
            }
        }
        Ok(report)
    }

    /// Every annotation stored for one item, oldest first.
    pub fn item_annotations(
        &self,
        item_id: &str,
    ) -> Result<Vec<scholara_models::Annotation>, CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_annotations(item_id)?)
    }

    /// Save a highlight / annotation.
    ///
    /// Only the daemon calls this: the desktop app proxies it over IPC.
    pub fn upsert_annotation(&self, annotation: &Annotation) -> Result<(), CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .upsert_annotation(annotation)?;
        let _ = self.events.send(DomainEvent {
            kind: "annotation.upserted".into(),
            entity_id: annotation.id.clone(),
            hlc: entry.hlc,
        });
        Ok(())
    }

    /// Delete a highlight / annotation; the tombstone syncs
    /// through the op log. Returns true when one was removed.
    pub fn delete_annotation(&self, id: &str) -> Result<bool, CoreError> {
        let removed = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .delete_annotation(id)?;
        if removed {
            let _ = self.events.send(DomainEvent {
                kind: "annotation.deleted".into(),
                entity_id: id.to_owned(),
                hlc: String::new(),
            });
        }
        Ok(removed)
    }

    /// Star or unstar an item; syncs through the op log (issue #33).
    pub fn set_favorite(&self, id: &str, favorite: bool) -> Result<(), CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .set_favorite(id, favorite)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.favorite.updated".into(),
            entity_id: id.to_owned(),
            hlc: entry.map(|e| e.hlc).unwrap_or_default(),
        });
        Ok(())
    }

    /// Insert or replace a note on an item; syncs through the op
    /// log (issue #33).
    pub fn upsert_note(&self, note: &Note) -> Result<(), CoreError> {
        let entry = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .upsert_note(note)?;
        let _ = self.events.send(DomainEvent {
            kind: "note.upserted".into(),
            entity_id: note.id.clone(),
            hlc: entry.hlc,
        });
        Ok(())
    }

    /// Delete a note; the tombstone syncs through the op log.
    /// Returns true when a note was removed.
    pub fn delete_note(&self, id: &str) -> Result<bool, CoreError> {
        let removed = self.db.lock().expect("db mutex poisoned").delete_note(id)?;
        if removed {
            let _ = self.events.send(DomainEvent {
                kind: "note.deleted".into(),
                entity_id: id.to_owned(),
                hlc: String::new(),
            });
        }
        Ok(removed)
    }

    /// Copy a PDF into the blob store and attach it to an item.
    pub fn attach_pdf(&self, item_id: &str, src_path: &Path) -> Result<Attachment, CoreError> {
        let meta = std::fs::metadata(src_path).map_err(|e| {
            CoreError::Io(std::io::Error::new(
                e.kind(),
                format!("cannot read attachment source {}: {e}", src_path.display()),
            ))
        })?;
        if !meta.is_file() {
            return Err(CoreError::Io(std::io::Error::other(format!(
                "attachment source is not a file: {}",
                src_path.display()
            ))));
        }
        let filename = src_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "attachment.pdf".to_owned());
        let mut attachment = {
            let mut guard = self.db.lock().expect("db mutex poisoned");
            let (hash, _stored) = guard.ingest_blob(src_path, self.storage_root())?;
            let attachment = guard.insert_attachment(item_id, &hash, &filename)?;
            guard.link_blob(item_id, &hash)?;
            attachment
        };
        attachment.downloaded = true;
        let _ = self.events.send(DomainEvent {
            kind: "attachment.added".into(),
            entity_id: attachment.id.clone(),
            hlc: String::new(),
        });
        // Full-text indexing runs in the background: attaching (or an
        // identifier download, which lands here) never waits for PDFium.
        self.queue_index(attachment.clone());
        Ok(attachment)
    }

    /// Magic-wand add: parse one identifier (DOI, arXiv id, ISBN, PMID),
    /// resolve its metadata from the free public APIs, refuse duplicates,
    /// insert, then try to attach a legal open-access PDF.
    ///
    /// Failure contract: an unparseable identifier, a 404 or a network
    /// error adds NOTHING (no half items). A PDF failure never rolls the
    /// metadata back; it is reported in the outcome instead.
    pub async fn add_by_identifier(
        &self,
        raw: &str,
        download_pdf: bool,
    ) -> Result<AddIdentifierOutcome, CoreError> {
        let id = resolvers::parse_identifier(raw).ok_or_else(|| {
            CoreError::Identifier(format!(
                "not a recognised DOI, arXiv ID, ISBN or PMID: {}",
                raw.trim()
            ))
        })?;
        let label = id.label();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let mut item = self
            .enricher
            .resolve_strict(&id, now_ms)
            .await
            .map_err(|e| {
                CoreError::Identifier(format!(
                    "could not resolve {label} (offline, or not found): {e}"
                ))
            })?;
        // Stamp the identifier the user actually pasted, even when the
        // upstream record omits it.
        match &id {
            Identifier::Doi(doi) => item.doi = Some(doi.clone()),
            Identifier::Arxiv(arxiv) => item.arxiv_id = Some(arxiv.clone()),
            Identifier::Isbn(isbn) => item.isbn = Some(isbn.clone()),
            Identifier::Pmid(pmid) => item.pmid = Some(pmid.clone()),
        }

        let existing = {
            let guard = self.db.lock().expect("db mutex poisoned");
            guard.find_existing_duplicate(&item)?
        };
        let (item_id, title, duplicate, matched_on) = match existing {
            Some((existing_id, existing_title, matched)) => {
                (existing_id, existing_title, true, Some(matched.to_owned()))
            }
            None => {
                let item_id = item.id.clone();
                let title = item.title.clone();
                self.upsert_item(&item)?;
                (item_id, title, false, None)
            }
        };

        let pdf = if !download_pdf {
            PdfStatus::Skipped
        } else if duplicate
            && self
                .list_attachments(&item_id)
                .map(|a| !a.is_empty())
                .unwrap_or(false)
        {
            // Already have a PDF for the existing record; do not fetch
            // a second copy.
            PdfStatus::Skipped
        } else {
            self.fetch_oa_pdf(&id, &item, &item_id).await
        };

        Ok(AddIdentifierOutcome {
            item_id,
            title,
            duplicate,
            matched_on,
            identifier_label: label,
            pdf,
        })
    }

    /// Dropped-PDF add: read the first pages, identify the paper
    /// (DOI / arXiv id / ISBN / title candidate), resolve its
    /// metadata through the same resolvers as the magic wand,
    /// refuse to duplicate an existing record, then attach the PDF
    /// itself (which also queues full-text indexing).
    ///
    /// Failure contract — the PDF is never lost: no identifier, an
    /// unresolvable identifier, an offline network, a scanned PDF
    /// with no text layer or a missing PDFium library all still save
    /// a stub (titled from the first page when a title could be
    /// read, otherwise from the filename) with the PDF attached,
    /// and the outcome message says so. The only hard errors are a
    /// missing/unreadable source file and database failures.
    ///
    /// Duplicate contract: when the identified paper is already in
    /// the library (matched on DOI, ISBN, arXiv id or exact title),
    /// no new record is created — the dropped PDF is attached to the
    /// existing record, unless that exact file is already attached
    /// to it, in which case nothing changes. The outcome reports
    /// `Duplicate` either way.
    pub async fn add_pdf(&self, src_path: &Path) -> Result<AddPdfOutcome, CoreError> {
        // Validate the source before any network or database work,
        // so a typo'd path adds nothing.
        let meta = std::fs::metadata(src_path).map_err(|e| {
            CoreError::Io(std::io::Error::new(
                e.kind(),
                format!("cannot read PDF source {}: {e}", src_path.display()),
            ))
        })?;
        if !meta.is_file() {
            return Err(CoreError::Io(std::io::Error::other(format!(
                "PDF source is not a file: {}",
                src_path.display()
            ))));
        }
        // PDFium extraction is blocking work: keep it off the async
        // worker, like the blob ingest in `attach_pdf` callers do.
        let path = src_path.to_path_buf();
        let lines = tokio::task::spawn_blocking(move || extract_first_pages_lines(&path))
            .await
            .ok()
            .flatten();
        let identification = lines
            .as_deref()
            .map(scholara_ingest::identify::identify_pdf_lines)
            .unwrap_or_default();
        self.add_pdf_identified(src_path, identification).await
    }

    /// Test seam: add a PDF whose first-pages text is given, so the
    /// mock-server tests need no PDFium and no real PDF bytes.
    #[cfg(test)]
    async fn add_pdf_with_text(
        &self,
        src_path: &Path,
        first_pages_text: &str,
    ) -> Result<AddPdfOutcome, CoreError> {
        let identification = scholara_ingest::identify::identify_pdf_text(first_pages_text);
        self.add_pdf_identified(src_path, identification).await
    }

    /// The shared tail of [`AppEngine::add_pdf`]: resolve, dedupe,
    /// insert-or-reuse, attach.
    async fn add_pdf_identified(
        &self,
        src_path: &Path,
        identification: PdfIdentification,
    ) -> Result<AddPdfOutcome, CoreError> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let primary = identification.primary_identifier();
        let identifier_label = primary.as_ref().map(Identifier::label);

        // Resolve outside the db lock; failure is soft (stub below).
        let mut resolved: Option<Item> = None;
        let mut resolve_failed = false;
        if let Some(id) = &primary {
            match self.enricher.resolve_strict(id, now_ms).await {
                Ok(mut item) => {
                    stamp_pdf_identifiers(&mut item, &identification);
                    resolved = Some(item);
                }
                Err(_) => resolve_failed = true,
            }
        }

        // The record to insert if it is not already here. A stub
        // keeps the identifiers the PDF carried, so a later edit or
        // re-add can still match on them.
        let identified = resolved.is_some();
        let title_from_page = identification.title_candidate.is_some();
        let probe = match resolved {
            Some(item) => item,
            None => {
                let kind = if identification.isbn.is_some() {
                    ItemType::Book
                } else {
                    ItemType::Preprint
                };
                let title = identification
                    .title_candidate
                    .clone()
                    .unwrap_or_else(|| filename_title(src_path));
                let mut stub = Item::new(kind, title, now_ms)
                    .map_err(|e| CoreError::Identifier(e.to_string()))?;
                stamp_pdf_identifiers(&mut stub, &identification);
                stub
            }
        };

        let existing = {
            let guard = self.db.lock().expect("db mutex poisoned");
            guard.find_existing_duplicate(&probe)?
        };
        let (item_id, title, status, matched_on) = match existing {
            Some((existing_id, existing_title, matched)) => (
                existing_id,
                existing_title,
                AddPdfStatus::Duplicate,
                Some(matched.to_owned()),
            ),
            None => {
                let item_id = probe.id.clone();
                let title = probe.title.clone();
                self.upsert_item(&probe)?;
                let status = if identified {
                    AddPdfStatus::Identified
                } else {
                    AddPdfStatus::Stub
                };
                (item_id, title, status, None)
            }
        };

        // Attach the dropped file itself. Re-adding the exact same
        // file to the record it already hangs off is a no-op, not a
        // second attachment row.
        let already = if status == AddPdfStatus::Duplicate {
            let hash = {
                let mut file = std::fs::File::open(src_path)?;
                let mut hasher = blake3::Hasher::new();
                hasher.update_reader(&mut file)?;
                hasher.finalize().to_hex().to_string()
            };
            self.list_attachments(&item_id)?
                .into_iter()
                .find(|a| a.blob_hash.as_deref() == Some(hash.as_str()))
        } else {
            None
        };
        let (attachment, already_attached) = match already {
            Some(attachment) => (attachment, true),
            None => (self.attach_pdf(&item_id, src_path)?, false),
        };

        let message = match status {
            AddPdfStatus::Identified => format!(
                "Identified {} \u{2014} added \u{201c}{title}\u{201d} with the PDF attached",
                identifier_label.as_deref().unwrap_or("the PDF")
            ),
            AddPdfStatus::Duplicate if already_attached => format!(
                "Already in library (matched on {}) \u{2014} this PDF is already attached to \u{201c}{title}\u{201d}",
                matched_on.as_deref().unwrap_or("title")
            ),
            AddPdfStatus::Duplicate => format!(
                "Already in library (matched on {}) \u{2014} attached the PDF to \u{201c}{title}\u{201d}",
                matched_on.as_deref().unwrap_or("title")
            ),
            AddPdfStatus::Stub if resolve_failed => format!(
                "Couldn\u{2019}t fetch metadata for {} (offline, or not found) \u{2014} saved \u{201c}{title}\u{201d} as a stub with the PDF attached; edit it to fill in the details",
                identifier_label.as_deref().unwrap_or("the PDF")
            ),
            AddPdfStatus::Stub if title_from_page => format!(
                "Couldn\u{2019}t identify this PDF \u{2014} saved \u{201c}{title}\u{201d} (read from its first page) as a stub with the PDF attached"
            ),
            AddPdfStatus::Stub => format!(
                "Couldn\u{2019}t identify this PDF \u{2014} saved it as \u{201c}{title}\u{201d} from the filename, with the PDF attached"
            ),
        };

        Ok(AddPdfOutcome {
            item_id,
            title,
            status,
            matched_on,
            identifier_label,
            attachment,
            message,
        })
    }

    async fn fetch_oa_pdf(&self, id: &Identifier, item: &Item, item_id: &str) -> PdfStatus {
        let Some(candidate) = self.enricher.find_oa_pdf(id, item).await else {
            return PdfStatus::NoOpenAccess;
        };
        // Downloads get a longer leash than metadata lookups.
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let bytes = match resolvers::download_pdf(&client, &candidate.url, resolvers::MAX_PDF_BYTES)
            .await
        {
            Ok(bytes) => bytes,
            Err(e) => {
                return PdfStatus::Failed {
                    reason: e.to_string(),
                };
            }
        };
        // Stage through a temp file so the bytes take the exact same
        // blob/attachment path as a manually attached PDF.
        let filename = pdf_filename(item, id);
        let staged = self
            .storage_root
            .join(format!(".download-{}.pdf", ulid::Ulid::new()));
        let attach = (|| -> Result<Attachment, CoreError> {
            if let Some(parent) = staged.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&staged, &bytes)?;
            // attach_pdf names the attachment after the source file, so
            // stage under the final filename in a private temp dir.
            let dir = self
                .storage_root
                .join(format!(".download-{}", ulid::Ulid::new()));
            std::fs::create_dir_all(&dir)?;
            let named = dir.join(&filename);
            std::fs::rename(&staged, &named)?;
            let result = self.attach_pdf(item_id, &named);
            let _ = std::fs::remove_dir_all(&dir);
            result
        })();
        let _ = std::fs::remove_file(&staged);
        match attach {
            Ok(attachment) => PdfStatus::Downloaded {
                filename: attachment.filename,
                source: candidate.source.to_owned(),
            },
            Err(e) => PdfStatus::Failed {
                reason: e.to_string(),
            },
        }
    }

    /// All attachments of an item, each marked `downloaded` when
    /// its blob bytes are in this device's store. A synced
    /// attachment whose bytes have not arrived reads
    /// not-downloaded, never corrupt.
    pub fn list_attachments(&self, item_id: &str) -> Result<Vec<Attachment>, CoreError> {
        let mut attachments = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_attachments(item_id)?;
        for attachment in &mut attachments {
            attachment.downloaded = attachment
                .blob_hash
                .as_deref()
                .is_some_and(|hash| LibraryDb::blob_path(&self.storage_root, hash).exists());
        }
        Ok(attachments)
    }

    /// Delete one attachment row; the tombstone syncs through the
    /// op log. The blob bytes stay in the append-only store.
    /// Returns true when a row was removed.
    pub fn delete_attachment(&self, id: &str) -> Result<bool, CoreError> {
        let removed = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .delete_attachment(id)?;
        if removed {
            let _ = self.events.send(DomainEvent {
                kind: "attachment.deleted".into(),
                entity_id: id.to_owned(),
                hlc: String::new(),
            });
        }
        Ok(removed)
    }

    /// Rename one attachment; the new filename syncs through the
    /// op log. `None` for an unknown id.
    pub fn rename_attachment(
        &self,
        id: &str,
        filename: &str,
    ) -> Result<Option<Attachment>, CoreError> {
        let renamed = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .rename_attachment(id, filename)?;
        Ok(renamed.map(|mut attachment| {
            attachment.downloaded = attachment
                .blob_hash
                .as_deref()
                .is_some_and(|hash| LibraryDb::blob_path(&self.storage_root, hash).exists());
            attachment
        }))
    }

    /// `(wanted, held)` blob hashes for sync: wanted = attachment
    /// blobs whose file is missing locally, held = `(hash, path)`
    /// for blobs present locally. Deduplicated by hash — one blob
    /// may back several attachment rows.
    fn blob_sync_sets(&self) -> Result<BlobSyncSets, CoreError> {
        let attachments = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_all_attachments()?;
        let mut wanted: Vec<String> = Vec::new();
        let mut held: Vec<(String, std::path::PathBuf)> = Vec::new();
        for attachment in attachments {
            let Some(hash) = attachment.blob_hash else {
                continue;
            };
            if wanted.contains(&hash) || held.iter().any(|(h, _)| h == &hash) {
                continue;
            }
            let path = LibraryDb::blob_path(&self.storage_root, &hash);
            if path.exists() {
                held.push((hash, path));
            } else {
                wanted.push(hash);
            }
        }
        Ok((wanted, held))
    }

    /// Queue indexing for attachments whose blob just downloaded.
    fn queue_index_downloaded(&self, hashes: &[String]) {
        if hashes.is_empty() {
            return;
        }
        let attachments = self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_all_attachments()
            .unwrap_or_default();
        for attachment in attachments {
            if attachment
                .blob_hash
                .as_deref()
                .is_some_and(|hash| hashes.iter().any(|h| h == hash))
            {
                self.queue_index(attachment);
            }
        }
    }

    /// Exchange the op log with a group through a transport.
    ///
    /// This is what a group library is: the group's ops are replayed first
    /// (last writer wins; the ops we already have are skipped), then the ops
    /// the group is missing are sent to it. The group never receives an op
    /// it already holds, so syncing twice in a row does not grow the
    /// transport.
    ///
    /// Attachment bytes move beside the ops (issue #33): after replay,
    /// blobs this library is missing are fetched from the transport's
    /// `blobs/` area (hash-verified, then queued for indexing), and
    /// blobs held locally are uploaded (deduplicated by hash) before
    /// the ops go out, so a peer never sees an attachment row whose
    /// bytes the group could have had. A blob the group does not hold
    /// is counted missing — the row stays, shown not-downloaded.
    ///
    /// The transport does the moving — a shared folder, a Git repository —
    /// and the library does the merging, so every transport behaves the
    /// same way.
    pub fn sync_transport(&self, transport: &dyn Transport) -> Result<SyncOutcome, CoreError> {
        // Network IO happens OUTSIDE the db lock: pull first, then apply
        // and snapshot the missing ops under the lock, then push unlocked.
        // A slow server must not stall every other writer meanwhile; ops
        // written locally in between are picked up by the next sync.
        let remote_ops = transport.pull().map_err(map_sync_err)?;
        let mut outcome = SyncOutcome::default();
        let missing = {
            let mut guard = self.db.lock().expect("db mutex poisoned");
            if !remote_ops.is_empty() {
                let report =
                    scholara_sync::push_ops(&mut guard, &remote_ops).map_err(map_sync_err)?;
                outcome.applied = report.applied;
                outcome.skipped = report.skipped;
            }
            let local_ops = scholara_sync::all_ops(&guard).map_err(map_sync_err)?;
            scholara_sync::transport::ops_missing_from(&remote_ops, &local_ops)
        };
        // Blob phase, still outside the lock. Fetch what replay just
        // told us about, then offer what we hold.
        let (wanted, held) = self.blob_sync_sets()?;
        let pulled = transport
            .pull_blobs(&wanted, &self.storage_root)
            .map_err(map_sync_err)?;
        outcome.blobs_downloaded = pulled.transferred;
        outcome.blobs_missing = pulled.missing;
        outcome.blobs_rejected += pulled.rejected;
        outcome.blobs_skipped_too_large += pulled.skipped_too_large;
        self.queue_index_downloaded(&pulled.hashes);
        let pushed = transport.push_blobs(&held).map_err(map_sync_err)?;
        outcome.blobs_uploaded = pushed.transferred;
        outcome.blobs_rejected += pushed.rejected;
        outcome.blobs_skipped_too_large += pushed.skipped_too_large;
        outcome.exported = transport.push(&missing).map_err(map_sync_err)?;
        Ok(outcome)
    }

    /// Exchange the op log with a peer through one JSONL file.
    ///
    /// The peer's ops are replayed first (last-writer-wins; ops we already
    /// applied are skipped), then the merged stream is written back to the
    /// same file. A missing file simply means "nothing to import" — only the
    /// export half runs.
    ///
    /// The single file carries ops only, never attachment bytes
    /// (embedding them would break older peers' import): attachment
    /// rows arrive shown not-downloaded, counted in
    /// `blobs_missing`, until a folder/Git/WebDAV sync fetches them.
    pub fn sync_ops(&self, ops_file: &Path) -> Result<SyncOutcome, CoreError> {
        if let Some(parent) = ops_file.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let mut outcome = SyncOutcome::default();
        {
            let mut guard = self.db.lock().expect("db mutex poisoned");
            if ops_file.exists() {
                let report =
                    scholara_sync::import_ops(&mut guard, ops_file).map_err(map_sync_err)?;
                outcome.applied = report.applied;
                outcome.skipped = report.skipped;
            }
            outcome.exported = scholara_sync::export_ops(&guard, ops_file, None, 1_000_000)
                .map_err(map_sync_err)?;
        }
        outcome.blobs_missing = self.blob_sync_sets()?.0.len();
        Ok(outcome)
    }

    pub fn list_items(
        &self,
        cursor: Option<&str>,
        limit: usize,
        filter: &ItemFilter,
    ) -> Result<Page<ItemSummary>, CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_items_keyset(cursor, limit, filter)?)
    }

    /// How many operations the log holds.
    ///
    /// The group view needs it: what the group has, and what this library
    /// has of it.
    pub fn op_count(&self) -> Result<usize, CoreError> {
        let guard = self.db.lock().expect("db mutex poisoned");
        Ok(scholara_sync::all_ops(&guard).map_err(map_sync_err)?.len())
    }

    /// Full item by id, or `None`.
    pub fn get_item(&self, id: &str) -> Result<Option<Item>, CoreError> {
        Ok(self.db.lock().expect("db mutex poisoned").get_item(id)?)
    }

    /// BLAKE3-hash a file on the bounded heavy pool (max 2 concurrent).
    /// Streaming: constant memory regardless of file size.
    pub async fn hash_file_heavy(&self, path: PathBuf) -> Result<String, CoreError> {
        let _permit = self
            .heavy
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| CoreError::Io(std::io::Error::other("heavy pool shut down")))?;
        tokio::task::spawn_blocking(move || {
            let mut f = std::fs::File::open(&path)?;
            let mut hasher = blake3::Hasher::new();
            hasher.update_reader(&mut f)?;
            Ok(hasher.finalize().to_hex().to_string())
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::ItemType;
    use scholara_sync::FolderTransport;

    fn tmp_db() -> (AppEngine, PathBuf) {
        let path =
            std::env::temp_dir().join(format!("scholara-core-test-{}.sqlite", ulid::Ulid::new()));
        let _ = std::fs::remove_file(&path);
        (AppEngine::open(&path).unwrap(), path)
    }

    /// A private temp directory: the library file lives inside it, so the
    /// blob store (`<dir>/blobs`) never leaks into the shared temp root.
    fn tmp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("scholara-core-test-{}", ulid::Ulid::new()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A path that starts with `~` has to become a real path, because that
    /// is what the desktop app tells the user to type.
    #[test]
    fn expands_a_leading_tilde() {
        let Some(home) = home_dir() else {
            // No home directory in this environment: nothing to expand to.
            return;
        };
        assert_eq!(expand_home(Path::new("~")), home);
        assert_eq!(
            expand_home(Path::new("~/.zotero/zotero.sqlite")),
            home.join(".zotero").join("zotero.sqlite")
        );
        // Everything else is left exactly as it was.
        assert_eq!(
            expand_home(Path::new("/tmp/zotero.sqlite")),
            Path::new("/tmp/zotero.sqlite")
        );
        assert_eq!(
            expand_home(Path::new("~someone/zotero.sqlite")),
            Path::new("~someone/zotero.sqlite")
        );
    }

    #[test]
    fn upsert_broadcasts_event() {
        let (eng, _p) = tmp_db();
        let mut rx = eng.subscribe();
        let item = Item::new(ItemType::Book, "Engine Book", 1_700_000_000_000).unwrap();
        let entry = eng.upsert_item(&item).unwrap();
        let ev = rx.try_recv().unwrap();
        assert_eq!(ev.kind, "item.upserted");
        assert_eq!(ev.entity_id, item.id);
        assert_eq!(ev.hlc, entry.hlc);
    }

    #[test]
    fn delete_broadcasts_event() {
        let (eng, _p) = tmp_db();
        let mut rx = eng.subscribe();
        let item = Item::new(ItemType::Note, "Temp", 1_700_000_000_000).unwrap();
        eng.upsert_item(&item).unwrap();
        eng.delete_item(&item.id, 1_700_000_000_001).unwrap();
        let _ = rx.try_recv().unwrap(); // upsert
        let ev = rx.try_recv().unwrap(); // delete
        assert_eq!(ev.kind, "item.deleted");
    }

    #[test]
    fn trash_restore_and_purge_broadcast_events() {
        let (eng, _p) = tmp_db();
        let mut rx = eng.subscribe();
        let item = Item::new(ItemType::Note, "Trash Me", 1_700_000_000_000).unwrap();
        eng.upsert_item(&item).unwrap();
        eng.delete_item(&item.id, 1_700_000_000_001).unwrap();
        let trash = eng.list_trashed_items(None, 10).unwrap();
        assert_eq!(trash.items.len(), 1);
        assert_eq!(trash.items[0].id, item.id);

        eng.restore_item(&item.id, 1_700_000_000_002).unwrap();
        assert!(eng.list_trashed_items(None, 10).unwrap().items.is_empty());
        // A live item cannot be purged.
        assert!(
            eng.delete_item_permanent(&item.id, 1_700_000_000_003)
                .is_err()
        );

        eng.delete_item(&item.id, 1_700_000_000_004).unwrap();
        eng.delete_item_permanent(&item.id, 1_700_000_000_005)
            .unwrap();
        assert!(eng.get_item(&item.id).unwrap().is_none());

        let kinds: Vec<String> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|ev| ev.kind)
            .collect();
        assert_eq!(
            kinds,
            vec![
                "item.upserted",
                "item.deleted",
                "item.restored",
                "item.deleted",
                "item.deleted_permanent",
            ]
        );
    }

    #[test]
    fn engine_backup_restore_and_multi_delete() {
        let dir = tmp_dir();
        let db_path = dir.join("library.sqlite");
        let settings = dir.join("settings.json");
        std::fs::write(&settings, r#"{"theme":"ink"}"#).unwrap();
        let eng = AppEngine::open(&db_path).unwrap();
        let keep = Item::new(ItemType::Book, "Keep Me", 1_700_000_000_000).unwrap();
        let drop_a = Item::new(ItemType::Book, "Drop A", 1_700_000_000_000).unwrap();
        let drop_b = Item::new(ItemType::Book, "Drop B", 1_700_000_000_000).unwrap();
        for item in [&keep, &drop_a, &drop_b] {
            eng.upsert_item(item).unwrap();
        }

        // Multi-delete: both go to the trash, a ghost id is reported,
        // and the rest still happen.
        let (deleted, failed) = eng.delete_items(
            &[drop_a.id.clone(), "ghost".into(), drop_b.id.clone()],
            1_700_000_000_100,
        );
        assert_eq!(deleted, vec![drop_a.id.clone(), drop_b.id.clone()]);
        assert_eq!(failed.len(), 1);
        assert_eq!(eng.trash_count().unwrap(), 2);
        eng.restore_item(&drop_a.id, 1_700_000_000_200).unwrap();
        eng.restore_item(&drop_b.id, 1_700_000_000_200).unwrap();

        // Backup through the live engine, then change the library and
        // restore over it without closing the engine (the daemon route).
        let archive = dir.join("backup.zip");
        let report = eng.create_backup(&archive, Some(&settings)).unwrap();
        assert!(report.settings_included);
        eng.delete_item(&keep.id, 1_700_000_000_300).unwrap();
        eng.delete_item_permanent(&keep.id, 1_700_000_000_400)
            .unwrap();
        assert!(eng.get_item(&keep.id).unwrap().is_none());
        std::fs::write(&settings, r#"{"theme":"parchment"}"#).unwrap();

        let restored = eng.restore_backup(&archive, Some(&settings)).unwrap();
        assert!(restored.settings_restored);
        assert!(
            restored
                .safety_db
                .as_deref()
                .is_some_and(|path| Path::new(path).is_file()),
            "safety copy beside the library: {restored:?}"
        );
        // The engine kept working across the swap, on restored data.
        let back = eng.get_item(&keep.id).unwrap().expect("paper restored");
        assert_eq!(back.title, "Keep Me");
        assert_eq!(
            std::fs::read_to_string(&settings).unwrap(),
            r#"{"theme":"ink"}"#
        );
        let after = Item::new(ItemType::Book, "After Restore", 1_700_000_000_500).unwrap();
        eng.upsert_item(&after).unwrap();
        assert!(eng.get_item(&after.id).unwrap().is_some());
        drop(eng);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn heavy_hash_matches_blake3() {
        let (eng, _p) = tmp_db();
        let path = std::env::temp_dir().join("scholara-core-hash-test.txt");
        std::fs::write(&path, b"hello scholara").unwrap();
        let h = eng.hash_file_heavy(path.clone()).await.unwrap();
        assert_eq!(h, blake3::hash(b"hello scholara").to_hex().to_string());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn favorite_toggle_roundtrips() {
        let dir = tmp_dir();
        let path = dir.join("library.sqlite");
        let eng = AppEngine::open(&path).unwrap();
        let item = Item::new(ItemType::Book, "Favourite Book", 1_700_000_000_000).unwrap();
        eng.upsert_item(&item).unwrap();

        eng.set_favorite(&item.id, true).unwrap();
        {
            let ro = scholara_db::LibraryDb::open_ro(&path).unwrap();
            assert!(ro.is_favorite(&item.id).unwrap());
        }

        eng.set_favorite(&item.id, false).unwrap();
        {
            let ro = scholara_db::LibraryDb::open_ro(&path).unwrap();
            assert!(!ro.is_favorite(&item.id).unwrap());
        }

        drop(eng);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn note_upsert_is_readable() {
        let dir = tmp_dir();
        let path = dir.join("library.sqlite");
        let eng = AppEngine::open(&path).unwrap();
        let item = Item::new(ItemType::Book, "Noted Book", 1_700_000_000_000).unwrap();
        eng.upsert_item(&item).unwrap();

        let note = Note {
            id: ulid::Ulid::new().to_string(),
            item_id: item.id.clone(),
            body: "# Reading notes".to_owned(),
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_001,
        };
        eng.upsert_note(&note).unwrap();

        let ro = scholara_db::LibraryDb::open_ro(&path).unwrap();
        let notes = ro.list_notes(&item.id).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, note.id);
        assert_eq!(notes[0].body, note.body);

        drop(ro);
        drop(eng);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn metadata_edit_validates_and_preserves_the_rest() {
        let dir = tmp_dir();
        let eng = AppEngine::open(dir.join("library.sqlite")).unwrap();
        let mut item = Item::new(
            ItemType::JournalArticle,
            "Neural Widgets",
            1_700_000_000_000,
        )
        .unwrap();
        item.tags = vec!["ml".into()];
        item.year = Some(2020);
        item.date = Some("2020".into());
        eng.upsert_item(&item).unwrap();
        eng.set_favorite(&item.id, true).unwrap();

        let mut patch = ItemMetadataPatch::from_item(&item);
        patch.title = "Neural Widgets, Revised".into();
        patch.year = Some(2024);
        patch.doi = Some("https://doi.org/10.1000/XYZ".into());
        patch.container_title = Some("Journal of Examples".into());
        patch.volume = Some("12".into());
        patch.pages = Some("123-145".into());
        let updated = eng
            .update_item_metadata(&item.id, patch, 1_700_000_000_100)
            .unwrap();
        assert_eq!(updated.title, "Neural Widgets, Revised");
        assert_eq!(updated.doi.as_deref(), Some("10.1000/XYZ"));
        assert_eq!(updated.date.as_deref(), Some("2024"));
        assert_eq!(updated.tags, vec!["ml".to_string()]);
        assert_eq!(updated.created_at, item.created_at);
        let summaries = eng
            .list_items(None, 10, &ItemFilter::default())
            .unwrap()
            .items;
        assert!(summaries[0].is_favorite);

        // Invalid identifier writes nothing.
        let mut bad = ItemMetadataPatch::from_item(&updated);
        bad.isbn = Some("9780306406158".into());
        assert!(
            eng.update_item_metadata(&item.id, bad, 1_700_000_000_200)
                .is_err()
        );
        assert_eq!(
            eng.get_item(&item.id).unwrap().unwrap().title,
            "Neural Widgets, Revised"
        );
        drop(eng);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn full_text_search_returns_grounded_passages() {
        let dir = tmp_dir();
        let eng = AppEngine::open(dir.join("library.sqlite")).unwrap();
        let item = Item::new(
            ItemType::JournalArticle,
            "Neural Widgets",
            1_700_000_000_000,
        )
        .unwrap();
        eng.upsert_item(&item).unwrap();
        // Seed chunks the way the indexer writes them.
        eng.db
            .lock()
            .unwrap()
            .replace_attachment_chunks(
                &item.id,
                "att-1",
                &[
                    (
                        0,
                        "Widgets learn representations from examples.                          The widget encoder stacks attention layers."
                            .into(),
                        "[[10.0,20.0,300.0,60.0]]".into(),
                        Some(0),
                        Some(scholara_ai::embed("widgets attention encoder")),
                    ),
                    (
                        1,
                        "Cooking rice needs water and patience.".into(),
                        "[]".into(),
                        Some(4),
                        Some(scholara_ai::embed("cooking rice water")),
                    ),
                ],
            )
            .unwrap();
        let hits = eng.search_full_text("attention layers", 10).unwrap();
        assert!(!hits.is_empty(), "expected a passage hit");
        assert_eq!(hits[0].item_id, item.id);
        assert_eq!(hits[0].page, Some(0));
        assert!(hits[0].snippet.contains("attention"));
        assert!(hits[0].bbox.contains("10.0"));
        // Chunks carry page + attachment for MCP get_paper_chunks.
        let chunks = eng.item_chunks(&item.id).unwrap();
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[1].page, Some(4));
        assert_eq!(chunks[1].attachment_id.as_deref(), Some("att-1"));
        // Trashing hides passages; restoring brings them back.
        eng.delete_item(&item.id, 1_700_000_000_100).unwrap();
        assert!(
            eng.search_full_text("attention layers", 10)
                .unwrap()
                .is_empty()
        );
        eng.restore_item(&item.id, 1_700_000_000_200).unwrap();
        assert!(
            !eng.search_full_text("attention layers", 10)
                .unwrap()
                .is_empty()
        );
        drop(eng);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn attach_pdf_records_the_blob() {
        let dir = tmp_dir();
        let path = dir.join("library.sqlite");
        let eng = AppEngine::open(&path).unwrap();
        let item = Item::new(ItemType::Book, "PDF Book", 1_700_000_000_000).unwrap();
        eng.upsert_item(&item).unwrap();

        let src = dir.join("paper.pdf");
        std::fs::write(&src, b"%PDF-1.7 scholara test").unwrap();

        let attachment = eng.attach_pdf(&item.id, &src).unwrap();
        assert_eq!(attachment.filename, "paper.pdf");
        let hash = attachment.blob_hash.clone().expect("blob hash");
        assert!(!hash.is_empty());

        let list = eng.list_attachments(&item.id).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, attachment.id);

        let blob = scholara_db::LibraryDb::blob_path(eng.storage_root(), &hash);
        assert!(blob.exists(), "blob missing at {}", blob.display());

        drop(eng);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_ops_roundtrip() {
        let dir = tmp_dir();
        let path = dir.join("library.sqlite");
        let ops_file = dir.join("ops.jsonl");
        let eng = AppEngine::open(&path).unwrap();
        let item = Item::new(ItemType::JournalArticle, "Synced Paper", 1_700_000_000_000).unwrap();
        eng.upsert_item(&item).unwrap();

        // First exchange: no peer file yet → export only.
        let first = eng.sync_ops(&ops_file).unwrap();
        assert_eq!(first.applied, 0);
        assert_eq!(first.skipped, 0);
        assert_eq!(first.exported, 1);
        assert!(ops_file.exists());

        // Second exchange: the peer file holds our own op → skipped, not
        // applied twice.
        let second = eng.sync_ops(&ops_file).unwrap();
        assert_eq!(second.applied, 0);
        assert_eq!(second.skipped, 1);
        assert_eq!(second.applied + second.skipped, 1);

        // The item is still there exactly once.
        assert!(eng.get_item(&item.id).unwrap().is_some());

        drop(eng);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two libraries over a shared folder: the group converges.
    #[test]
    fn sync_transport_shares_a_group() {
        let dir = tmp_dir();
        let group = dir.join("group");
        let alice = AppEngine::open(dir.join("alice.sqlite")).unwrap();
        let bob = AppEngine::open(dir.join("bob.sqlite")).unwrap();

        let paper = Item::new(ItemType::JournalArticle, "Group Paper", 1_700_000_000_000).unwrap();
        alice.upsert_item(&paper).unwrap();

        // Alice pushes to the group, Bob pulls it in.
        let transport = FolderTransport::new(&group);
        let outcome = alice.sync_transport(&transport).unwrap();
        assert_eq!(outcome.exported, 1);

        let transport = FolderTransport::new(&group);
        let outcome = bob.sync_transport(&transport).unwrap();
        assert_eq!(outcome.applied, 1);
        assert!(bob.get_item(&paper.id).unwrap().is_some());

        // A second exchange changes nothing: the group already holds the op.
        let transport = FolderTransport::new(&group);
        let outcome = bob.sync_transport(&transport).unwrap();
        assert_eq!(outcome.applied, 0);
        assert_eq!(outcome.exported, 0);

        // And the paper Bob adds reaches Alice.
        let note = Item::new(ItemType::Preprint, "Bob's Note", 1_700_000_000_001).unwrap();
        bob.upsert_item(&note).unwrap();
        let transport = FolderTransport::new(&group);
        bob.sync_transport(&transport).unwrap();
        let transport = FolderTransport::new(&group);
        let outcome = alice.sync_transport(&transport).unwrap();
        assert_eq!(outcome.applied, 1);
        assert!(alice.get_item(&note.id).unwrap().is_some());

        drop(alice);
        drop(bob);
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// Issue #33 end to end: attach a fake PDF + highlight in A,
    /// sync through a shared folder, B holds the attachment row
    /// AND identical blob bytes (downloaded, openable/indexable),
    /// the annotation, and later the attachment delete. The
    /// single-file exchange moves the row only and reports the
    /// blob missing.
    #[test]
    fn attachment_and_annotation_sync_via_folder() {
        let dir = tmp_dir();
        // Separate directories: each library owns its blob store.
        let alice_dir = dir.join("alice");
        let bob_dir = dir.join("bob");
        std::fs::create_dir_all(&alice_dir).unwrap();
        std::fs::create_dir_all(&bob_dir).unwrap();
        let group = dir.join("group");
        let alice = AppEngine::open(alice_dir.join("library.sqlite")).unwrap();
        let bob = AppEngine::open(bob_dir.join("library.sqlite")).unwrap();

        let paper = Item::new(
            ItemType::JournalArticle,
            "Synced PDF Paper",
            1_700_000_000_000,
        )
        .unwrap();
        alice.upsert_item(&paper).unwrap();
        let pdf: &[u8] = b"%PDF-1.4 fake synced paper bytes";
        let src = dir.join("paper.pdf");
        std::fs::write(&src, pdf).unwrap();
        let attachment = alice.attach_pdf(&paper.id, &src).unwrap();
        assert!(attachment.downloaded);
        let hash = attachment.blob_hash.clone().unwrap();
        alice
            .upsert_annotation(&Annotation {
                id: "01ARZ3NDEKTSV4RRFFQ69G5FAT".into(),
                item_id: paper.id.clone(),
                chunk_id: None,
                page: Some(0),
                bbox: "[[1,2,3,4]]".into(),
                text: "highlighted claim".into(),
                note: String::new(),
                color: Some("yellow".into()),
                created_at: 10,
                updated_at: 10,
            })
            .unwrap();

        let outcome = alice.sync_transport(&FolderTransport::new(&group)).unwrap();
        assert_eq!(outcome.blobs_uploaded, 1);
        assert_eq!(outcome.blobs_missing, 0);

        // Before syncing, Bob has neither row nor bytes.
        assert!(bob.list_attachments(&paper.id).unwrap().is_empty());
        let outcome = bob.sync_transport(&FolderTransport::new(&group)).unwrap();
        assert_eq!(outcome.blobs_downloaded, 1);
        assert_eq!(outcome.blobs_missing, 0);
        let got = bob.list_attachments(&paper.id).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, attachment.id);
        assert!(got[0].downloaded, "bytes arrived with the row");
        let bob_blob = scholara_db::LibraryDb::blob_path(bob.storage_root(), &hash);
        assert_eq!(std::fs::read(&bob_blob).unwrap(), pdf, "identical bytes");
        // Openable/indexable: indexing reaches extraction (and may
        // fail on the fake PDF / missing PDFium), it does not fail
        // as not-downloaded.
        if let Err(e) = bob.index_attachment(&got[0]) {
            assert!(
                !e.to_string().contains("not downloaded"),
                "unexpected index error: {e}"
            );
        }
        let anns = bob.item_annotations(&paper.id).unwrap();
        assert_eq!(anns.len(), 1);
        assert_eq!(anns[0].text, "highlighted claim");

        // Re-sync is a no-op for blobs (dedupe both ways).
        let outcome = bob.sync_transport(&FolderTransport::new(&group)).unwrap();
        assert_eq!(outcome.blobs_downloaded, 0);
        assert_eq!(outcome.blobs_uploaded, 0);

        // Delete in A syncs: row gone in B (bytes stay in the
        // append-only store, by design).
        assert!(alice.delete_attachment(&attachment.id).unwrap());
        alice.sync_transport(&FolderTransport::new(&group)).unwrap();
        bob.sync_transport(&FolderTransport::new(&group)).unwrap();
        assert!(bob.list_attachments(&paper.id).unwrap().is_empty());
        assert!(bob_blob.exists());

        // Single-file exchange: row arrives, bytes do not, and the
        // outcome says so.
        let carol_dir = dir.join("carol");
        std::fs::create_dir_all(&carol_dir).unwrap();
        let carol = AppEngine::open(carol_dir.join("library.sqlite")).unwrap();
        let att2 = alice.attach_pdf(&paper.id, &src).unwrap();
        let ops_file = dir.join("peer.jsonl");
        alice.sync_ops(&ops_file).unwrap();
        let outcome = carol.sync_ops(&ops_file).unwrap();
        assert_eq!(outcome.blobs_missing, 1);
        let got = carol.list_attachments(&paper.id).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, att2.id);
        assert!(!got[0].downloaded, "file transport: row only");
        // …and a folder sync then fetches the bytes.
        alice.sync_transport(&FolderTransport::new(&group)).unwrap();
        let outcome = carol.sync_transport(&FolderTransport::new(&group)).unwrap();
        assert_eq!(outcome.blobs_downloaded, 1);
        assert!(carol.list_attachments(&paper.id).unwrap()[0].downloaded);

        drop(alice);
        drop(bob);
        drop(carol);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// End-to-end magic wand against a mock CrossRef/Unpaywall: resolve,
    /// insert with rich fields, attach the OA PDF, then refuse the
    /// duplicate on a second add.
    #[tokio::test]
    async fn add_by_identifier_end_to_end() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let pdf_url = format!("{base}/paper.pdf");
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let pdf_url = pdf_url.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    let (status, body) = if path.starts_with("/works/10.1000/oa") {
                        (
                            "200 OK",
                            r#"{"message":{"title":["OA Paper"],"author":[{"given":"Jane","family":"Doe"}],"type":"journal-article","DOI":"10.1000/oa","container-title":["Journal of Examples"],"volume":"12","issue":"3","page":"123-145","publisher":"Example Press","ISSN":["2049-3630"],"published":{"date-parts":[[2024]]}}}"#.to_owned(),
                        )
                    } else if path.starts_with("/works/doi") {
                        (
                            "200 OK",
                            format!(
                                r#"{{"open_access":{{"is_oa":true}},"best_oa_location":{{"pdf_url":"{pdf_url}"}}}}"#
                            ),
                        )
                    } else if path.starts_with("/10.1000/oa") {
                        (
                            "200 OK",
                            format!(
                                r#"{{"is_oa":true,"best_oa_location":{{"url_for_pdf":"{pdf_url}"}}}}"#
                            ),
                        )
                    } else if path.starts_with("/paper.pdf") {
                        ("200 OK", "%PDF-1.7 mock".to_owned())
                    } else {
                        ("404 Not Found", r#"{"error":"nope"}"#.to_owned())
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let dir = tmp_dir();
        let bases = ResolverBases {
            crossref: base.clone(),
            arxiv: base.clone(),
            openalex: base.clone(),
            open_library: base.clone(),
            google_books: base.clone(),
            pubmed: base.clone(),
            unpaywall: base.clone(),
            arxiv_pdf: base,
        };
        let eng = AppEngine::open_with_resolvers(dir.join("library.sqlite"), bases).unwrap();

        let outcome = eng
            .add_by_identifier("https://doi.org/10.1000/oa", true)
            .await
            .unwrap();
        assert!(!outcome.duplicate);
        assert_eq!(outcome.title, "OA Paper");
        assert!(matches!(outcome.pdf, PdfStatus::Downloaded { .. }));
        let item = eng.get_item(&outcome.item_id).unwrap().unwrap();
        assert_eq!(item.container_title.as_deref(), Some("Journal of Examples"));
        assert_eq!(item.volume.as_deref(), Some("12"));
        assert_eq!(item.pages.as_deref(), Some("123-145"));
        assert_eq!(item.issn.as_deref(), Some("2049-3630"));
        assert_eq!(eng.list_attachments(&outcome.item_id).unwrap().len(), 1);

        // Second add of the same DOI: duplicate, no new item, no re-fetch.
        let again = eng.add_by_identifier("10.1000/oa", true).await.unwrap();
        assert!(again.duplicate);
        assert_eq!(again.matched_on.as_deref(), Some("doi"));
        assert_eq!(again.item_id, outcome.item_id);
        assert_eq!(again.pdf, PdfStatus::Skipped);

        // Unresolvable identifier adds nothing.
        assert!(
            eng.add_by_identifier("10.9999/missing", true)
                .await
                .is_err()
        );
        assert!(eng.add_by_identifier("hello world", true).await.is_err());
        let page = eng.list_items(None, 10, &ItemFilter::default()).unwrap();
        assert_eq!(page.items.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Glyph grouping for identification: descenders and capitals
    /// must not fragment a typeset line, and the line height is the
    /// largest glyph height on it.
    #[test]
    fn glyph_lines_do_not_fragment_on_descenders() {
        use scholara_pdf::{BBox, PageText, TextChar};
        let glyph = |ch: char, top: f32, bottom: f32| TextChar {
            ch,
            bbox: BBox {
                left: 0.0,
                top,
                right: 5.0,
                bottom,
            },
        };
        // "Widgets" in 22pt: the `g` descends below the baseline,
        // then a smaller author line underneath.
        let mut chars: Vec<TextChar> = "Wid".chars().map(|c| glyph(c, 10.0, 26.0)).collect();
        chars.extend("ge".chars().map(|c| glyph(c, 14.0, 31.0)));
        chars.extend("ts".chars().map(|c| glyph(c, 11.0, 26.0)));
        chars.push(glyph('\n', 26.0, 26.0));
        chars.extend("Jane Doe".chars().map(|c| glyph(c, 40.0, 49.0)));
        let lines = group_glyph_lines(&PageText::new(String::new(), chars));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0].text, "Widgets");
        assert_eq!(lines[0].height, 17.0);
        assert_eq!(lines[1].text, "Jane Doe");
    }

    /// Mock CrossRef for the dropped-PDF tests: one known DOI,
    /// everything else 404s. Returns resolver bases pointing at it.
    async fn mock_pdf_resolvers() -> ResolverBases {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    let (status, body) = if path.starts_with("/works/10.1000/oa") {
                        (
                            "200 OK",
                            r#"{"message":{"title":["OA Paper"],"author":[{"given":"Jane","family":"Doe"}],"type":"journal-article","DOI":"10.1000/oa","container-title":["Journal of Examples"],"published":{"date-parts":[[2024]]}}}"#.to_owned(),
                        )
                    } else {
                        ("404 Not Found", r#"{"error":"nope"}"#.to_owned())
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        ResolverBases {
            crossref: base.clone(),
            arxiv: base.clone(),
            openalex: base.clone(),
            open_library: base.clone(),
            google_books: base.clone(),
            pubmed: base.clone(),
            unpaywall: base.clone(),
            arxiv_pdf: base,
        }
    }

    const PDF_FIRST_PAGE: &str = "Journal of Examples 12 (2024) 123-145\nOA Paper\nJane Doe\nAbstract\nWidgets, measured.\nhttps://doi.org/10.1000/oa";

    /// Dropped PDF with a DOI: metadata resolves, the file attaches,
    /// and dropping it again attaches to the same record instead of
    /// duplicating it (the exact same file is a no-op).
    #[tokio::test]
    async fn add_pdf_with_doi_resolves_attaches_and_dedupes() {
        let dir = tmp_dir();
        let eng =
            AppEngine::open_with_resolvers(dir.join("library.sqlite"), mock_pdf_resolvers().await)
                .unwrap();
        let src = dir.join("oa-paper.pdf");
        std::fs::write(&src, b"%PDF-1.7 fake dropped paper").unwrap();

        let outcome = eng.add_pdf_with_text(&src, PDF_FIRST_PAGE).await.unwrap();
        assert_eq!(outcome.status, AddPdfStatus::Identified);
        assert_eq!(outcome.title, "OA Paper");
        assert_eq!(outcome.identifier_label.as_deref(), Some("DOI 10.1000/oa"));
        assert_eq!(outcome.attachment.filename, "oa-paper.pdf");
        assert!(outcome.message.contains("Identified DOI 10.1000/oa"));
        let item = eng.get_item(&outcome.item_id).unwrap().unwrap();
        assert_eq!(item.doi.as_deref(), Some("10.1000/oa"));
        assert_eq!(item.container_title.as_deref(), Some("Journal of Examples"));
        assert_eq!(eng.list_attachments(&outcome.item_id).unwrap().len(), 1);

        // Same file again: duplicate, still one item, one attachment.
        let again = eng.add_pdf_with_text(&src, PDF_FIRST_PAGE).await.unwrap();
        assert_eq!(again.status, AddPdfStatus::Duplicate);
        assert_eq!(again.matched_on.as_deref(), Some("doi"));
        assert_eq!(again.item_id, outcome.item_id);
        assert_eq!(again.attachment.id, outcome.attachment.id);
        assert!(again.message.contains("already attached"));
        assert_eq!(
            eng.list_items(None, 10, &ItemFilter::default())
                .unwrap()
                .items
                .len(),
            1
        );
        assert_eq!(eng.list_attachments(&outcome.item_id).unwrap().len(), 1);

        // A different copy of the same paper attaches to the record.
        let copy = dir.join("oa-paper-copy.pdf");
        std::fs::write(&copy, b"%PDF-1.7 fake dropped paper, second copy").unwrap();
        let dup = eng.add_pdf_with_text(&copy, PDF_FIRST_PAGE).await.unwrap();
        assert_eq!(dup.status, AddPdfStatus::Duplicate);
        assert_eq!(dup.item_id, outcome.item_id);
        assert_eq!(eng.list_attachments(&outcome.item_id).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No identifier in the PDF: a stub is saved (first-page title
    /// when readable, filename otherwise) and the PDF is attached —
    /// never lost. A missing source file adds nothing.
    #[tokio::test]
    async fn add_pdf_without_identifier_keeps_a_stub() {
        let dir = tmp_dir();
        let eng = AppEngine::open(dir.join("library.sqlite")).unwrap();

        let src = dir.join("workshop-notes.pdf");
        std::fs::write(&src, b"%PDF-1.7 fake notes").unwrap();
        let text = "Workshop Notes on Widget Sorting\nJane Doe\nAbstract\nWe talked.";
        let outcome = eng.add_pdf_with_text(&src, text).await.unwrap();
        assert_eq!(outcome.status, AddPdfStatus::Stub);
        assert_eq!(outcome.title, "Workshop Notes on Widget Sorting");
        assert_eq!(outcome.identifier_label, None);
        assert!(outcome.message.contains("as a stub"));
        assert_eq!(eng.list_attachments(&outcome.item_id).unwrap().len(), 1);
        let blob = scholara_db::LibraryDb::blob_path(
            eng.storage_root(),
            outcome.attachment.blob_hash.as_deref().unwrap(),
        );
        assert!(blob.exists(), "stub PDF blob missing");

        // No readable title either (scanned page): filename title.
        let scan = dir.join("scan-0042.pdf");
        std::fs::write(&scan, b"%PDF-1.7 fake scan").unwrap();
        let outcome = eng.add_pdf_with_text(&scan, "").await.unwrap();
        assert_eq!(outcome.status, AddPdfStatus::Stub);
        assert_eq!(outcome.title, "scan-0042");
        assert!(outcome.message.contains("from the filename"));
        assert_eq!(eng.list_attachments(&outcome.item_id).unwrap().len(), 1);

        // A missing file is a hard error and adds nothing.
        assert!(
            eng.add_pdf(&dir.join("nope.pdf")).await.is_err(),
            "missing PDF must error"
        );
        assert_eq!(
            eng.list_items(None, 10, &ItemFilter::default())
                .unwrap()
                .items
                .len(),
            2
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An identifier that will not resolve (offline / 404) still
    /// saves a stub carrying the identifier, with the PDF attached.
    #[tokio::test]
    async fn add_pdf_unresolvable_doi_keeps_a_stub() {
        let dir = tmp_dir();
        let eng =
            AppEngine::open_with_resolvers(dir.join("library.sqlite"), mock_pdf_resolvers().await)
                .unwrap();
        let src = dir.join("missing-paper.pdf");
        std::fs::write(&src, b"%PDF-1.7 fake missing paper").unwrap();
        let text = "A Paper Nobody Indexed Yet\nJane Doe\ndoi: 10.9999/missing";
        let outcome = eng.add_pdf_with_text(&src, text).await.unwrap();
        assert_eq!(outcome.status, AddPdfStatus::Stub);
        assert_eq!(outcome.title, "A Paper Nobody Indexed Yet");
        assert_eq!(
            outcome.identifier_label.as_deref(),
            Some("DOI 10.9999/missing")
        );
        assert!(outcome.message.contains("as a stub"));
        let item = eng.get_item(&outcome.item_id).unwrap().unwrap();
        assert_eq!(item.doi.as_deref(), Some("10.9999/missing"));
        assert_eq!(eng.list_attachments(&outcome.item_id).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
