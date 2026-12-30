//! Zotero interchange import + metadata ingest (Spec 01 §import, Spec 05).
//!
//! v0 seam: `ZoteroImporter` trait + `ImportReport`. Tier-1 resolvers live in
//! [`resolvers`]; clean-room embedded-metadata capture (citation_* /
//! Dublin Core / JSON-LD / OpenGraph / COinS + arXiv/PubMed/doi.org URL
//! rules) lives in [`embedded`]; the Tier-2 `rquickjs` runtime shell in
//! [`translators`] is not a translator corpus and ships no site rules.

pub mod embedded;
pub mod feeds;
pub mod identify;
pub mod resolvers;
pub mod translators;
pub mod zotero;

use scholara_models::Item;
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
///
/// It lives in the models crate so that the importer, the daemon and the
/// desktop app can all speak about it; it is re-exported here so the
/// importer's own API stays as it was.
pub use scholara_models::ImportReport;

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
