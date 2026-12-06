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
use scholara_models::{
    Annotation, Collection, DomainEvent, Item, ItemFilter, ItemSummary, OpLogEntry, Page,
};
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
}

/// The single writer. Share with `Arc<AppEngine>`; never construct two
/// engines on the same `library.sqlite`.
pub struct AppEngine {
    db: Mutex<LibraryDb>,
    events: broadcast::Sender<DomainEvent>,
    heavy: Arc<Semaphore>,
}

impl AppEngine {
    /// Open (or create) `library.sqlite` for writing.
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, CoreError> {
        Ok(Self {
            db: Mutex::new(LibraryDb::open_rw(db_path)?),
            events: broadcast::channel(64).0,
            heavy: Arc::new(Semaphore::new(2)),
        })
    }

    /// Open `library.sqlite` READ-ONLY for fast, lock-free reads.
    ///
    /// A reader never writes, so it is safe to run alongside the daemon's
    /// writer — this is the path the CLI and the desktop app use for list
    /// queries. The file must already exist (created by [`AppEngine::open`]);
    /// a read-only open cannot create the schema.
    pub fn open_ro(db_path: impl AsRef<Path>) -> Result<Self, CoreError> {
        Ok(Self {
            db: Mutex::new(LibraryDb::open_ro(db_path)?),
            events: broadcast::channel(64).0,
            heavy: Arc::new(Semaphore::new(2)),
        })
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

    /// Soft-delete an item; broadcasts `item.deleted`.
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

    /// Keyset item listing (delegates to `LibraryDb`; never full-scans).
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

    fn tmp_db() -> (AppEngine, PathBuf) {
        let path =
            std::env::temp_dir().join(format!("scholara-core-test-{}.sqlite", ulid::Ulid::new()));
        let _ = std::fs::remove_file(&path);
        (AppEngine::open(&path).unwrap(), path)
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

    #[tokio::test]
    async fn heavy_hash_matches_blake3() {
        let (eng, _p) = tmp_db();
        let path = std::env::temp_dir().join("scholara-core-hash-test.txt");
        std::fs::write(&path, b"hello scholara").unwrap();
        let h = eng.hash_file_heavy(path.clone()).await.unwrap();
        assert_eq!(h, blake3::hash(b"hello scholara").to_hex().to_string());
        let _ = std::fs::remove_file(&path);
    }
}
