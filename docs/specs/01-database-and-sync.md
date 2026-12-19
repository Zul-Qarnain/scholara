# Spec 01: Database, Storage & HLC Sync (`scholara-db`, `scholara-sync`)

## Goals
- Normalized SQLite schema with WAL, `PRAGMA cache_size = -8000`, `FTS5`, and `sqlite-vec` (`int8`).
- BLAKE3 content-addressed blob storage (`blobs/ab/cd/<hash>.pdf`).
- Read-only `zotero.sqlite` importer mapping Zotero's EAV schema into Scholara's normalized tables.
- Append-only HLC `op_log` for conflict-free sync over local folders, a
  shared folder or a Git repository (`scholara-sync::transport`).

## Required Traits & APIs
- `LibraryDb::open_rw(path) -> Result<Self>` (used only by `scholara-d`)
- `LibraryDb::open_ro(path) -> Result<Self>` (used by `scholara-ui` for zero-lock reads)
- `LibraryDb::list_items_keyset(cursor, limit, filter) -> Result<Page<ItemSummary>>`
- `ZoteroImporter::import(zotero_sqlite_path, zotero_storage_dir, target_db) -> Result<ImportReport>`
- `Transport::push(ops) / Transport::pull() -> Result<Vec<OpLogEntry>>` — a
  peer file, a shared folder (`FolderTransport`) or a Git repository
  (`GitTransport`). One batch per file, so two members never write the same
  one and a merge is never a real conflict.

## Acceptance Tests
1. Import a fixture `zotero.sqlite` with collections, tags, creators, and PDFs; verify zero data loss and deduplicated BLAKE3 blobs.
2. Insert 10,000 synthetic items; verify keyset page fetch completes in < 5ms and process RSS stays < 20 MB.
3. Replay two divergent `op_log` streams from two mock nodes; verify deterministic LWW convergence.
