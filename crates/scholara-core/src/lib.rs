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

use scholara_db::{DbError, LibraryDb};
// The importer trait has to be in scope: `import` is a trait method.
use scholara_ingest::ZoteroImporter;
use scholara_ingest::resolvers::{self, Identifier, MetadataEnricher, ResolverBases};
use scholara_models::{
    AddIdentifierOutcome, Annotation, Attachment, Collection, DomainEvent, Item, ItemFilter,
    ItemSort, ItemSummary, Note, OpLogEntry, Page, PdfStatus, SavedSearch, SavedSearchSummary,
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
}

/// Content-addressed blob root for a library file: `<db dir>/blobs`.
///
/// The daemon and the desktop app must agree on this location, otherwise
/// the app cannot find an attached PDF on disk.
fn storage_root_for(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("blobs")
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

/// The single writer. Share with `Arc<AppEngine>`; never construct two
/// engines on the same `library.sqlite`.
pub struct AppEngine {
    db: Mutex<LibraryDb>,
    events: broadcast::Sender<DomainEvent>,
    heavy: Arc<Semaphore>,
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
            db: Mutex::new(LibraryDb::open_rw(path)?),
            events: broadcast::channel(64).0,
            heavy: Arc::new(Semaphore::new(2)),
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
            db: Mutex::new(LibraryDb::open_ro(path)?),
            events: broadcast::channel(64).0,
            heavy: Arc::new(Semaphore::new(2)),
            storage_root: storage_root_for(path),
            enricher: MetadataEnricher::new(ResolverBases::default()),
        })
    }

    /// Root directory of the content-addressed blob store.
    #[must_use]
    pub fn storage_root(&self) -> &Path {
        &self.storage_root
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
        let mut db = self.db.lock().expect("db mutex poisoned");
        Ok(scholara_ingest::zotero::ZoteroSqliteImporter::import(
            &expand_home(zotero_sqlite),
            &expand_home(zotero_storage),
            &mut db,
            &self.storage_root,
        )?)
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
        self.db
            .lock()
            .expect("db mutex poisoned")
            .upsert_annotation(annotation)?;
        let _ = self.events.send(DomainEvent {
            kind: "annotation.upserted".into(),
            entity_id: annotation.id.clone(),
            hlc: String::new(),
        });
        Ok(())
    }

    /// Star or unstar an item. This is a LOCAL preference: it deliberately
    /// does not append an `op_log` row, so it never syncs to other devices.
    pub fn set_favorite(&self, id: &str, favorite: bool) -> Result<(), CoreError> {
        self.db
            .lock()
            .expect("db mutex poisoned")
            .set_favorite(id, favorite)?;
        let _ = self.events.send(DomainEvent {
            kind: "item.favorite.updated".into(),
            entity_id: id.to_owned(),
            hlc: String::new(),
        });
        Ok(())
    }

    /// Insert or replace a note on an item.
    pub fn upsert_note(&self, note: &Note) -> Result<(), CoreError> {
        self.db
            .lock()
            .expect("db mutex poisoned")
            .upsert_note(note)?;
        let _ = self.events.send(DomainEvent {
            kind: "note.upserted".into(),
            entity_id: note.id.clone(),
            hlc: String::new(),
        });
        Ok(())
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
        let attachment = {
            let mut guard = self.db.lock().expect("db mutex poisoned");
            let (hash, _stored) = guard.ingest_blob(src_path, self.storage_root())?;
            let attachment = guard.insert_attachment(item_id, &hash, &filename)?;
            guard.link_blob(item_id, &hash)?;
            attachment
        };
        let _ = self.events.send(DomainEvent {
            kind: "attachment.added".into(),
            entity_id: attachment.id.clone(),
            hlc: String::new(),
        });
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

    /// All attachments of an item.
    pub fn list_attachments(&self, item_id: &str) -> Result<Vec<Attachment>, CoreError> {
        Ok(self
            .db
            .lock()
            .expect("db mutex poisoned")
            .list_attachments(item_id)?)
    }

    /// Exchange the op log with a group through a transport.
    ///
    /// This is what a group library is: the group's ops are replayed first
    /// (last writer wins; the ops we already have are skipped), then the ops
    /// the group is missing are sent to it. The group never receives an op
    /// it already holds, so syncing twice in a row does not grow the
    /// transport.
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
        outcome.exported = transport.push(&missing).map_err(map_sync_err)?;
        Ok(outcome)
    }

    /// Exchange the op log with a peer through one JSONL file.
    ///
    /// The peer's ops are replayed first (last-writer-wins; ops we already
    /// applied are skipped), then the merged stream is written back to the
    /// same file. A missing file simply means "nothing to import" — only the
    /// export half runs.
    pub fn sync_ops(&self, ops_file: &Path) -> Result<SyncOutcome, CoreError> {
        if let Some(parent) = ops_file.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let mut guard = self.db.lock().expect("db mutex poisoned");
        let mut outcome = SyncOutcome::default();
        if ops_file.exists() {
            let report = scholara_sync::import_ops(&mut guard, ops_file).map_err(map_sync_err)?;
            outcome.applied = report.applied;
            outcome.skipped = report.skipped;
        }
        outcome.exported =
            scholara_sync::export_ops(&guard, ops_file, None, 1_000_000).map_err(map_sync_err)?;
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
}
