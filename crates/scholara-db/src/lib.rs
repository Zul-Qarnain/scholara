//! SQLite library database — single-writer (`scholara-d`) + read-only
//! zero-lock reads (`scholara-ui`). Spec 01.
//!
//! Discipline: WAL + 8 MB page cache + mmap, keyset pagination only
//! (never `SELECT *` the `items` table), every mutation appends an HLC
//! `op_log` row in the **same transaction**.

use rusqlite::{Connection, OpenFlags, params};
use scholara_models::{Collection, Item, ItemFilter, ItemSummary, OpLogEntry, Page};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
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
    /// JSON serialization of op payload failed.
    #[error("op encode: {0}")]
    OpEncode(#[from] serde_json::Error),
    /// IO (creating parent dirs).
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Single SQLite connection. `open_rw` = writer (`scholara-d` only),
/// `open_ro` = lock-free reader (`scholara-ui`).
pub struct LibraryDb {
    conn: Connection,
    node_id: String,
    hlc_counter: AtomicU64,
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
CREATE INDEX IF NOT EXISTS idx_items_updated ON items(updated_at);
CREATE INDEX IF NOT EXISTS idx_oplog_entity ON op_log(entity, entity_id);
CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(title, doi, tokenize='porter');
CREATE TRIGGER IF NOT EXISTS items_ai AFTER INSERT ON items BEGIN
    INSERT INTO items_fts(rowid, title, doi) VALUES (new.rowid, new.title, new.doi);
END;
CREATE TRIGGER IF NOT EXISTS items_ad AFTER DELETE ON items BEGIN
    INSERT INTO items_fts(items_fts, rowid, title, doi) VALUES ('delete', old.rowid, old.title, old.doi);
END;
CREATE TRIGGER IF NOT EXISTS items_au AFTER UPDATE ON items BEGIN
    INSERT INTO items_fts(items_fts, rowid, title, doi) VALUES ('delete', old.rowid, old.title, old.doi);
    INSERT INTO items_fts(rowid, title, doi) VALUES (new.rowid, new.title, new.doi);
END;
"#;

impl LibraryDb {
    /// Open (or create) for writing. Only `scholara-d` uses this.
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
        conn.pragma_update(None, "cache_size", -8000)?;
        conn.pragma_update(None, "mmap_size", 268_435_456)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn,
            node_id: "local".to_owned(),
            hlc_counter: AtomicU64::new(0),
        })
    }

    /// Open read-only for zero-lock reads. Only `scholara-ui` uses this.
    pub fn open_ro(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.pragma_update(None, "cache_size", -8000)?;
        conn.pragma_update(None, "mmap_size", 268_435_456)?;
        conn.pragma_update(None, "query_only", "ON")?;
        Ok(Self {
            conn,
            node_id: "local".to_owned(),
            hlc_counter: AtomicU64::new(0),
        })
    }

    /// Next HLC string: `millis-counter-node`, fixed widths so lexical = causal order.
    fn next_hlc(&self) -> String {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let c = self.hlc_counter.fetch_add(1, Ordering::SeqCst);
        format!("{ms:013}-{c:06}-{}", self.node_id)
    }

    /// Insert or replace an item + creators/tags/collections, appending the
    /// `op_log` row in the same transaction.
    pub fn insert_item(&mut self, item: &Item) -> Result<OpLogEntry, DbError> {
        // HLC + payload first: `tx` mutably borrows `self.conn`, so no `&self`
        // method calls are allowed while it is alive (field reads are fine).
        let hlc = self.next_hlc();
        let op_json = serde_json::to_string(item)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO items (id, item_type, title, date, year, doi, url, deleted, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(id) DO UPDATE SET item_type=excluded.item_type, title=excluded.title,
               date=excluded.date, year=excluded.year, doi=excluded.doi, url=excluded.url,
               deleted=excluded.deleted, updated_at=excluded.updated_at",
            params![
                item.id,
                item.item_type.as_str(),
                item.title,
                item.date,
                item.year,
                item.doi,
                item.url,
                i32::from(item.deleted),
                item.created_at,
                item.updated_at,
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
            params![hlc, self.node_id, item.id, op_json, item.updated_at],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "items".to_owned(),
            entity_id: item.id.clone(),
            op: serde_json::from_str(&op_json)?,
        })
    }

    /// Insert or replace a collection.
    pub fn upsert_collection(&mut self, col: &Collection, now_millis: i64) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO collections (id, name, parent_id, created_at, updated_at) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, parent_id=excluded.parent_id, updated_at=excluded.updated_at",
            params![col.id, col.name, col.parent_id, now_millis, now_millis],
        )?;
        Ok(())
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
        let mut sql = String::from(
            "SELECT i.id, i.item_type, i.title, i.year,
                    COALESCE(GROUP_CONCAT(c.family_name || ', ' || c.given_name, '; '), '') AS creators
             FROM items i
             LEFT JOIN item_creators ic ON ic.item_id = i.id
             LEFT JOIN creators c ON c.id = ic.creator_id
             WHERE (?1 IS NULL OR i.id > ?1)",
        );
        // Positional params: ?1 cursor, ?2..?n filters, last = fetch_n.
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        args.push(Box::new(cursor.map(str::to_owned)));

        if let Some(q) = &filter.query {
            sql.push_str(" AND i.title LIKE '%' || ? || '%' ESCAPE '\\'");
            args.push(Box::new(q.clone()));
        }
        if let Some(col) = &filter.collection_id {
            sql.push_str(" AND EXISTS (SELECT 1 FROM item_collections x WHERE x.item_id = i.id AND x.collection_id = ?)");
            args.push(Box::new(col.clone()));
        }
        if let Some(tag) = &filter.tag {
            sql.push_str(
                " AND EXISTS (SELECT 1 FROM item_tags x WHERE x.item_id = i.id AND x.tag = ?)",
            );
            args.push(Box::new(tag.clone()));
        }
        if let Some(t) = &filter.item_type {
            sql.push_str(" AND i.item_type = ?");
            args.push(Box::new(t.as_str()));
        }
        if !filter.include_deleted {
            sql.push_str(" AND i.deleted = 0");
        }
        sql.push_str(" GROUP BY i.id ORDER BY i.id ASC LIMIT ?");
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
    use std::sync::atomic::AtomicU64;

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
}
