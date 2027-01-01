//! Read-only access to `library.sqlite` for the desktop app.
//!
//! AGENTS.md §3.2: `scholara-d` is the single writer. The desktop app NEVER
//! opens the library read-write — it reads through [`LibraryDb::open_ro`] and
//! sends mutations over `scholara-ipc`. Every read here is a plain SQLite
//! query against the read-only handle.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use scholara_db::{DbError, LibraryDb};
use scholara_models::{
    Annotation, Attachment, Collection, DuplicateGroup, FullTextHit, Item, ItemFilter, ItemSort,
    ItemSummary, Note, Page, SavedSearchSummary, SidebarCounts,
};

/// A read-only handle on the library database.
#[derive(Clone)]
pub struct LibraryStore {
    db: Arc<Mutex<LibraryDb>>,
    path: PathBuf,
}

impl LibraryStore {
    /// Open the library read-only. Fails when the file does not exist — the
    /// desktop app then shows an empty state instead of creating a second
    /// writer.
    pub fn open(path: &Path) -> Result<Self, DbError> {
        let db = LibraryDb::open_ro(path)?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
            path: path.to_path_buf(),
        })
    }

    /// Path of the library file this store reads.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reopen the library file in place.
    ///
    /// After a backup restore replaces `library.sqlite`, the existing
    /// connection still points at the replaced file; reopening swaps
    /// in a handle on the restored one so reads see restored data.
    pub fn reopen(&self) -> Result<(), DbError> {
        let db = LibraryDb::open_ro(&self.path)?;
        let mut guard = self.db.lock().unwrap_or_else(|e| e.into_inner());
        *guard = db;
        Ok(())
    }

    fn with<T>(&self, f: impl FnOnce(&LibraryDb) -> T) -> T {
        // A poisoned mutex means a previous reader panicked; the database
        // handle is still valid (SQLite connections are not poisoned by a
        // failed query), so recover instead of taking the whole app down.
        let guard = self.db.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    /// One keyset page of the library.
    pub fn page(
        &self,
        cursor: Option<&str>,
        limit: usize,
        filter: &ItemFilter,
    ) -> Result<Page<ItemSummary>, DbError> {
        self.with(|db| db.list_items_keyset(cursor, limit, filter))
    }

    /// Whole-library command-palette search (issue #14): title,
    /// authors and tags over every live paper, at most `limit` rows.
    pub fn palette_search(&self, query: &str, limit: usize) -> Result<Vec<ItemSummary>, DbError> {
        self.with(|db| db.palette_search(query, limit))
    }

    /// Live sidebar counts (all / favorites / unfiled, per collection, per tag).
    pub fn counts(&self) -> Result<SidebarCounts, DbError> {
        self.with(|db| db.sidebar_counts())
    }

    /// One keyset page of the trash, most recently trashed first.
    ///
    /// A read, like the library page: it comes from the read-only
    /// handle. Only restoring or permanently deleting needs the daemon.
    /// Each row's `updated_at` is when the paper was trashed.
    pub fn trash_page(
        &self,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<ItemSummary>, DbError> {
        self.with(|db| db.list_trashed_items(cursor, limit))
    }

    /// Saved searches with live counts, for the sidebar.
    pub fn saved_searches(&self) -> Result<Vec<SavedSearchSummary>, DbError> {
        self.with(|db| db.saved_search_summaries())
    }

    /// One keyset page of a saved search's live results.
    pub fn saved_search_page(
        &self,
        id: &str,
        cursor: Option<&str>,
        limit: usize,
        sort: ItemSort,
    ) -> Result<Page<ItemSummary>, DbError> {
        self.with(|db| {
            let search = db
                .get_saved_search(id)?
                .ok_or_else(|| DbError::NotFound(format!("saved search {id}")))?;
            db.list_saved_search_items(&search, cursor, limit, sort)
        })
    }

    /// Full-text passage hits inside indexed PDFs (hybrid BM25 +
    /// hashed-embedding ranking, BM25 alone without the vector table).
    pub fn search_full_text(&self, query: &str, limit: usize) -> Result<Vec<FullTextHit>, DbError> {
        self.with(|db| {
            let ranked = scholara_ai::hybrid_search(db, query, &scholara_ai::embed(query), limit)
                .or_else(|_| {
                db.fts_chunks(query, limit).map(|rows| {
                    rows.into_iter()
                        .map(|(id, r)| (id, f64::from(r)))
                        .collect::<Vec<_>>()
                })
            })?;
            db.chunk_hits(&ranked, query)
        })
    }

    /// `(reading_status, priority, last_read_page)` for one paper.
    pub fn reading_state(&self, id: &str) -> Result<Option<(String, i64, Option<i32>)>, DbError> {
        self.with(|db| db.reading_state(id))
    }

    /// Live papers related to `id`.
    pub fn related(&self, id: &str) -> Result<Vec<scholara_models::ItemSummary>, DbError> {
        self.with(|db| db.list_related(id))
    }

    /// Local RSS/Atom subscriptions.
    pub fn feeds(&self) -> Result<Vec<scholara_models::Feed>, DbError> {
        self.with(|db| db.list_feeds())
    }

    /// A full item record, for the inspector.
    pub fn item(&self, id: &str) -> Result<Option<Item>, DbError> {
        self.with(|db| db.get_item(id))
    }

    /// Notes attached to an item.
    pub fn notes(&self, item_id: &str) -> Result<Vec<Note>, DbError> {
        self.with(|db| db.list_notes(item_id))
    }

    /// Annotations (highlights) attached to an item.
    pub fn annotations(&self, item_id: &str) -> Result<Vec<Annotation>, DbError> {
        self.with(|db| db.list_annotations(item_id))
    }

    /// All collections, for the sidebar tree.
    pub fn collections(&self) -> Result<Vec<Collection>, DbError> {
        self.with(|db| db.list_collections())
    }

    /// The groups of records that look like the same paper.
    ///
    /// This is a read, so it comes straight from the read-only handle; only
    /// removing a record needs the daemon.
    pub fn duplicates(&self) -> Result<Vec<DuplicateGroup>, DbError> {
        self.with(|db| db.find_duplicates())
    }

    /// Files attached to an item, each marked `downloaded` when its
    /// blob bytes are in this device's store (a synced attachment
    /// whose file has not arrived shows as not-downloaded).
    pub fn attachments(&self, item_id: &str) -> Result<Vec<Attachment>, DbError> {
        let mut attachments = self.with(|db| db.list_attachments(item_id))?;
        for attachment in &mut attachments {
            attachment.downloaded = attachment
                .blob_hash
                .as_deref()
                .is_some_and(|hash| self.blob_path(hash).exists());
        }
        Ok(attachments)
    }

    /// Root of the content-addressed blob store.
    ///
    /// The daemon writes blobs under `<library dir>/blobs`; the app reads
    /// them from the same place, so an attached PDF opens from disk. The rule
    /// lives in `scholara-db` so both sides cannot drift apart.
    pub fn storage_root(&self) -> PathBuf {
        storage_root_for(self.path())
    }

    /// On-disk path of an attached blob.
    pub fn blob_path(&self, hash: &str) -> PathBuf {
        LibraryDb::blob_path(&self.storage_root(), hash)
    }
}

/// The blob-store root for a library file: `<library dir>/blobs`.
fn storage_root_for(db_path: &Path) -> PathBuf {
    LibraryDb::storage_root_for(db_path)
}
