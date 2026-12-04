//! Zotero interchange import + metadata ingest (Spec 01 §import, Spec 05).
//!
//! v0 seam: `ZoteroImporter` trait + `ImportReport`. Tier-1 resolvers live in
//! [`resolvers`]; Tier-2 `rquickjs` translators plug in behind this boundary.

pub mod resolvers;
pub mod translators;
pub mod zotero;

use scholara_models::Item;
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

/// Ingest errors.
#[derive(Debug, Error)]
pub enum IngestError {
    /// Database failure.
    #[error("db: {0}")]
    Db(#[from] scholara_db::DbError),
    /// HTTP failure (resolvers).
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    /// IO failure (fixture files, storage dir).
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Unsupported fixture/schema version.
    #[error("unsupported: {0}")]
    Unsupported(String),
}

/// Outcome of one import run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub items_imported: usize,
    pub blobs_deduped: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

/// Zotero interchange importer (Spec 01 Required Trait): maps Zotero's EAV
/// schema + storage dir into normalized `Item`s, ingests PDF blobs
/// content-addressed, and commits through one atomic batch.
pub trait ZoteroImporter {
    fn import(
        zotero_sqlite_path: &Path,
        zotero_storage_dir: &Path,
        target_db: &mut scholara_db::LibraryDb,
        storage_root: &Path,
    ) -> Result<ImportReport, IngestError>
    where
        Self: Sized;
}

/// Normalize one raw record into an `Item` (placeholder for the EAV mapper).
#[must_use]
pub fn stub_item(title: &str, now_millis: i64) -> Item {
    Item::new(
        scholara_models::ItemType::Other("imported".into()),
        title,
        now_millis,
    )
    .expect("stub title is never blank")
}
