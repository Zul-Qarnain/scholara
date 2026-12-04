//! SQLite library database — single-writer (`scholara-d`) + read-only
//! zero-lock reads (`scholara-ui`). Spec 01.
//!
//! Discipline: WAL + 8 MB page cache + mmap, keyset pagination only
//! (never `SELECT *` the `items` table), every mutation appends an HLC
//! `op_log` row in the **same transaction**.

use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use scholara_models::{Collection, Creator, Item, ItemFilter, ItemSummary, OpLogEntry, Page};
use std::path::Path;
use std::sync::Mutex;
use thiserror::Error;

/// Database errors.
#[derive(Debug, Error)]
pub enum DbError {
    /// Underlying SQLite error.
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Cursor is not a valid ULID.
    #[error("invalid cursor: {0}")]
    InvalidCursor(String),
    /// Path does not exist (read-only open cannot create it).
    #[error("not found: {0}")]
    NotFound(String),
    /// JSON serialization of op payload failed.
    #[error("op encode: {0}")]
    OpEncode(#[from] serde_json::Error),
    /// IO (creating parent dirs).
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Monotonic HLC generator state. `next_hlc`/`observe_hlc` take field
/// borrows only, so they work beside an open write transaction on `conn`.
#[derive(Debug, Default)]
struct HlcState {
    last_ms: i64,
    counter: u64,
}

/// Single SQLite connection. `open_rw` = writer (`scholara-d` only),
/// `open_ro` = lock-free reader (`scholara-ui`).
///
/// `LibraryDb` is `!Sync` (`rusqlite::Connection` is): share across threads
/// only behind a mutex and run every call on a `spawn_blocking` worker —
/// never hold the lock across an `.await`. `&mut self` on writers vs `&self`
/// on readers is the compile-time single-writer signal (`open_ro` additionally
/// enforces `query_only`, so a reader fails loudly instead of writing).
pub struct LibraryDb {
    conn: Connection,
    node_id: String,
    hlc: Mutex<HlcState>,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS collections (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    parent_id TEXT REFERENCES collections(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS items (
    id TEXT PRIMARY KEY,
    item_type TEXT NOT NULL,
    title TEXT NOT NULL,
    date TEXT,
    year INTEGER,
    doi TEXT,
    url TEXT,
    deleted INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS tags (
    name TEXT PRIMARY KEY,
    color TEXT
);
CREATE TABLE IF NOT EXISTS item_tags (
    item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    tag TEXT NOT NULL REFERENCES tags(name) ON DELETE CASCADE,
    PRIMARY KEY (item_id, tag)
);
CREATE TABLE IF NOT EXISTS creators (
    id TEXT PRIMARY KEY,
    given_name TEXT NOT NULL,
    family_name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS item_creators (
    item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    creator_id TEXT NOT NULL REFERENCES creators(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    role TEXT NOT NULL DEFAULT 'author',
    PRIMARY KEY (item_id, creator_id)
);
CREATE TABLE IF NOT EXISTS item_collections (
    item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    collection_id TEXT NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    PRIMARY KEY (item_id, collection_id)
);
CREATE TABLE IF NOT EXISTS op_log (
    hlc TEXT PRIMARY KEY,
    node_id TEXT NOT NULL,
    entity TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    op TEXT NOT NULL,
    ts INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS blobs (
    hash TEXT PRIMARY KEY,
    size INTEGER NOT NULL,
    mime TEXT,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS item_blobs (
    item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    hash TEXT NOT NULL REFERENCES blobs(hash) ON DELETE CASCADE,
    PRIMARY KEY (item_id, hash)
);
CREATE TABLE IF NOT EXISTS attachments (
    id TEXT PRIMARY KEY,
    item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    blob_hash TEXT REFERENCES blobs(hash) ON DELETE SET NULL,
    filename TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_items_updated ON items(updated_at);
CREATE INDEX IF NOT EXISTS idx_items_type ON items(item_type);
CREATE INDEX IF NOT EXISTS idx_items_title ON items(title COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_item_tags_tag ON item_tags(tag);
CREATE INDEX IF NOT EXISTS idx_item_collections_cid ON item_collections(collection_id);
CREATE INDEX IF NOT EXISTS idx_oplog_entity ON op_log(entity, entity_id);
CREATE INDEX IF NOT EXISTS idx_oplog_ts ON op_log(ts);
CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(title, doi, content='items', content_rowid='rowid', tokenize='porter');
CREATE TRIGGER IF NOT EXISTS items_ai AFTER INSERT ON items BEGIN
    INSERT INTO items_fts(rowid, title, doi) VALUES (new.rowid, new.title, new.doi);
END;
CREATE TRIGGER IF NOT EXISTS items_ad AFTER DELETE ON items BEGIN
    INSERT INTO items_fts(items_fts, rowid, title, doi) VALUES ('delete', old.rowid, old.title, old.doi);
END;
DROP TRIGGER IF EXISTS items_au;
CREATE TRIGGER items_au AFTER UPDATE ON items WHEN new.deleted = 0 BEGIN
    INSERT INTO items_fts(items_fts, rowid, title, doi) VALUES ('delete', old.rowid, old.title, old.doi);
    INSERT INTO items_fts(rowid, title, doi) VALUES (new.rowid, new.title, new.doi);
END;
"#;

/// `ALTER TABLE ... ADD COLUMN` has no `IF NOT EXISTS`; tolerate re-runs.
fn add_column(conn: &Connection, ddl: &str) -> Result<(), DbError> {
    match conn.execute_batch(ddl) {
        Ok(()) => Ok(()),
        Err(e) if e.to_string().contains("duplicate column name") => Ok(()),
        Err(e) => Err(DbError::Sqlite(e)),
    }
}

/// Persistent node id for this database file (one node = one `library.sqlite`).
fn meta_get_or_init(conn: &Connection) -> Result<String, DbError> {
    let cur: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'node_id'", [], |r| {
            r.get(0)
        })
        .optional()?;
    if let Some(id) = cur {
        return Ok(id);
    }
    let id = ulid::Ulid::new().to_string();
    conn.execute(
        "INSERT INTO meta (key, value) VALUES ('node_id', ?1)",
        params![id],
    )?;
    Ok(id)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

impl HlcState {
    /// Resume just past the largest stored HLC so reopened DBs never regress.
    fn from_max_hlc(conn: &Connection) -> Result<Self, DbError> {
        // NB: `MAX()` over zero rows yields one NULL row (not zero rows),
        // so extract `Option<String>` from the cell, then flatten.
        let max: Option<Option<String>> = conn
            .query_row("SELECT MAX(hlc) FROM op_log", [], |r| r.get(0))
            .optional()?;
        let Some(hlc) = max.flatten() else {
            return Ok(Self::default());
        };
        let mut parts = hlc.splitn(3, '-');
        let ms = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let counter = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        Ok(Self {
            last_ms: ms,
            counter,
        })
    }
}

/// Escape `%`, `_`, `\` so a user filter is literal, not a pattern.
fn escape_like(q: &str) -> String {
    let mut out = String::with_capacity(q.len());
    for ch in q.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Build a safe FTS5 query: every whitespace token double-quoted, AND-joined.
/// `None` when the input has no searchable token (caller falls back to LIKE).
fn fts_query(q: &str) -> Option<String> {
    let toks: Vec<String> = q
        .split_whitespace()
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect();
    if toks.is_empty() {
        None
    } else {
        Some(toks.join(" AND "))
    }
}

impl LibraryDb {
    /// Open (or create) for writing. Only `scholara-d` uses this.
    /// First open generates a persistent node id (stored in `meta`);
    /// the HLC clock resumes past `MAX(hlc)` so restarts never regress.
    pub fn open_rw(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // 8 MB page cache (negative = KiB) + 256 MB mmap, per AGENTS.md.
        // (No `temp_store=MEMORY`: sort spill must not eat the 12–25 MB RSS budget.)
        conn.pragma_update(None, "cache_size", -8000)?;
        conn.pragma_update(None, "mmap_size", 268_435_456)?;
        // Bound WAL growth; checkpoint roughly every 1000 pages.
        conn.pragma_update(None, "journal_size_limit", 8_388_608)?;
        conn.pragma_update(None, "wal_autocheckpoint", 1000)?;
        conn.execute_batch(SCHEMA)?;
        // v0 migration: per-row last-writer HLC for LWW replay.
        add_column(
            &conn,
            "ALTER TABLE items ADD COLUMN hlc TEXT NOT NULL DEFAULT ''",
        )?;
        add_column(
            &conn,
            "ALTER TABLE collections ADD COLUMN hlc TEXT NOT NULL DEFAULT ''",
        )?;
        let node_id = meta_get_or_init(&conn)?;
        let hlc = HlcState::from_max_hlc(&conn)?;
        Ok(Self {
            conn,
            node_id,
            hlc: Mutex::new(hlc),
        })
    }

    /// Open read-only for zero-lock reads. Only `scholara-ui` uses this.
    /// The file MUST already exist (created by `open_rw`, which enables WAL);
    /// a read-only open cannot run recovery or create the schema.
    pub fn open_ro(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let path = path.as_ref();
        let conn =
            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| {
                match &e {
                    rusqlite::Error::SqliteFailure(f, _) if f.code == ErrorCode::CannotOpen => {
                        DbError::NotFound(path.display().to_string())
                    }
                    _ => DbError::Sqlite(e),
                }
            })?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.pragma_update(None, "cache_size", -8000)?;
        conn.pragma_update(None, "mmap_size", 268_435_456)?;
        conn.pragma_update(None, "query_only", "ON")?;
        Ok(Self {
            conn,
            node_id: "local".to_owned(),
            hlc: Mutex::new(HlcState::default()),
        })
    }

    /// Next HLC `(string, physical_ms)`. Monotonic across restarts (seeded
    /// from `MAX(hlc)`) and NTP step-backs (`max(now, last)`); past 999_999
    /// ops/ms the millisecond rolls forward instead of widening the counter,
    /// so `lexical == causal` order always holds for LWW replay.
    fn next_hlc(state: &Mutex<HlcState>, node_id: &str) -> (String, i64) {
        let now_ms = now_ms();
        let mut st = state.lock().expect("hlc mutex poisoned");
        let mut ms = now_ms.max(st.last_ms);
        let mut c = if ms == st.last_ms { st.counter + 1 } else { 0 };
        if c > 999_999 {
            ms = st.last_ms + 1;
            c = 0;
        }
        st.last_ms = ms;
        st.counter = c;
        (format!("{ms:013}-{c:06}-{node_id}"), ms)
    }

    /// Fold a remotely-received HLC into local state so future local HLCs
    /// sort after it. Called by `scholara-sync` after replaying a peer batch.
    pub fn observe_hlc(&self, remote: &str) {
        let mut parts = remote.splitn(3, '-');
        let (Some(ms), Some(c)) = (parts.next(), parts.next()) else {
            return;
        };
        let (Ok(ms), Ok(c)) = (ms.parse::<i64>(), c.parse::<u64>()) else {
            return;
        };
        let mut st = self.hlc.lock().expect("hlc mutex poisoned");
        if ms > st.last_ms {
            st.last_ms = ms;
            st.counter = c;
        } else if ms == st.last_ms {
            st.counter = st.counter.max(c);
        }
    }

    /// Insert or replace an item + creators/tags/collections, appending the
    /// `op_log` row in the same transaction (`BEGIN IMMEDIATE`, so a writer
    /// never deadlocks against a long-lived read snapshot).
    pub fn insert_item(&mut self, item: &Item) -> Result<OpLogEntry, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let op_json = serde_json::to_string(item)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::insert_item_rows(&tx, &self.node_id, &hlc, ms, &op_json, item)?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "items".to_owned(),
            entity_id: item.id.clone(),
            op: serde_json::from_str(&op_json)?,
            ts: ms,
        })
    }

    /// Bulk import path: all items + their ops commit atomically in one txn.
    /// Foundation for `ZoteroImporter`; generates one HLC per item.
    pub fn insert_items_batch(&mut self, items: &[Item]) -> Result<Vec<OpLogEntry>, DbError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
            let op_json = serde_json::to_string(item)?;
            Self::insert_item_rows(&tx, &self.node_id, &hlc, ms, &op_json, item)?;
            out.push(OpLogEntry {
                hlc,
                node_id: self.node_id.clone(),
                entity: "items".to_owned(),
                entity_id: item.id.clone(),
                op: serde_json::from_str(&op_json)?,
                ts: ms,
            });
        }
        tx.commit()?;
        Ok(out)
    }

    /// Soft-delete: tombstone row + `op_log` delete op in one txn. Rows are
    /// never hard-deleted (sync convergence + FTS hygiene); the FTS entry is
    /// removed explicitly since the `items_au` trigger skips deleted rows.
    pub fn delete_item(&mut self, id: &str, now_millis: i64) -> Result<OpLogEntry, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE items SET deleted = 1, updated_at = ?1, hlc = ?2 WHERE id = ?3",
            params![now_millis, hlc, id],
        )?;
        tx.execute("DELETE FROM item_tags WHERE item_id = ?1", params![id])?;
        tx.execute("DELETE FROM item_creators WHERE item_id = ?1", params![id])?;
        tx.execute(
            "DELETE FROM item_collections WHERE item_id = ?1",
            params![id],
        )?;
        tx.execute(
            "INSERT INTO items_fts(items_fts, rowid) VALUES ('delete', (SELECT rowid FROM items WHERE id = ?1))",
            params![id],
        )?;
        let op_json = serde_json::json!({"op": "delete", "id": id}).to_string();
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'items',?3,?4,?5)",
            params![hlc, self.node_id, id, op_json, ms],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "items".to_owned(),
            entity_id: id.to_owned(),
            op: serde_json::from_str(&op_json)?,
            ts: ms,
        })
    }

    /// Content-addressed blob ingest: streams `src` through BLAKE3, stores at
    /// `storage_root/ab/cd/<hash>.pdf`, dedups on hash. Returns the hex digest
    /// and whether the blob was newly stored (`false` = dedup hit).
    pub fn ingest_blob(
        &mut self,
        src: &Path,
        storage_root: &Path,
    ) -> Result<(String, bool), DbError> {
        let mut f = std::fs::File::open(src)?;
        let mut hasher = blake3::Hasher::new();
        hasher.update_reader(&mut f)?;
        let hash = hasher.finalize().to_hex().to_string();
        let size = std::fs::metadata(src)?.len().min(i64::MAX as u64) as i64;
        let dir = storage_root.join(&hash[..2]).join(&hash[2..4]);
        std::fs::create_dir_all(&dir)?;
        let exists: Option<String> = self
            .conn
            .query_row(
                "SELECT hash FROM blobs WHERE hash = ?1",
                params![hash],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_none() {
            std::fs::copy(src, dir.join(format!("{hash}.pdf")))?;
            self.conn.execute(
                "INSERT INTO blobs (hash, size, mime, created_at) VALUES (?1,?2,'application/pdf',?3)",
                params![hash, size, now_ms()],
            )?;
            Ok((hash, true))
        } else {
            Ok((hash, false))
        }
    }

    /// Link an ingested blob hash to an item (idempotent).
    pub fn link_blob(&mut self, item_id: &str, hash: &str) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO item_blobs (item_id, hash) VALUES (?1,?2) ON CONFLICT DO NOTHING",
            params![item_id, hash],
        )?;
        Ok(())
    }

    /// Row writer shared by `insert_item`/`insert_items_batch`: full item
    /// replace + same-transaction `op_log` row carrying the last-writer HLC.
    /// Associated function (no `self`) so it works beside an open transaction.
    #[allow(clippy::too_many_arguments)]
    fn insert_item_rows(
        tx: &Transaction,
        node_id: &str,
        hlc: &str,
        ms: i64,
        op_json: &str,
        item: &Item,
    ) -> Result<(), DbError> {
        tx.execute(
        "INSERT INTO items (id, item_type, title, date, year, doi, url, deleted, created_at, updated_at, hlc)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
         ON CONFLICT(id) DO UPDATE SET item_type=excluded.item_type, title=excluded.title,
           date=excluded.date, year=excluded.year, doi=excluded.doi, url=excluded.url,
           deleted=excluded.deleted, updated_at=excluded.updated_at, hlc=excluded.hlc",
        params![
            item.id,
            item.item_type.as_str(),
            item.title,
            item.date,
            item.year,
            item.doi,
            item.url,
            item.deleted,
            item.created_at,
            item.updated_at,
            hlc,
        ],
    )?;
        tx.execute(
            "DELETE FROM item_creators WHERE item_id = ?1",
            params![item.id],
        )?;
        for (pos, c) in item.creators.iter().enumerate() {
            tx.execute(
            "INSERT INTO creators (id, given_name, family_name) VALUES (?1,?2,?3)
             ON CONFLICT(id) DO UPDATE SET given_name=excluded.given_name, family_name=excluded.family_name",
            params![c.id, c.given_name, c.family_name],
        )?;
            tx.execute(
            "INSERT INTO item_creators (item_id, creator_id, position, role) VALUES (?1,?2,?3,?4)",
            params![item.id, c.id, pos as i64, c.role],
        )?;
        }
        tx.execute("DELETE FROM item_tags WHERE item_id = ?1", params![item.id])?;
        for t in &item.tags {
            tx.execute(
                "INSERT INTO tags (name) VALUES (?1) ON CONFLICT(name) DO NOTHING",
                params![t],
            )?;
            tx.execute(
                "INSERT INTO item_tags (item_id, tag) VALUES (?1,?2)",
                params![item.id, t],
            )?;
        }
        tx.execute(
            "DELETE FROM item_collections WHERE item_id = ?1",
            params![item.id],
        )?;
        for col in &item.collections {
            tx.execute(
                "INSERT INTO item_collections (item_id, collection_id) VALUES (?1,?2)
             ON CONFLICT DO NOTHING",
                params![item.id, col],
            )?;
        }
        tx.execute(
        "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'items',?3,?4,?5)",
        params![hlc, node_id, item.id, op_json, ms],
    )?;
        Ok(())
    }

    /// Insert or replace a collection, appending the `op_log` row in the same
    /// transaction (collections converge over sync like everything else).
    pub fn upsert_collection(
        &mut self,
        col: &Collection,
        now_millis: i64,
    ) -> Result<OpLogEntry, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let op_json = serde_json::to_string(col)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO collections (id, name, parent_id, created_at, updated_at, hlc) VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, parent_id=excluded.parent_id, updated_at=excluded.updated_at, hlc=excluded.hlc",
            params![col.id, col.name, col.parent_id, now_millis, now_millis, hlc],
        )?;
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'collections',?3,?4,?5)",
            params![hlc, self.node_id, col.id, op_json, ms],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "collections".to_owned(),
            entity_id: col.id.clone(),
            op: serde_json::from_str(&op_json)?,
            ts: ms,
        })
    }

    /// Keyset item listing: rows with `id > cursor`, `ORDER BY id`, over-fetch
    /// by one to compute `next_cursor`. Never scans the whole table.
    pub fn list_items_keyset(
        &self,
        cursor: Option<&str>,
        limit: usize,
        filter: &ItemFilter,
    ) -> Result<Page<ItemSummary>, DbError> {
        if let Some(c) = cursor
            && c.parse::<ulid::Ulid>().is_err()
        {
            return Err(DbError::InvalidCursor(c.to_owned()));
        }
        let limit = limit.clamp(1, 200);
        // ?1 = cursor; filters numbered explicitly from ?2 in order; LIMIT last.
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        args.push(Box::new(cursor.map(str::to_owned)));
        let mut next_idx = 2;
        let mut conds = String::new();

        if let Some(q) = &filter.query {
            if let Some(mq) = fts_query(q) {
                conds.push_str(&format!(
                    " AND i.rowid IN (SELECT rowid FROM items_fts WHERE items_fts MATCH ?{next_idx})"
                ));
                args.push(Box::new(mq));
            } else {
                conds.push_str(&format!(
                    " AND i.title LIKE '%' || ?{next_idx} || '%' ESCAPE '\\' COLLATE NOCASE"
                ));
                args.push(Box::new(escape_like(q)));
            }
            next_idx += 1;
        }
        if let Some(col) = &filter.collection_id {
            conds.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM item_collections x WHERE x.item_id = i.id AND x.collection_id = ?{next_idx})"
            ));
            args.push(Box::new(col.clone()));
            next_idx += 1;
        }
        if let Some(tag) = &filter.tag {
            conds.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM item_tags x WHERE x.item_id = i.id AND x.tag = ?{next_idx})"
            ));
            args.push(Box::new(tag.clone()));
            next_idx += 1;
        }
        if let Some(t) = &filter.item_type {
            conds.push_str(&format!(" AND i.item_type = ?{next_idx}"));
            args.push(Box::new(t.as_str()));
            next_idx += 1;
        }
        if !filter.include_deleted {
            conds.push_str(" AND i.deleted = 0");
        }
        let sql = format!(
            "SELECT i.id, i.item_type, i.title, i.year,
                    COALESCE(GROUP_CONCAT(c.family_name || ', ' || c.given_name, '; ' ORDER BY ic.position), '') AS creators
             FROM items i
             LEFT JOIN item_creators ic ON ic.item_id = i.id
             LEFT JOIN creators c ON c.id = ic.creator_id
             WHERE (?1 IS NULL OR i.id > ?1){conds}
             GROUP BY i.id, i.item_type, i.title, i.year
             ORDER BY i.id ASC LIMIT ?{next_idx}"
        );
        let fetch_n = (limit + 1) as i64;
        args.push(Box::new(fetch_n));

        let params_ref: Vec<&dyn rusqlite::ToSql> = args.iter().map(AsRef::as_ref).collect();
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(params_ref.as_slice())?;
        let mut items = Vec::new();
        while let Some(r) = rows.next()? {
            let type_str: String = r.get(1)?;
            items.push(ItemSummary {
                id: r.get(0)?,
                item_type: type_str.parse().expect("ItemType parse is infallible"),
                title: r.get(2)?,
                year: r.get(3)?,
                creators: r.get(4)?,
            });
        }
        let next_cursor = if items.len() > limit {
            items.pop();
            items.last().map(|i| i.id.clone())
        } else {
            None
        };
        Ok(Page { items, next_cursor })
    }

    /// Full item by id, or `None`. Reconstructs creators (position order),
    /// tags, and collections. Returns soft-deleted rows too (caller filters).
    pub fn get_item(&self, id: &str) -> Result<Option<Item>, DbError> {
        let row = self
            .conn
            .query_row(
                "SELECT id, item_type, title, date, year, doi, url, deleted, created_at, updated_at FROM items WHERE id = ?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<i32>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, bool>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, i64>(9)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, type_str, title, date, year, doi, url, deleted, created_at, updated_at)) =
            row
        else {
            return Ok(None);
        };
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.given_name, c.family_name, ic.role FROM item_creators ic
             JOIN creators c ON c.id = ic.creator_id WHERE ic.item_id = ?1 ORDER BY ic.position",
        )?;
        let creators = stmt
            .query_map(params![id], |r| {
                Ok(Creator {
                    id: r.get(0)?,
                    given_name: r.get(1)?,
                    family_name: r.get(2)?,
                    role: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut stmt = self
            .conn
            .prepare("SELECT tag FROM item_tags WHERE item_id = ?1 ORDER BY tag")?;
        let tags = stmt
            .query_map(params![id], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        let mut stmt = self.conn.prepare(
            "SELECT collection_id FROM item_collections WHERE item_id = ?1 ORDER BY collection_id",
        )?;
        let collections = stmt
            .query_map(params![id], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(Some(Item {
            id,
            item_type: type_str.parse().expect("ItemType parse is infallible"),
            title,
            date,
            year,
            doi,
            url,
            creators,
            tags,
            collections,
            created_at,
            updated_at,
            deleted,
        }))
    }

    /// op_log range pull for sync: `hlc > since`, `ORDER BY hlc ASC`, bounded.
    pub fn read_ops(&self, since: Option<&str>, limit: usize) -> Result<Vec<OpLogEntry>, DbError> {
        let limit = limit.clamp(1, 5000) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT hlc, node_id, entity, entity_id, op, ts FROM op_log
             WHERE (?1 IS NULL OR hlc > ?1) ORDER BY hlc ASC LIMIT ?2",
        )?;
        let raw = stmt
            .query_map(params![since, limit], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        raw.into_iter()
            .map(|(hlc, node_id, entity, entity_id, op, ts)| {
                Ok(OpLogEntry {
                    hlc,
                    node_id,
                    entity,
                    entity_id,
                    op: serde_json::from_str(&op)?,
                    ts,
                })
            })
            .collect()
    }

    /// Apply one remote op with last-writer-wins: applies only if `entry.hlc`
    /// beats the row's last-writer hlc. Records the op under its ORIGINAL hlc
    /// (PK dedups replays). Returns true when applied. Unknown entities are
    /// skipped (forward compatibility). Callers must push in hlc order —
    /// use [`Self::read_ops`].
    pub fn replay_op(&mut self, entry: &OpLogEntry) -> Result<bool, DbError> {
        match entry.entity.as_str() {
            "items" => {
                if entry.op.get("op").and_then(serde_json::Value::as_str) == Some("delete") {
                    return self.replay_delete(&entry.entity_id, entry);
                }
                let item: Item =
                    serde_json::from_value(entry.op.clone()).map_err(DbError::OpEncode)?;
                let cur: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT hlc FROM items WHERE id = ?1",
                        params![item.id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                    return Ok(false);
                }
                let op_json = serde_json::to_string(&entry.op)?;
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                Self::insert_item_rows(&tx, &entry.node_id, &entry.hlc, entry.ts, &op_json, &item)?;
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'items',?3,?4,?5)
                     ON CONFLICT(hlc) DO NOTHING",
                    params![entry.hlc, entry.node_id, entry.entity_id, op_json, entry.ts],
                )?;
                tx.commit()?;
                self.observe_hlc(&entry.hlc);
                Ok(true)
            }
            "collections" => {
                let col: Collection =
                    serde_json::from_value(entry.op.clone()).map_err(DbError::OpEncode)?;
                let cur: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT hlc FROM collections WHERE id = ?1",
                        params![col.id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                    return Ok(false);
                }
                let op_json = serde_json::to_string(&entry.op)?;
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute(
                    "INSERT INTO collections (id, name, parent_id, created_at, updated_at, hlc) VALUES (?1,?2,?3,?4,?5,?6)
                     ON CONFLICT(id) DO UPDATE SET name=excluded.name, parent_id=excluded.parent_id, updated_at=excluded.updated_at, hlc=excluded.hlc",
                    params![col.id, col.name, col.parent_id, entry.ts, entry.ts, entry.hlc],
                )?;
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'collections',?3,?4,?5)
                     ON CONFLICT(hlc) DO NOTHING",
                    params![entry.hlc, entry.node_id, entry.entity_id, op_json, entry.ts],
                )?;
                tx.commit()?;
                self.observe_hlc(&entry.hlc);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Tombstone replay for deletes (shared by [`Self::replay_op`]).
    fn replay_delete(&mut self, id: &str, entry: &OpLogEntry) -> Result<bool, DbError> {
        let cur: Option<String> = self
            .conn
            .query_row("SELECT hlc FROM items WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
            return Ok(false);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let touched = tx.execute(
            "UPDATE items SET deleted = 1, hlc = ?1 WHERE id = ?2",
            params![entry.hlc, id],
        )?;
        if touched > 0 {
            tx.execute("DELETE FROM item_tags WHERE item_id = ?1", params![id])?;
            tx.execute("DELETE FROM item_creators WHERE item_id = ?1", params![id])?;
            tx.execute(
                "DELETE FROM item_collections WHERE item_id = ?1",
                params![id],
            )?;
            tx.execute(
                "INSERT INTO items_fts(items_fts, rowid) VALUES ('delete', (SELECT rowid FROM items WHERE id = ?1))",
                params![id],
            )?;
        }
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'items',?3,?4,?5)
             ON CONFLICT(hlc) DO NOTHING",
            params![
                entry.hlc,
                entry.node_id,
                entry.entity_id,
                serde_json::to_string(&entry.op)?,
                entry.ts
            ],
        )?;
        tx.commit()?;
        self.observe_hlc(&entry.hlc);
        Ok(true)
    }

    /// Count of `op_log` rows — used by sync + tests.
    pub fn op_log_len(&self) -> Result<i64, DbError> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM op_log", [], |r| r.get(0))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::{Creator, ItemType};
    use std::sync::atomic::{AtomicU64, Ordering};

    static N: AtomicU64 = AtomicU64::new(0);

    struct TempDb {
        db: LibraryDb,
        path: std::path::PathBuf,
    }

    impl TempDb {
        fn new() -> Self {
            let n = N.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir()
                .join(format!("scholara-test-{}-{n}.sqlite", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let db = LibraryDb::open_rw(&path).unwrap();
            Self { db, path }
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
            let _ = std::fs::remove_file(self.path.with_extension("sqlite-wal"));
            let _ = std::fs::remove_file(self.path.with_extension("sqlite-shm"));
        }
    }

    fn sample(title: &str, tag: Option<&str>) -> Item {
        let mut it = Item::new(ItemType::JournalArticle, title, 1_700_000_000_000).unwrap();
        it.year = Some(2024);
        it.creators.push(Creator {
            id: ulid::Ulid::new().to_string(),
            given_name: "Jane".into(),
            family_name: "Doe".into(),
            role: "author".into(),
        });
        if let Some(t) = tag {
            it.tags.push(t.to_owned());
        }
        it
    }

    #[test]
    fn keyset_pages_cover_all_items() {
        let mut t = TempDb::new();
        for i in 0..5 {
            t.db.insert_item(&sample(&format!("Paper {i}"), None))
                .unwrap();
        }
        let f = ItemFilter::default();
        let p1 = t.db.list_items_keyset(None, 2, &f).unwrap();
        assert_eq!(p1.items.len(), 2);
        let c1 = p1.next_cursor.clone().unwrap();
        let p2 = t.db.list_items_keyset(Some(&c1), 2, &f).unwrap();
        assert_eq!(p2.items.len(), 2);
        let c2 = p2.next_cursor.clone().unwrap();
        let p3 = t.db.list_items_keyset(Some(&c2), 2, &f).unwrap();
        assert_eq!(p3.items.len(), 1);
        assert!(p3.next_cursor.is_none());
        // No overlap across pages.
        let mut ids: Vec<_> = p1
            .items
            .iter()
            .chain(&p2.items)
            .chain(&p3.items)
            .map(|i| &i.id)
            .collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 5);
    }

    #[test]
    fn filters_and_oplog() {
        let mut t = TempDb::new();
        t.db.insert_item(&sample("Deep Learning", Some("ai")))
            .unwrap();
        t.db.insert_item(&sample("Cooking Basics", Some("food")))
            .unwrap();
        assert_eq!(t.db.op_log_len().unwrap(), 2);

        let f = ItemFilter {
            query: Some("deep".into()),
            ..Default::default()
        };
        let p = t.db.list_items_keyset(None, 10, &f).unwrap();
        assert_eq!(p.items.len(), 1);

        let f = ItemFilter {
            tag: Some("food".into()),
            ..Default::default()
        };
        let p = t.db.list_items_keyset(None, 10, &f).unwrap();
        assert_eq!(p.items.len(), 1);
        assert!(p.items[0].creators.contains("Doe"));
    }

    #[test]
    fn bad_cursor_rejected() {
        let t = TempDb::new();
        let err =
            t.db.list_items_keyset(Some("not-a-ulid"), 10, &ItemFilter::default())
                .unwrap_err();
        assert!(matches!(err, DbError::InvalidCursor(_)));
    }

    #[test]
    fn creator_order_preserved() {
        let mut t = TempDb::new();
        let mut it = Item::new(ItemType::Book, "Ordered Authors", 1_700_000_000_000).unwrap();
        for (given, family) in [("Zed", "Zulu"), ("Amy", "Alpha")] {
            it.creators.push(Creator {
                id: ulid::Ulid::new().to_string(),
                given_name: given.into(),
                family_name: family.into(),
                role: "author".into(),
            });
        }
        t.db.insert_item(&it).unwrap();
        let p =
            t.db.list_items_keyset(None, 10, &ItemFilter::default())
                .unwrap();
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].creators, "Zulu, Zed; Alpha, Amy");
    }

    #[test]
    fn delete_produces_tombstone() {
        let mut t = TempDb::new();
        let it = sample("Doomed Paper", None);
        t.db.insert_item(&it).unwrap();
        assert_eq!(t.db.op_log_len().unwrap(), 1);
        let entry = t.db.delete_item(&it.id, 1_700_000_001_000).unwrap();
        assert_eq!(entry.entity_id, it.id);
        assert_eq!(entry.op["op"], "delete");
        assert_eq!(t.db.op_log_len().unwrap(), 2);
        let p =
            t.db.list_items_keyset(None, 10, &ItemFilter::default())
                .unwrap();
        assert!(p.items.is_empty());
        let f = ItemFilter {
            include_deleted: true,
            ..Default::default()
        };
        let p = t.db.list_items_keyset(None, 10, &f).unwrap();
        assert_eq!(p.items.len(), 1);
    }

    #[test]
    fn hlc_is_strictly_increasing_across_reopen() {
        let mut t = TempDb::new();
        let mut prev = String::new();
        for i in 0..10 {
            let e =
                t.db.insert_item(&sample(&format!("HLC {i}"), None))
                    .unwrap();
            assert!(e.hlc > prev, "HLC regressed: {} <= {}", e.hlc, prev);
            prev = e.hlc.clone();
            t.db.observe_hlc(&e.hlc); // self-observe must not regress
        }
        // Reopen: clock resumes past MAX(hlc), never regresses.
        let path = t.path.clone();
        let mut db2 = LibraryDb::open_rw(&path).unwrap();
        let e = db2.insert_item(&sample("After reopen", None)).unwrap();
        assert!(e.hlc > prev);
        // Remote future HLC bumps local clock past it.
        db2.observe_hlc("9999999999999-000000-remote");
        let e2 = db2.insert_item(&sample("After remote", None)).unwrap();
        assert!(e2.hlc.as_str() > "9999999999999-000000-remote");
    }

    #[test]
    fn batch_import_is_atomic() {
        let mut t = TempDb::new();
        let items: Vec<Item> = (0..5)
            .map(|i| sample(&format!("Batch {i}"), Some("b")))
            .collect();
        let entries = t.db.insert_items_batch(&items).unwrap();
        assert_eq!(entries.len(), 5);
        assert_eq!(t.db.op_log_len().unwrap(), 5);
        let p =
            t.db.list_items_keyset(None, 10, &ItemFilter::default())
                .unwrap();
        assert_eq!(p.items.len(), 5);
    }

    #[test]
    fn collection_mutation_is_logged() {
        let mut t = TempDb::new();
        let col = Collection {
            id: ulid::Ulid::new().to_string(),
            name: "Thesis".into(),
            parent_id: None,
        };
        let e = t.db.upsert_collection(&col, 1_700_000_000_000).unwrap();
        assert_eq!(e.entity, "collections");
        assert_eq!(t.db.op_log_len().unwrap(), 1);
    }

    #[test]
    fn ro_missing_file_is_not_found() {
        assert!(matches!(
            LibraryDb::open_ro("/nonexistent-dir-xyz/library.sqlite"),
            Err(DbError::NotFound(_))
        ));
    }
}
