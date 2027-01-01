//! SQLite library database — single-writer (`scholara-d`) + read-only
//! zero-lock reads (`scholara-ui`). Spec 01.
//!
//! Discipline: WAL + 8 MB page cache + mmap, keyset pagination only
//! (never `SELECT *` the `items` table), every mutation appends an HLC
//! `op_log` row in the **same transaction**.

use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use scholara_models::{
    Annotation, Attachment, Collection, CollectionCount, Creator, DuplicateGroup, DuplicateMatch,
    Feed, FullTextHit, Item, ItemFilter, ItemSort, ItemSummary, Note, OpLogEntry, Page,
    SavedSearch, SavedSearchSummary, SearchCondition, SearchField, SearchMatchMode, SearchOperator,
    SidebarCounts, TagCount, TagOutcome, is_blob_hash,
};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};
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
    /// No item row with this id (restore / permanent delete of a ghost).
    #[error("item not found: {0}")]
    ItemNotFound(String),
    /// No tag with this name.
    #[error("tag not found: {0}")]
    TagNotFound(String),
    /// A collection that cannot be stored: blank name, a parent that
    /// does not exist, itself as parent, or a parent cycle.
    #[error("invalid collection: {0}")]
    InvalidCollection(String),
    /// A tag name or colour that cannot be stored.
    #[error("invalid tag: {0}")]
    InvalidTag(String),
    /// The item exists but is not in the trash, so it cannot be restored
    /// or permanently deleted — permanent delete is trash-only, so a live
    /// paper can never be purged by mistake.
    #[error("item is not in the trash: {0}")]
    ItemNotTrashed(String),
    /// Vector search unavailable (sqlite-vec extension failed to register).
    /// Callers should fall back to FTS-only ranking.
    #[error("vector search unavailable")]
    VecUnavailable,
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
/// One chunk row ready to store: `(idx, text, bbox_json, page, embedding)`.
/// `(retracted, note, checked_at)` for one paper.
pub type RetractionState = (bool, Option<String>, Option<i64>);

pub type ChunkRow = (i64, String, String, Option<i32>, Option<[i8; 384]>);

pub struct LibraryDb {
    conn: Connection,
    node_id: String,
    hlc: Mutex<HlcState>,
    /// True when the `chunks_vec` table is usable (sqlite-vec registered).
    vec_enabled: bool,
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
    container_title TEXT,
    volume TEXT,
    issue TEXT,
    pages TEXT,
    publisher TEXT,
    isbn TEXT,
    issn TEXT,
    edition TEXT,
    arxiv_id TEXT,
    pmid TEXT,
    abstract_text TEXT,
    deleted INTEGER NOT NULL DEFAULT 0,
    is_favorite INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS tags (
    name TEXT PRIMARY KEY,
    color TEXT,
    hlc TEXT NOT NULL DEFAULT ''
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
    filename TEXT NOT NULL,
    hlc TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_items_updated ON items(updated_at);
CREATE INDEX IF NOT EXISTS idx_items_type ON items(item_type);
CREATE INDEX IF NOT EXISTS idx_items_title ON items(title COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_item_tags_tag ON item_tags(tag);
CREATE INDEX IF NOT EXISTS idx_item_collections_cid ON item_collections(collection_id);
CREATE INDEX IF NOT EXISTS idx_oplog_entity ON op_log(entity, entity_id);
CREATE INDEX IF NOT EXISTS idx_oplog_ts ON op_log(ts);
CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(title, doi, content='items', content_rowid='rowid', tokenize='porter');
-- The FTS index holds LIVE items only. Every transition maintains it:
-- insert (live), hard delete (was live), ordinary update (live -> live),
-- trash (live -> deleted: drop the entry), restore (deleted -> live:
-- re-add it). The guards matter: an FTS5 external-content 'delete' for a
-- rowid that is not in the index corrupts it, so each trigger fires only
-- when the entry's presence is known. DROP + CREATE (not IF NOT EXISTS)
-- so existing databases pick up trigger fixes on open.
DROP TRIGGER IF EXISTS items_ai;
CREATE TRIGGER items_ai AFTER INSERT ON items WHEN new.deleted = 0 BEGIN
    INSERT INTO items_fts(rowid, title, doi) VALUES (new.rowid, new.title, new.doi);
END;
DROP TRIGGER IF EXISTS items_ad;
CREATE TRIGGER items_ad AFTER DELETE ON items WHEN old.deleted = 0 BEGIN
    INSERT INTO items_fts(items_fts, rowid, title, doi) VALUES ('delete', old.rowid, old.title, old.doi);
END;
DROP TRIGGER IF EXISTS items_au;
CREATE TRIGGER items_au AFTER UPDATE ON items WHEN old.deleted = 0 AND new.deleted = 0 BEGIN
    INSERT INTO items_fts(items_fts, rowid, title, doi) VALUES ('delete', old.rowid, old.title, old.doi);
    INSERT INTO items_fts(rowid, title, doi) VALUES (new.rowid, new.title, new.doi);
END;
DROP TRIGGER IF EXISTS items_au_trash;
CREATE TRIGGER items_au_trash AFTER UPDATE ON items WHEN old.deleted = 0 AND new.deleted = 1 BEGIN
    INSERT INTO items_fts(items_fts, rowid, title, doi) VALUES ('delete', old.rowid, old.title, old.doi);
END;
DROP TRIGGER IF EXISTS items_au_restore;
CREATE TRIGGER items_au_restore AFTER UPDATE ON items WHEN old.deleted = 1 AND new.deleted = 0 BEGIN
    INSERT INTO items_fts(rowid, title, doi) VALUES (new.rowid, new.title, new.doi);
END;
CREATE TABLE IF NOT EXISTS chunks (
    chunk_id INTEGER PRIMARY KEY,
    item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    idx INTEGER NOT NULL,
    text TEXT NOT NULL,
    bbox TEXT NOT NULL DEFAULT '[]',
    page INTEGER,
    attachment_id TEXT
);
CREATE INDEX IF NOT EXISTS idx_chunks_item ON chunks(item_id, idx);
CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(text, content='chunks', content_rowid='rowid', tokenize='porter');
CREATE TRIGGER IF NOT EXISTS chunks_ai AFTER INSERT ON chunks BEGIN
    INSERT INTO chunks_fts(rowid, text) VALUES (new.rowid, new.text);
END;
CREATE TRIGGER IF NOT EXISTS chunks_ad AFTER DELETE ON chunks BEGIN
    INSERT INTO chunks_fts(chunks_fts, rowid, text) VALUES ('delete', old.rowid, old.text);
END;
CREATE TRIGGER IF NOT EXISTS chunks_au AFTER UPDATE ON chunks BEGIN
    INSERT INTO chunks_fts(chunks_fts, rowid, text) VALUES ('delete', old.rowid, old.text);
    INSERT INTO chunks_fts(rowid, text) VALUES (new.rowid, new.text);
END;
CREATE TABLE IF NOT EXISTS notes (
    id TEXT PRIMARY KEY,
    item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    body TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    hlc TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_notes_item ON notes(item_id);
CREATE TABLE IF NOT EXISTS annotations (
    id TEXT PRIMARY KEY,
    item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    chunk_id INTEGER REFERENCES chunks(chunk_id) ON DELETE SET NULL,
    page INTEGER,
    bbox TEXT NOT NULL DEFAULT '[]',
    text TEXT NOT NULL DEFAULT '',
    note TEXT NOT NULL DEFAULT '',
    color TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    hlc TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS saved_searches (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    definition TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    hlc TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS feeds (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    url TEXT NOT NULL UNIQUE,
    collection_id TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_refreshed_at INTEGER,
    last_error TEXT
);
CREATE TABLE IF NOT EXISTS feed_entries (
    feed_id TEXT NOT NULL,
    entry_key TEXT NOT NULL,
    item_id TEXT,
    seen_at INTEGER NOT NULL,
    PRIMARY KEY (feed_id, entry_key)
);
CREATE TABLE IF NOT EXISTS item_relations (
    item_a TEXT NOT NULL,
    item_b TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    hlc TEXT NOT NULL DEFAULT '',
    deleted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (item_a, item_b),
    CHECK (item_a < item_b)
);
CREATE INDEX IF NOT EXISTS idx_annotations_item ON annotations(item_id);
CREATE INDEX IF NOT EXISTS idx_annotations_chunk ON annotations(chunk_id);
"#;

static VEC_INIT: Once = Once::new();

/// Register the statically-linked `sqlite-vec` extension on this process's
/// bundled SQLite (idempotent). MUST run before `Connection::open`:
/// `sqlite3_auto_extension` only fires for connections opened afterwards.
fn register_vec_extension() {
    VEC_INIT.call_once(|| unsafe {
        let entry: *const () = sqlite_vec::sqlite3_vec_init as *const ();
        let entry_fn: Option<
            unsafe extern "C" fn(
                *mut rusqlite::ffi::sqlite3,
                // c_char, not i8: C char is unsigned on ARM (aarch64 /
                // Android) and signed on x86_64, and the bindgen-generated
                // sqlite3_auto_extension signature follows the target.
                *mut *mut std::os::raw::c_char,
                *const rusqlite::ffi::sqlite3_api_routines,
            ) -> i32,
        > = std::mem::transmute(entry);
        rusqlite::ffi::sqlite3_auto_extension(entry_fn);
    });
}

/// True when `vec_version()` answers on this connection.
fn vec_available(conn: &Connection) -> bool {
    conn.query_row("SELECT vec_version()", [], |r| r.get::<_, String>(0))
        .is_ok()
}

/// Create (or migrate) the `chunks_vec` virtual table and report whether
/// vector search is usable.
///
/// The distance metric is pinned to `cosine`. sqlite-vec's default metric
/// for int8 columns is L2, which ranks by vector MAGNITUDE rather than
/// direction — every embedding here is scaled to a fixed ±127 range, so L2
/// and cosine disagree about which chunks are actually similar.
///
/// A pre-existing table created without the metric is dropped and recreated:
/// `chunks_vec` is a DERIVED index (embeddings are recomputed from
/// `chunks`), so rebuilding it costs CPU, never data.
fn ensure_vec_table(conn: &Connection) -> Result<bool, DbError> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'chunks_vec'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(sql) = existing
        && !sql.contains("distance_metric=cosine")
    {
        conn.execute_batch("DROP TABLE IF EXISTS chunks_vec")?;
    }
    conn.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS chunks_vec USING vec0(chunk_id INTEGER PRIMARY KEY, embedding int8[384] distance_metric=cosine)",
    )?;
    Ok(vec_available(conn))
}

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
    ///
    /// Corrupt entries are ignored rather than trusted. `MAX(hlc)` is a
    /// lexicographic MAX over TEXT, so a garbage row ("zzz") or a row with an
    /// absurd timestamp ("9999999999999-000000-x") can win the comparison
    /// and poison the clock — the latter would push every future HLC into
    /// the far future and permanently break LWW ordering. Only entries that
    /// parse AND sit close to wall-clock time are accepted; otherwise the
    /// clock restarts from now.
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
        let ms = parts.next().and_then(|s| s.parse::<i64>().ok());
        let counter = parts.next().and_then(|s| s.parse::<u64>().ok());
        let now = now_ms();
        match (ms, counter) {
            (Some(ms), Some(counter))
                if ms <= now + MAX_CLOCK_SKEW_MS && ms >= now - MAX_CLOCK_SKEW_MS =>
            {
                Ok(Self {
                    last_ms: ms,
                    counter,
                })
            }
            _ => Ok(Self {
                last_ms: now,
                counter: 0,
            }),
        }
    }
}

/// How far the stored HLC may deviate from wall-clock time before it is
/// treated as corrupt. One hour covers real clock skew between peers.
const MAX_CLOCK_SKEW_MS: i64 = 3_600_000;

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

/// SQL for a saved search's conditions, parameters numbered from `?1`.
fn saved_search_sql(search: &SavedSearch) -> (String, Vec<Box<dyn rusqlite::ToSql>>) {
    saved_search_sql_from(search, 1)
}

/// SQL for a saved search's conditions, parameters numbered from
/// `?start` so it can ride inside a larger query (keyset cursor first).
/// Every value is a bound parameter — condition text never reaches the
/// SQL string, so a saved search cannot inject SQL.
fn saved_search_sql_from(
    search: &SavedSearch,
    start: usize,
) -> (String, Vec<Box<dyn rusqlite::ToSql>>) {
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    for cond in &search.conditions {
        parts.push(condition_sql(cond, start + args.len(), &mut args));
    }
    let joiner = match search.match_mode {
        SearchMatchMode::All => " AND ",
        SearchMatchMode::Any => " OR ",
    };
    let joined = if parts.is_empty() {
        "1 = 0".to_owned()
    } else {
        parts
            .iter()
            .map(|p| format!("({p})"))
            .collect::<Vec<_>>()
            .join(joiner)
    };
    (joined, args)
}

/// One condition as SQL over `items i`, pushing its bound values.
fn condition_sql(
    cond: &SearchCondition,
    start: usize,
    args: &mut Vec<Box<dyn rusqlite::ToSql>>,
) -> String {
    let value = cond.value.trim();
    // Boolean fields: favorite / unfiled / has-pdf / retracted.
    let bool_expr: Option<String> = match cond.field {
        SearchField::Favorite => Some("i.is_favorite".to_owned()),
        SearchField::Retracted => Some("i.retracted".to_owned()),
        SearchField::Unfiled => Some(
            "(NOT EXISTS (SELECT 1 FROM item_collections x WHERE x.item_id = i.id))".to_owned(),
        ),
        SearchField::HasPdf => {
            Some("(EXISTS (SELECT 1 FROM attachments a WHERE a.item_id = i.id))".to_owned())
        }
        _ => None,
    };
    if let Some(expr) = bool_expr {
        let want = matches!(value.to_ascii_lowercase().as_str(), "true" | "yes" | "1");
        let want = if cond.operator == SearchOperator::IsNot {
            !want
        } else {
            want
        };
        return format!("{expr} = {}", i64::from(want));
    }
    // Numeric fields.
    if matches!(cond.field, SearchField::Year | SearchField::Priority) {
        let col = match cond.field {
            SearchField::Year => "i.year",
            _ => "i.priority",
        };
        return match cond.operator {
            SearchOperator::IsEmpty => format!("{col} IS NULL"),
            SearchOperator::IsNotEmpty => format!("{col} IS NOT NULL"),
            op => {
                let n: i64 = value.parse().unwrap_or(0);
                let cmp = match op {
                    SearchOperator::GreaterThan => ">",
                    SearchOperator::LessThan => "<",
                    SearchOperator::IsNot => "!=",
                    _ => "=",
                };
                args.push(Box::new(n));
                format!("COALESCE({col}, 0) {cmp} ?{}", start)
            }
        };
    }
    // Collection conditions are recursive: naming a parent collection
    // matches papers filed in it or in any subcollection, the same view
    // selecting it in the sidebar gives. `IsEmpty`/`IsNotEmpty` stay
    // about membership at all.
    if cond.field == SearchField::Collection {
        let member = "EXISTS (SELECT 1 FROM item_collections x WHERE x.item_id = i.id)";
        return match cond.operator {
            SearchOperator::IsEmpty => format!("NOT {member}"),
            SearchOperator::IsNotEmpty => member.to_owned(),
            op => {
                // `is_not` compares exactly, like the generic relation
                // path; only contains/starts-with use a LIKE pattern.
                let (pattern, exact) = if op == SearchOperator::IsNot {
                    (value.to_owned(), true)
                } else {
                    text_pattern(op, value)
                };
                args.push(Box::new(pattern));
                let n = start;
                let root_match = if exact {
                    format!("col.name = ?{n} COLLATE NOCASE OR col.id = ?{n}")
                } else {
                    format!("col.name LIKE ?{n} ESCAPE '\\' COLLATE NOCASE")
                };
                let exists = format!(
                    "EXISTS (WITH RECURSIVE roots(id) AS \
                        (SELECT col.id FROM collections col WHERE {root_match}), \
                     subtree(id) AS (SELECT id FROM roots \
                        UNION SELECT c.id FROM collections c \
                        JOIN subtree s ON c.parent_id = s.id) \
                     SELECT 1 FROM item_collections x WHERE x.item_id = i.id \
                       AND x.collection_id IN (SELECT id FROM subtree))"
                );
                if op == SearchOperator::IsNot {
                    format!("NOT {exists}")
                } else {
                    exists
                }
            }
        };
    }
    // Relation fields: a condition matches when ANY related row matches
    // (for IsNot: when NO related row equals the value).
    let relation: Option<(&str, &str)> = match cond.field {
        SearchField::Tag => Some((
            "SELECT 1 FROM item_tags x WHERE x.item_id = i.id AND ",
            "x.tag",
        )),
        SearchField::Creator => Some((
            "SELECT 1 FROM item_creators ic2 JOIN creators c2 ON c2.id = ic2.creator_id \
             WHERE ic2.item_id = i.id AND ",
            "(c2.family_name || ', ' || c2.given_name)",
        )),
        SearchField::Collection => Some((
            "SELECT 1 FROM item_collections x JOIN collections col ON col.id = x.collection_id \
             WHERE x.item_id = i.id AND ",
            "col.name",
        )),
        _ => None,
    };
    if let Some((prefix, col)) = relation {
        return match cond.operator {
            SearchOperator::IsEmpty => format!("NOT EXISTS ({prefix}1 = 1)"),
            SearchOperator::IsNotEmpty => format!("EXISTS ({prefix}1 = 1)"),
            SearchOperator::IsNot => {
                args.push(Box::new(value.to_owned()));
                let n = start;
                if cond.field == SearchField::Collection {
                    format!("NOT EXISTS ({prefix}({col} = ?{n} COLLATE NOCASE OR col.id = ?{n}))")
                } else {
                    format!("NOT EXISTS ({prefix}{col} = ?{n} COLLATE NOCASE)")
                }
            }
            op => {
                let (pattern, exact) = text_pattern(op, value);
                args.push(Box::new(pattern));
                let n = start;
                if exact {
                    if cond.field == SearchField::Collection {
                        format!("EXISTS ({prefix}({col} = ?{n} COLLATE NOCASE OR col.id = ?{n}))")
                    } else {
                        format!("EXISTS ({prefix}{col} = ?{n} COLLATE NOCASE)")
                    }
                } else {
                    format!("EXISTS ({prefix}{col} LIKE ?{n} ESCAPE '\\' COLLATE NOCASE)")
                }
            }
        };
    }
    // Plain text columns.
    let col = match cond.field {
        SearchField::Title => "i.title",
        SearchField::ItemType => "i.item_type",
        SearchField::Doi => "i.doi",
        SearchField::Container => "i.container_title",
        SearchField::Publisher => "i.publisher",
        SearchField::Abstract => "i.abstract_text",
        SearchField::ReadingStatus => "i.reading_status",
        _ => "i.title",
    };
    match cond.operator {
        SearchOperator::IsEmpty => format!("({col} IS NULL OR {col} = '')"),
        SearchOperator::IsNotEmpty => format!("({col} IS NOT NULL AND {col} != '')"),
        SearchOperator::IsNot => {
            args.push(Box::new(value.to_owned()));
            format!("COALESCE({col}, '') != ?{} COLLATE NOCASE", start)
        }
        SearchOperator::GreaterThan | SearchOperator::LessThan => {
            args.push(Box::new(value.to_owned()));
            let cmp = if cond.operator == SearchOperator::GreaterThan {
                ">"
            } else {
                "<"
            };
            format!("COALESCE({col}, '') {cmp} ?{} COLLATE NOCASE", start)
        }
        op => {
            let (pattern, exact) = text_pattern(op, value);
            args.push(Box::new(pattern));
            let n = start;
            if exact {
                format!("COALESCE({col}, '') = ?{n} COLLATE NOCASE")
            } else {
                format!("COALESCE({col}, '') LIKE ?{n} ESCAPE '\\' COLLATE NOCASE")
            }
        }
    }
}

/// LIKE pattern (or exact value) for a text operator.
fn text_pattern(op: SearchOperator, value: &str) -> (String, bool) {
    match op {
        SearchOperator::Is => (value.to_owned(), true),
        SearchOperator::StartsWith => (format!("{}%", escape_like(value)), false),
        _ => (format!("%{}%", escape_like(value)), false),
    }
}

/// A readable window of `text` around the first query term that occurs
/// in it (case-insensitive), or the head of the text when none does
/// (a vector-only hit). Whitespace is collapsed for display.
fn snippet_around(text: &str, query: &str) -> String {
    let lower = text.to_lowercase();
    let mut at: Option<usize> = None;
    for term in query.split_whitespace() {
        let term = term
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if term.len() < 2 {
            continue;
        }
        if let Some(pos) = lower.find(&term) {
            at = Some(pos);
            break;
        }
    }
    let center = at.unwrap_or(0);
    let mut start = center.saturating_sub(90).min(text.len());
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut snippet: String = text[start..].chars().take(280).collect();
    if start > 0 {
        snippet = format!("…{snippet}");
    }
    if start + snippet.len() < text.len() {
        snippet.push('…');
    }
    snippet.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Normalise a tag name: trim, collapse whitespace, bound the length.
fn validate_tag_name(name: &str) -> Result<String, DbError> {
    let clean = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() || clean.chars().count() > 64 || clean.chars().any(char::is_control) {
        return Err(DbError::InvalidTag(format!("bad tag name {name:?}")));
    }
    Ok(clean)
}

/// Normalise a tag colour to lowercase `#rrggbb`.
fn validate_tag_color(hex: &str) -> Result<String, DbError> {
    let raw = hex.trim().trim_start_matches('#');
    if raw.len() == 6 && raw.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(format!("#{}", raw.to_lowercase()))
    } else {
        Err(DbError::InvalidTag(format!(
            "colour must be #rrggbb, got {hex:?}"
        )))
    }
}

/// Point saved-search tag conditions at a renamed tag, emitting an
/// upsert op per changed search so peers converge.
fn rewrite_saved_search_tag(
    tx: &Transaction<'_>,
    old: &str,
    new: &str,
    now_millis: i64,
    hlc_state: &Mutex<HlcState>,
    node_id: &str,
) -> Result<(), DbError> {
    let mut stmt = tx.prepare("SELECT id, definition FROM saved_searches")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for (id, definition) in rows {
        let Ok(mut search) = serde_json::from_str::<SavedSearch>(&definition) else {
            continue;
        };
        let mut changed = false;
        for cond in &mut search.conditions {
            if cond.field == SearchField::Tag && cond.value == old {
                cond.value = new.to_owned();
                changed = true;
            }
        }
        if !changed {
            continue;
        }
        search.updated_at = now_millis;
        let definition = serde_json::to_string(&search)?;
        let (hlc, ms) = LibraryDb::next_hlc(hlc_state, node_id);
        tx.execute(
            "UPDATE saved_searches SET definition = ?2, updated_at = ?3, hlc = ?4 WHERE id = ?1",
            params![id, definition, now_millis, hlc],
        )?;
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'saved_searches',?3,?4,?5)",
            params![hlc, node_id, id, definition, ms],
        )?;
    }
    Ok(())
}

/// Normalise a DOI so the same paper always produces the same key.
///
/// `10.1000/xyz`, `https://doi.org/10.1000/xyz` and `DOI: 10.1000/XYZ` are
/// one paper, so the prefix, the label and the case are all dropped.
fn normalise_doi(doi: &str) -> String {
    let mut out = doi.trim().to_ascii_lowercase();
    for prefix in ["https://doi.org/", "http://doi.org/", "https://dx.doi.org/"] {
        if let Some(rest) = out.strip_prefix(prefix) {
            out = rest.to_string();
            break;
        }
    }
    if let Some(rest) = out.strip_prefix("doi:") {
        out = rest.to_string();
    }
    out.trim().to_string()
}

/// Normalise an ISBN for comparison: hyphens/spaces dropped, upper-case
/// (the ISBN-10 check digit may be `X`).
fn normalise_isbn(isbn: &str) -> String {
    isbn.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Normalise a title so two records of the same paper produce the same key.
///
/// Case, punctuation and spacing are all noise here: "Attention Is All You
/// Need", "attention is all you need." and "Attention  is  all you need"
/// are one paper.
fn normalise_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut pending_space = false;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
        } else {
            pending_space = true;
        }
    }
    out
}

/// Build a safe FTS5 query: every whitespace token double-quoted, AND-joined.
///
/// Tokens with no alphanumeric character are DROPPED. The unicode61
/// tokenizer produces no tokens for them (a lone quote, a lone `*`, a lone
/// `-`), and an FTS5 phrase containing no tokens is a syntax ERROR at query
/// time — a search for `"` would otherwise fail the whole query. When
/// nothing searchable remains the answer is `None` and the caller falls
/// back to a LIKE scan.
fn fts_query(q: &str) -> Option<String> {
    let toks: Vec<String> = q
        .split_whitespace()
        .filter(|t| t.chars().any(|c| c.is_alphanumeric()))
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect();
    if toks.is_empty() {
        None
    } else {
        Some(toks.join(" AND "))
    }
}

/// Render an int8 embedding as the integer array literal vec0 expects
/// for int8 columns (`[127,0,...]` — floats are rejected).
fn int8_to_match(embedding: &[i8; 384]) -> String {
    let mut s = String::with_capacity(384 * 6);
    s.push('[');
    for (i, v) in embedding.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&v.to_string());
    }
    s.push(']');
    s
}

/// A decoded keyset cursor for the active sort.
enum KeyCursor {
    /// No cursor — the first page.
    None,
    /// A bare ULID (the two `Added*` orders).
    Id(String),
    /// A `(year, ulid)` pair (`YearNewest`).
    Year(i32, String),
    /// A `(title, ulid)` pair (`TitleAz`).
    Title(String, String),
}

/// Split a composite cursor `"<key>|<ulid>"` into its two parts.
///
/// The ULID is the trailing field: a title may itself contain `|`, so the
/// split happens at the LAST separator — for a key without a `|` (a year, a
/// plain title) that is the same as splitting at the first one.
fn split_cursor(cursor: &str) -> Option<(&str, &str)> {
    cursor.rsplit_once('|')
}

/// Decode a keyset cursor for the active sort.
///
/// The two `Added*` orders use a bare ULID, `YearNewest` a `"<year>|<ulid>"`
/// pair and `TitleAz` a `"<title>|<ulid>"` pair. A malformed cursor is
/// rejected with [`DbError::InvalidCursor`].
fn decode_cursor(cursor: Option<&str>, sort: ItemSort) -> Result<KeyCursor, DbError> {
    let Some(c) = cursor else {
        return Ok(KeyCursor::None);
    };
    match sort {
        ItemSort::AddedOldest | ItemSort::AddedNewest => {
            if c.parse::<ulid::Ulid>().is_err() {
                return Err(DbError::InvalidCursor(c.to_owned()));
            }
            Ok(KeyCursor::Id(c.to_owned()))
        }
        ItemSort::YearNewest | ItemSort::PriorityQueue => {
            let Some((year, id)) = split_cursor(c) else {
                return Err(DbError::InvalidCursor(c.to_owned()));
            };
            let (Ok(year), Ok(_)) = (year.parse::<i32>(), id.parse::<ulid::Ulid>()) else {
                return Err(DbError::InvalidCursor(c.to_owned()));
            };
            Ok(KeyCursor::Year(year, id.to_owned()))
        }
        ItemSort::TitleAz => {
            let Some((title, id)) = split_cursor(c) else {
                return Err(DbError::InvalidCursor(c.to_owned()));
            };
            if id.parse::<ulid::Ulid>().is_err() {
                return Err(DbError::InvalidCursor(c.to_owned()));
            }
            Ok(KeyCursor::Title(title.to_owned(), id.to_owned()))
        }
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
        register_vec_extension();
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
        // v1 migration: favourite flag (the schema above already declares it
        // for fresh databases; `add_column` is a no-op there).
        add_column(
            &conn,
            "ALTER TABLE items ADD COLUMN is_favorite INTEGER NOT NULL DEFAULT 0",
        )?;
        // v2 migration: item abstract (same pattern as above).
        add_column(&conn, "ALTER TABLE items ADD COLUMN abstract_text TEXT")?;
        // v4 migration: rich bibliographic fields (journal/container,
        // volume/issue/pages, publisher, ISBN/ISSN/edition, arXiv/PMID).
        // Nullable TEXT columns: existing alpha.3 libraries upgrade in
        // place, old rows read back with `None` for every new field.
        for ddl in [
            "ALTER TABLE items ADD COLUMN container_title TEXT",
            "ALTER TABLE items ADD COLUMN volume TEXT",
            "ALTER TABLE items ADD COLUMN issue TEXT",
            "ALTER TABLE items ADD COLUMN pages TEXT",
            "ALTER TABLE items ADD COLUMN publisher TEXT",
            "ALTER TABLE items ADD COLUMN isbn TEXT",
            "ALTER TABLE items ADD COLUMN issn TEXT",
            "ALTER TABLE items ADD COLUMN edition TEXT",
            "ALTER TABLE items ADD COLUMN arxiv_id TEXT",
            "ALTER TABLE items ADD COLUMN pmid TEXT",
        ] {
            add_column(&conn, ddl)?;
        }
        // v5 migration: reading workflow + retraction flag. Nullable /
        // defaulted, so alpha.4 libraries upgrade in place.
        for ddl in [
            "ALTER TABLE items ADD COLUMN reading_status TEXT NOT NULL DEFAULT 'unread'",
            "ALTER TABLE items ADD COLUMN priority INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE items ADD COLUMN last_read_page INTEGER",
            "ALTER TABLE items ADD COLUMN retracted INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE items ADD COLUMN retraction_note TEXT",
            "ALTER TABLE items ADD COLUMN retraction_checked_at INTEGER",
        ] {
            add_column(&conn, ddl)?;
        }
        // Subcollections: `parent_id` has been in the fresh schema since
        // the first alpha, but a library created before it (or by a tool
        // that only wrote id/name/timestamps) upgrades in place here.
        // Existing rows read back as top-level (NULL parent).
        add_column(
            &conn,
            "ALTER TABLE collections ADD COLUMN parent_id TEXT REFERENCES collections(id) ON DELETE SET NULL",
        )?;
        // v7 migration: tags carry an HLC for synced rename/merge/delete.
        add_column(
            &conn,
            "ALTER TABLE tags ADD COLUMN hlc TEXT NOT NULL DEFAULT ''",
        )?;
        // v8 migration: favourites, reading status/priority and notes
        // sync through the op log (issue #33). Each carries its OWN
        // last-writer HLC, separate from `items.hlc`, so a star toggle
        // never blocks a concurrent metadata edit (or vice versa) under
        // LWW replay. Existing rows read back with '' and are backfilled
        // into the op log below, once.
        for ddl in [
            "ALTER TABLE items ADD COLUMN favorite_hlc TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE items ADD COLUMN reading_hlc TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE notes ADD COLUMN hlc TEXT NOT NULL DEFAULT ''",
        ] {
            add_column(&conn, ddl)?;
        }
        // v9 migration: annotations and attachments sync through the
        // op log (issue #33 remainder). Each row carries its OWN
        // last-writer HLC, like notes; existing rows read back with
        // '' and are backfilled into the op log below, once. The
        // blob BYTES travel beside the op log (transport `blobs/`),
        // never inside an op.
        for ddl in [
            "ALTER TABLE annotations ADD COLUMN hlc TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE attachments ADD COLUMN hlc TEXT NOT NULL DEFAULT ''",
        ] {
            add_column(&conn, ddl)?;
        }
        // v6 migration: chunks know their PDF page + attachment, so a
        // full-text hit can point at the exact passage.
        for ddl in [
            "ALTER TABLE chunks ADD COLUMN page INTEGER",
            "ALTER TABLE chunks ADD COLUMN attachment_id TEXT",
        ] {
            add_column(&conn, ddl)?;
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_chunks_attachment ON chunks(attachment_id);
             CREATE INDEX IF NOT EXISTS idx_items_doi ON items(doi);
             CREATE INDEX IF NOT EXISTS idx_items_isbn ON items(isbn);
             CREATE INDEX IF NOT EXISTS idx_items_arxiv ON items(arxiv_id);
             CREATE INDEX IF NOT EXISTS idx_items_pmid ON items(pmid);
             CREATE INDEX IF NOT EXISTS idx_collections_parent ON collections(parent_id);",
        )?;
        // v3 migration: the trash. Before it, soft-delete removed the FTS
        // entry with a value-less 'delete' command, which FTS5 ignores —
        // trashed papers kept stale index entries. Rebuild the index from
        // live rows only, once, so restore/permanent-delete start from a
        // known state (a 'delete' for an absent rowid corrupts FTS5).
        let fts_rebuilt: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'fts_live_only_v1'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if fts_rebuilt.is_none() {
            conn.execute_batch(
                "INSERT INTO items_fts(items_fts) VALUES ('delete-all');
                 INSERT INTO items_fts(rowid, title, doi)
                     SELECT rowid, title, doi FROM items WHERE deleted = 0;
                 INSERT INTO meta (key, value) VALUES ('fts_live_only_v1', '1');",
            )?;
        }
        let node_id = meta_get_or_init(&conn)?;
        let hlc = HlcState::from_max_hlc(&conn)?;
        // Vector table needs the extension registered above; degrade
        // gracefully (FTS-only ranking) if it ever fails.
        let vec_enabled = ensure_vec_table(&conn)?;
        let mut db = Self {
            conn,
            node_id,
            hlc: Mutex::new(hlc),
            vec_enabled,
        };
        db.backfill_sync_state()?;
        db.backfill_annotations_attachments()?;
        Ok(db)
    }

    /// One-time backfill (issue #33): libraries written before
    /// favourites/reading/notes synced hold that state only in rows,
    /// with no op-log entries, so it would never reach a peer. On the
    /// first upgraded open, emit one op per piece of NON-DEFAULT state
    /// (starred items, non-`unread`/non-zero-priority reading state,
    /// every note) and stamp its last-writer HLC, so the next sync
    /// propagates it. Default state emits nothing on purpose: if both
    /// peers backfilled defaults, whichever upgraded last would win
    /// LWW and erase the other side's real star. The trade-off is
    /// that a pre-upgrade explicit un-star/reset cannot beat a peer's
    /// pre-upgrade star/status — there is no timestamp to order them
    /// by, so non-default wins. Guarded by a `meta` flag; a fresh
    /// library just sets the flag. Returns ops emitted.
    fn backfill_sync_state(&mut self) -> Result<usize, DbError> {
        let done: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'sync_state_backfill_v1'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if done.is_some() {
            return Ok(0);
        }
        let favorites: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM items WHERE is_favorite = 1 ORDER BY id")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let reading: Vec<(String, String, i64)> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, reading_status, priority FROM items
                 WHERE reading_status <> 'unread' OR priority <> 0 ORDER BY id",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let notes: Vec<Note> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, item_id, body, created_at, updated_at FROM notes ORDER BY id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(Note {
                    id: r.get(0)?,
                    item_id: r.get(1)?,
                    body: r.get(2)?,
                    created_at: r.get(3)?,
                    updated_at: r.get(4)?,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut emitted = 0usize;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for id in &favorites {
            let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
            let op = serde_json::json!({"op": "set", "favorite": true});
            tx.execute(
                "UPDATE items SET favorite_hlc = ?2 WHERE id = ?1",
                params![id, hlc],
            )?;
            tx.execute(
                "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                 VALUES (?1,?2,'item_favorites',?3,?4,?5)",
                params![hlc, self.node_id, id, op.to_string(), ms],
            )?;
            emitted += 1;
        }
        for (id, status, priority) in &reading {
            let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
            let op = serde_json::json!({"op": "set", "status": status, "priority": priority});
            tx.execute(
                "UPDATE items SET reading_hlc = ?2 WHERE id = ?1",
                params![id, hlc],
            )?;
            tx.execute(
                "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                 VALUES (?1,?2,'item_reading',?3,?4,?5)",
                params![hlc, self.node_id, id, op.to_string(), ms],
            )?;
            emitted += 1;
        }
        for note in &notes {
            let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
            tx.execute(
                "UPDATE notes SET hlc = ?2 WHERE id = ?1",
                params![note.id, hlc],
            )?;
            tx.execute(
                "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                 VALUES (?1,?2,'notes',?3,?4,?5)",
                params![hlc, self.node_id, note.id, serde_json::to_string(note)?, ms],
            )?;
            emitted += 1;
        }
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('sync_state_backfill_v1', '1')",
            [],
        )?;
        tx.commit()?;
        Ok(emitted)
    }

    /// One-time backfill (issue #33 remainder): libraries written
    /// before annotations/attachments synced hold them only in rows.
    /// On the first upgraded open, emit one upsert op per annotation
    /// and per attachment (with blob size/mime, so peers can show the
    /// file before its bytes arrive) and stamp each row's HLC. A
    /// separate flag from `sync_state_backfill_v1`: libraries that
    /// already took the favourites/notes backfill still need this
    /// one. Unlike favourites there is no "default" annotation or
    /// attachment, so every row emits — if both peers backfill the
    /// same row, LWW picks one identical snapshot. Guarded by a
    /// `meta` flag; a fresh library just sets it.
    fn backfill_annotations_attachments(&mut self) -> Result<usize, DbError> {
        let done: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'sync_annotations_attachments_backfill_v1'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if done.is_some() {
            return Ok(0);
        }
        let annotations: Vec<Annotation> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, item_id, page, bbox, text, note, color, created_at, updated_at
                 FROM annotations ORDER BY id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(Annotation {
                    id: r.get(0)?,
                    item_id: r.get(1)?,
                    // Local rowid: never in an op snapshot.
                    chunk_id: None,
                    page: r.get(2)?,
                    bbox: r.get(3)?,
                    text: r.get(4)?,
                    note: r.get(5)?,
                    color: r.get(6)?,
                    created_at: r.get(7)?,
                    updated_at: r.get(8)?,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let attachments: Vec<Attachment> = {
            let mut stmt = self.conn.prepare(
                "SELECT a.id, a.item_id, a.blob_hash, a.filename, b.size, b.mime
                 FROM attachments a LEFT JOIN blobs b ON b.hash = a.blob_hash
                 ORDER BY a.id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(Attachment {
                    id: r.get(0)?,
                    item_id: r.get(1)?,
                    blob_hash: r.get(2)?,
                    filename: r.get(3)?,
                    blob_size: r.get(4)?,
                    mime: r.get(5)?,
                    downloaded: false,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut emitted = 0usize;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for ann in &annotations {
            let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
            tx.execute(
                "UPDATE annotations SET hlc = ?2 WHERE id = ?1",
                params![ann.id, hlc],
            )?;
            tx.execute(
                "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                 VALUES (?1,?2,'annotations',?3,?4,?5)",
                params![hlc, self.node_id, ann.id, serde_json::to_string(ann)?, ms],
            )?;
            emitted += 1;
        }
        for att in &attachments {
            let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
            tx.execute(
                "UPDATE attachments SET hlc = ?2 WHERE id = ?1",
                params![att.id, hlc],
            )?;
            tx.execute(
                "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                 VALUES (?1,?2,'attachments',?3,?4,?5)",
                params![hlc, self.node_id, att.id, serde_json::to_string(att)?, ms],
            )?;
            emitted += 1;
        }
        tx.execute(
            "INSERT INTO meta (key, value)
             VALUES ('sync_annotations_attachments_backfill_v1', '1')",
            [],
        )?;
        tx.commit()?;
        Ok(emitted)
    }

    /// Open read-only for zero-lock reads. Only `scholara-ui` uses this.
    /// The file MUST already exist (created by `open_rw`, which enables WAL);
    /// a read-only open cannot run recovery or create the schema.
    pub fn open_ro(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let path = path.as_ref();
        register_vec_extension();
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
        let vec_enabled = vec_available(&conn);
        Ok(Self {
            conn,
            node_id: "local".to_owned(),
            hlc: Mutex::new(HlcState::default()),
            vec_enabled,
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

    /// Soft-delete: move an item to the trash. Tombstone row + `op_log`
    /// delete op in one txn.
    ///
    /// NOTHING else is removed: creators, tags, collections, notes,
    /// attachments, chunks (with their embeddings) and annotations all
    /// stay, so [`Self::restore_item`] brings the paper back exactly as it
    /// was. A trashed paper is hidden by the `deleted = 0` filter on every
    /// live query, dropped from `items_fts` by the `items_au_trash`
    /// trigger, and excluded from chunk search (`fts_chunks` /
    /// `knn_chunks` join back to live items).
    ///
    /// Deleting a missing or already-trashed id is a no-op row update that
    /// still appends the op (the historical behaviour — a double-click in
    /// a duplicates dialog must not error).
    pub fn delete_item(&mut self, id: &str, now_millis: i64) -> Result<OpLogEntry, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE items SET deleted = 1, updated_at = ?1, hlc = ?2 WHERE id = ?3",
            params![now_millis, hlc, id],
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

    /// One keyset page of the trash, most recently trashed first
    /// (`updated_at` is stamped by [`Self::delete_item`]). The cursor is
    /// `"<updated_at>|<ulid>"`, the same composite shape as the
    /// `YearNewest` list cursor.
    pub fn list_trashed_items(
        &self,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<ItemSummary>, DbError> {
        let limit = limit.clamp(1, 200);
        let (cursor_at, cursor_id): (Option<i64>, Option<String>) = match cursor {
            None => (None, None),
            Some(c) => {
                let Some((at, id)) = split_cursor(c) else {
                    return Err(DbError::InvalidCursor(c.to_owned()));
                };
                let (Ok(at), Ok(_)) = (at.parse::<i64>(), id.parse::<ulid::Ulid>()) else {
                    return Err(DbError::InvalidCursor(c.to_owned()));
                };
                (Some(at), Some(id.to_owned()))
            }
        };
        let mut stmt = self.conn.prepare(
            "SELECT i.id, i.item_type, i.title, i.year,
                    COALESCE(GROUP_CONCAT(c.family_name || ', ' || c.given_name, '; ' ORDER BY ic.position), '') AS creators,
                    i.is_favorite,
                    COALESCE((SELECT GROUP_CONCAT(t.tag, char(31)) FROM item_tags t WHERE t.item_id = i.id), '') AS tags,
                    i.updated_at, i.container_title, i.reading_status, i.priority, i.retracted
             FROM items i
             LEFT JOIN item_creators ic ON ic.item_id = i.id
             LEFT JOIN creators c ON c.id = ic.creator_id
             WHERE i.deleted = 1
               AND (?1 IS NULL OR i.updated_at < ?1 OR (i.updated_at = ?1 AND i.id < ?2))
             GROUP BY i.id, i.item_type, i.title, i.year, i.is_favorite, i.updated_at, i.container_title, i.reading_status, i.priority, i.retracted, i.reading_status, i.priority, i.retracted
             ORDER BY i.updated_at DESC, i.id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![cursor_at, cursor_id, (limit + 1) as i64], |r| {
            let type_str: String = r.get(1)?;
            Ok(ItemSummary {
                id: r.get(0)?,
                item_type: type_str.parse().expect("ItemType parse is infallible"),
                title: r.get(2)?,
                year: r.get(3)?,
                creators: r.get(4)?,
                is_favorite: r.get::<_, i64>(5)? != 0,
                tags: r
                    .get::<_, String>(6)?
                    .split('\u{1f}')
                    .filter(|t| !t.is_empty())
                    .map(str::to_string)
                    .collect(),
                updated_at: r.get(7)?,
                container_title: r.get(8)?,
                reading_status: r.get(9)?,
                priority: r.get(10)?,
                retracted: r.get::<_, i64>(11)? != 0,
            })
        })?;
        let mut items = rows.collect::<Result<Vec<_>, _>>()?;
        let next_cursor = if items.len() > limit {
            items.pop();
            items.last().map(|i| format!("{}|{}", i.updated_at, i.id))
        } else {
            None
        };
        Ok(Page { items, next_cursor })
    }

    /// Restore a trashed item: `deleted = 0` + `op_log` restore op in one
    /// txn. Relations, notes, attachments, chunks and annotations were
    /// preserved by [`Self::delete_item`], so nothing else needs repair;
    /// the `items_au_restore` trigger re-adds the FTS entry.
    ///
    /// Errors: [`DbError::ItemNotFound`] for a missing id,
    /// [`DbError::ItemNotTrashed`] when the item is live.
    pub fn restore_item(&mut self, id: &str, now_millis: i64) -> Result<OpLogEntry, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_trashed(&tx, id)?;
        tx.execute(
            "UPDATE items SET deleted = 0, updated_at = ?1, hlc = ?2 WHERE id = ?3",
            params![now_millis, hlc, id],
        )?;
        let op_json = serde_json::json!({"op": "restore", "id": id, "at": now_millis}).to_string();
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

    /// Permanently delete a TRASHED item ("empty trash" for one paper):
    /// the item row and everything that hangs off it — relations, notes,
    /// attachments, annotations, chunks + embeddings — in one txn, plus
    /// an `op_log` purge op so peers converge on the same absence.
    ///
    /// The content-addressed `blobs` rows/files are NOT removed: a blob
    /// may be shared by another item, and the store is append-only.
    /// Creator/tag vocabulary rows likewise stay.
    ///
    /// Errors: [`DbError::ItemNotFound`] for a missing id,
    /// [`DbError::ItemNotTrashed`] when the item is live — a live paper
    /// must go through the trash first.
    pub fn delete_item_permanent(
        &mut self,
        id: &str,
        now_millis: i64,
    ) -> Result<OpLogEntry, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::require_trashed(&tx, id)?;
        Self::purge_item_rows(&tx, self.vec_enabled, id)?;
        let op_json = serde_json::json!({"op": "purge", "id": id, "at": now_millis}).to_string();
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

    /// Exact number of trashed items.
    pub fn trash_count(&self) -> Result<i64, DbError> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM items WHERE deleted = 1", [], |r| {
                r.get(0)
            })?)
    }

    /// Permanently delete every trashed item in one transaction, one
    /// purge op per item so group peers converge exactly as with
    /// single permanent deletes. Empty trash writes no ops.
    pub fn empty_trash(&mut self, now_millis: i64) -> Result<Vec<OpLogEntry>, DbError> {
        let ids: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM items WHERE deleted = 1 ORDER BY updated_at, id")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut entries = Vec::with_capacity(ids.len());
        for id in &ids {
            Self::purge_item_rows(&tx, self.vec_enabled, id)?;
            let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
            let op = serde_json::json!({"op": "purge", "id": id, "at": now_millis});
            tx.execute(
                "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                 VALUES (?1,?2,'items',?3,?4,?5)",
                params![hlc, self.node_id, id, op.to_string(), ms],
            )?;
            entries.push(OpLogEntry {
                hlc,
                node_id: self.node_id.clone(),
                entity: "items".to_owned(),
                entity_id: id.clone(),
                op,
                ts: ms,
            });
        }
        tx.commit()?;
        Ok(entries)
    }

    /// Guard for restore / permanent delete, checked inside the write
    /// transaction so the state cannot change between check and write.
    fn require_trashed(tx: &Transaction, id: &str) -> Result<(), DbError> {
        let deleted: Option<i64> = tx
            .query_row(
                "SELECT deleted FROM items WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        match deleted {
            None => Err(DbError::ItemNotFound(id.to_owned())),
            Some(0) => Err(DbError::ItemNotTrashed(id.to_owned())),
            Some(_) => Ok(()),
        }
    }

    /// Hard-delete every row belonging to an item. Explicit deletes (not
    /// just `ON DELETE CASCADE`) so the purge is identical whether or not
    /// foreign keys are enforced on this connection. The `items_ad`
    /// trigger only fires for a live row; a trashed row has no FTS entry
    /// to drop.
    fn purge_item_rows(tx: &Transaction, vec_enabled: bool, id: &str) -> Result<(), DbError> {
        if vec_enabled {
            tx.execute(
                "DELETE FROM chunks_vec WHERE chunk_id IN (SELECT chunk_id FROM chunks WHERE item_id = ?1)",
                params![id],
            )?;
        }
        // Annotations first: their chunk_id points at chunks.
        tx.execute("DELETE FROM annotations WHERE item_id = ?1", params![id])?;
        tx.execute("DELETE FROM notes WHERE item_id = ?1", params![id])?;
        tx.execute("DELETE FROM attachments WHERE item_id = ?1", params![id])?;
        tx.execute("DELETE FROM item_blobs WHERE item_id = ?1", params![id])?;
        // The chunks_ad trigger drops the matching chunks_fts entries.
        tx.execute("DELETE FROM chunks WHERE item_id = ?1", params![id])?;
        tx.execute(
            "DELETE FROM item_relations WHERE item_a = ?1 OR item_b = ?1",
            params![id],
        )?;
        tx.execute("DELETE FROM item_tags WHERE item_id = ?1", params![id])?;
        tx.execute("DELETE FROM item_creators WHERE item_id = ?1", params![id])?;
        tx.execute(
            "DELETE FROM item_collections WHERE item_id = ?1",
            params![id],
        )?;
        tx.execute("DELETE FROM items WHERE id = ?1", params![id])?;
        Ok(())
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
        // The path comes from the one helper, so the layout can never drift
        // between "where the blob is written" and "where it is read".
        let path = Self::blob_path(storage_root, &hash);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let exists: Option<String> = self
            .conn
            .query_row(
                "SELECT hash FROM blobs WHERE hash = ?1",
                params![hash],
                |r| r.get(0),
            )
            .optional()?;
        // A `blobs` row alone is not the bytes: a synced attachment
        // creates the row (size/mime) before its blob file arrives,
        // and a placeholder size of 0 must heal here. The file is
        // stored whenever it is missing or the wrong size; only a
        // present, right-sized file is a dedup hit.
        let file_ok = std::fs::metadata(&path)
            .map(|m| m.len() == size as u64)
            .unwrap_or(false);
        if exists.is_none() || !file_ok {
            if !file_ok {
                std::fs::copy(src, &path)?;
            }
            self.conn.execute(
                "INSERT INTO blobs (hash, size, mime, created_at)
                 VALUES (?1,?2,'application/pdf',?3)
                 ON CONFLICT(hash) DO UPDATE SET size = excluded.size,
                   mime = COALESCE(blobs.mime, excluded.mime)",
                params![hash, size, now_ms()],
            )?;
            Ok((hash, !file_ok))
        } else {
            Ok((hash, false))
        }
    }

    /// The on-disk path of a content-addressed blob.
    ///
    /// `storage_root/ab/cd/<hash>.pdf` — exactly where [`Self::ingest_blob`]
    /// writes it. A hash too short to split falls back to `<hash>.pdf`
    /// directly under `storage_root` (never panics).
    #[must_use]
    pub fn blob_path(storage_root: &Path, hash: &str) -> PathBuf {
        match (hash.get(..2), hash.get(2..4)) {
            (Some(a), Some(b)) => storage_root.join(a).join(b).join(format!("{hash}.pdf")),
            _ => storage_root.join(format!("{hash}.pdf")),
        }
    }

    /// Record an attachment row for an item, appending an
    /// `attachments` op carrying the full snapshot (filename, blob
    /// hash, size, mime) in the same transaction so the attachment
    /// syncs (issue #33). The blob BYTES travel beside the op log
    /// through the transport's `blobs/` area; a peer that has the
    /// row but not yet the bytes shows it as not-downloaded.
    ///
    /// The blob must already exist in `blobs` (see [`Self::ingest_blob`]) —
    /// the `blob_hash` foreign key is enforced.
    pub fn insert_attachment(
        &mut self,
        item_id: &str,
        blob_hash: &str,
        filename: &str,
    ) -> Result<Attachment, DbError> {
        let id = ulid::Ulid::new().to_string();
        let (blob_size, mime): (Option<i64>, Option<String>) = self
            .conn
            .query_row(
                "SELECT size, mime FROM blobs WHERE hash = ?1",
                params![blob_hash],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .map(|(size, mime)| (Some(size), mime))
            .unwrap_or((None, None));
        let attachment = Attachment {
            id,
            item_id: item_id.to_owned(),
            blob_hash: Some(blob_hash.to_owned()),
            filename: filename.to_owned(),
            blob_size,
            mime,
            downloaded: false,
        };
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO attachments (id, item_id, blob_hash, filename, hlc)
             VALUES (?1,?2,?3,?4,?5)",
            params![
                attachment.id,
                attachment.item_id,
                attachment.blob_hash,
                attachment.filename,
                hlc
            ],
        )?;
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'attachments',?3,?4,?5)",
            params![
                hlc,
                self.node_id,
                attachment.id,
                serde_json::to_string(&attachment)?,
                ms
            ],
        )?;
        tx.commit()?;
        Ok(attachment)
    }

    /// All attachments of an item, oldest first. `downloaded` is
    /// left `false`: only a caller that knows the storage root can
    /// answer it (see [`Attachment`]).
    pub fn list_attachments(&self, item_id: &str) -> Result<Vec<Attachment>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT a.id, a.item_id, a.blob_hash, a.filename, b.size, b.mime
             FROM attachments a LEFT JOIN blobs b ON b.hash = a.blob_hash
             WHERE a.item_id = ?1
             ORDER BY a.filename COLLATE NOCASE, a.id",
        )?;
        let rows = stmt
            .query_map(params![item_id], |r| {
                Ok(Attachment {
                    id: r.get(0)?,
                    item_id: r.get(1)?,
                    blob_hash: r.get(2)?,
                    filename: r.get(3)?,
                    blob_size: r.get(4)?,
                    mime: r.get(5)?,
                    downloaded: false,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Rename one attachment, appending a fresh `attachments`
    /// snapshot op so the new filename syncs (whole-row LWW, like
    /// notes). Returns the updated row, or `None` for an unknown id
    /// (no op then: nothing here to rename).
    pub fn rename_attachment(
        &mut self,
        id: &str,
        filename: &str,
    ) -> Result<Option<Attachment>, DbError> {
        let current: Option<Attachment> = self
            .conn
            .query_row(
                "SELECT a.id, a.item_id, a.blob_hash, a.filename, b.size, b.mime
                 FROM attachments a LEFT JOIN blobs b ON b.hash = a.blob_hash
                 WHERE a.id = ?1",
                params![id],
                |r| {
                    Ok(Attachment {
                        id: r.get(0)?,
                        item_id: r.get(1)?,
                        blob_hash: r.get(2)?,
                        filename: r.get(3)?,
                        blob_size: r.get(4)?,
                        mime: r.get(5)?,
                        downloaded: false,
                    })
                },
            )
            .optional()?;
        let Some(mut attachment) = current else {
            return Ok(None);
        };
        attachment.filename = filename.to_owned();
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE attachments SET filename = ?2, hlc = ?3 WHERE id = ?1",
            params![id, filename, hlc],
        )?;
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'attachments',?3,?4,?5)",
            params![
                hlc,
                self.node_id,
                id,
                serde_json::to_string(&attachment)?,
                ms
            ],
        )?;
        tx.commit()?;
        Ok(Some(attachment))
    }

    /// Delete one attachment row, appending an `attachments`
    /// tombstone op in the same transaction so the delete syncs and
    /// beats older upserts on replay (issue #33). The blob bytes and
    /// `blobs` row stay: the store is append-only and another item
    /// (or a peer) may still reference the same hash. Returns true
    /// when a row was removed; an unknown id is a no-op with no op.
    pub fn delete_attachment(&mut self, id: &str) -> Result<bool, DbError> {
        let row: Option<(String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT item_id, blob_hash FROM attachments WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((item_id, blob_hash)) = row else {
            return Ok(false);
        };
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM attachments WHERE id = ?1", params![id])?;
        Self::unlink_blob_if_unreferenced(&tx, &item_id, blob_hash.as_deref())?;
        Self::emit_attachment_delete(
            &tx,
            &self.hlc,
            &self.node_id,
            id,
            &item_id,
            blob_hash.as_deref(),
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Drop the `item_blobs` link when no attachment of the item
    /// references the hash any more.
    fn unlink_blob_if_unreferenced(
        tx: &Transaction,
        item_id: &str,
        blob_hash: Option<&str>,
    ) -> Result<(), DbError> {
        if let Some(hash) = blob_hash {
            tx.execute(
                "DELETE FROM item_blobs WHERE item_id = ?1 AND hash = ?2
                 AND NOT EXISTS (SELECT 1 FROM attachments
                                 WHERE item_id = ?1 AND blob_hash = ?2)",
                params![item_id, hash],
            )?;
        }
        Ok(())
    }

    /// Append an `attachments` tombstone op inside `tx` (shared by
    /// local delete and duplicate merge, where the row is already
    /// gone by SQL).
    fn emit_attachment_delete(
        tx: &Transaction,
        hlc_state: &Mutex<HlcState>,
        node_id: &str,
        id: &str,
        item_id: &str,
        blob_hash: Option<&str>,
    ) -> Result<(), DbError> {
        let (hlc, ms) = Self::next_hlc(hlc_state, node_id);
        let op = serde_json::json!({
            "op": "delete", "id": id, "item_id": item_id, "blob_hash": blob_hash
        });
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'attachments',?3,?4,?5)",
            params![hlc, node_id, id, op.to_string(), ms],
        )?;
        Ok(())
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
        "INSERT INTO items (id, item_type, title, date, year, doi, url, container_title, volume, issue, pages, publisher, isbn, issn, edition, arxiv_id, pmid, abstract_text, deleted, created_at, updated_at, hlc)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)
         ON CONFLICT(id) DO UPDATE SET item_type=excluded.item_type, title=excluded.title,
           date=excluded.date, year=excluded.year, doi=excluded.doi, url=excluded.url,
           container_title=excluded.container_title, volume=excluded.volume,
           issue=excluded.issue, pages=excluded.pages, publisher=excluded.publisher,
           isbn=excluded.isbn, issn=excluded.issn, edition=excluded.edition,
           arxiv_id=excluded.arxiv_id, pmid=excluded.pmid,
           abstract_text=excluded.abstract_text,
           deleted=excluded.deleted, updated_at=excluded.updated_at, hlc=excluded.hlc",
        params![
            item.id,
            item.item_type.as_str(),
            item.title,
            item.date,
            item.year,
            item.doi,
            item.url,
            item.container_title,
            item.volume,
            item.issue,
            item.pages,
            item.publisher,
            item.isbn,
            item.issn,
            item.edition,
            item.arxiv_id,
            item.pmid,
            item.abstract_text,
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

    /// Check a collection can be stored: non-blank name, and a parent
    /// that exists, is not the collection itself, and does not make a
    /// cycle (walking the parent's ancestors must never reach this
    /// collection, and must terminate).
    fn validate_collection(conn: &Connection, col: &Collection) -> Result<(), DbError> {
        if col.name.trim().is_empty() {
            return Err(DbError::InvalidCollection(
                "a collection needs a name".into(),
            ));
        }
        let Some(parent) = col.parent_id.as_deref() else {
            return Ok(());
        };
        if parent == col.id {
            return Err(DbError::InvalidCollection(
                "a collection cannot be its own parent".into(),
            ));
        }
        let mut seen = std::collections::HashSet::new();
        let mut cur = Some(parent.to_owned());
        while let Some(id) = cur {
            if id == col.id {
                return Err(DbError::InvalidCollection(
                    "that parent would make a cycle".into(),
                ));
            }
            if !seen.insert(id.clone()) {
                return Err(DbError::InvalidCollection(
                    "the parent chain already contains a cycle".into(),
                ));
            }
            cur = conn
                .query_row(
                    "SELECT parent_id FROM collections WHERE id = ?1",
                    params![id],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .ok_or_else(|| DbError::InvalidCollection(format!("no parent collection {id}")))?;
        }
        Ok(())
    }

    /// Insert or replace a collection, appending the `op_log` row in the same
    /// transaction (collections converge over sync like everything else).
    /// The snapshot carries `parent_id`, so the tree syncs with the row.
    pub fn upsert_collection(
        &mut self,
        col: &Collection,
        now_millis: i64,
    ) -> Result<OpLogEntry, DbError> {
        let col = Collection {
            name: col.name.trim().to_owned(),
            ..col.clone()
        };
        Self::validate_collection(&self.conn, &col)?;
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let op_json = serde_json::to_string(&col)?;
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

    /// Delete a collection and the item links that point at it.
    ///
    /// The papers themselves are NOT touched — a collection is a filing
    /// decision, not the paper. Papers filed directly in it become
    /// unfiled (unless filed elsewhere too). Subcollections are NOT
    /// deleted with it: they move up to the deleted collection's own
    /// parent (top level when it had none), so a delete can never take
    /// a whole branch of the tree with it.
    ///
    /// The `op_log` row makes the delete travel to the other devices,
    /// and one upsert op per reparented child (newer HLCs, same
    /// transaction) makes the children's new parents converge too —
    /// replaying the delete alone also reparents, so a peer that only
    /// receives the delete still lands in the same tree.
    pub fn delete_collection(&mut self, id: &str, now_millis: i64) -> Result<OpLogEntry, DbError> {
        // Read the tree shape before opening the write transaction, and
        // pre-generate every HLC this delete will stamp.
        let grandparent: Option<String> = self
            .conn
            .query_row(
                "SELECT parent_id FROM collections WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?
            .flatten()
            .filter(|parent| {
                self.conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM collections WHERE id = ?1)",
                        params![parent],
                        |r| r.get::<_, bool>(0),
                    )
                    .unwrap_or(false)
            });
        let children: Vec<Collection> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, name FROM collections WHERE parent_id = ?1 ORDER BY name COLLATE NOCASE, id",
            )?;
            let rows = stmt.query_map(params![id], |r| {
                Ok(Collection {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    parent_id: grandparent.clone(),
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let child_ops: Vec<(String, i64, String)> = children
            .iter()
            .map(|child| {
                let (child_hlc, child_ms) = Self::next_hlc(&self.hlc, &self.node_id);
                let json = serde_json::to_string(child)?;
                Ok((child_hlc, child_ms, json))
            })
            .collect::<Result<_, DbError>>()?;
        let op_json = serde_json::json!({
            "op": "delete", "id": id, "at": now_millis,
            "reparent_to": grandparent,
        })
        .to_string();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (child, (child_hlc, child_ms, child_json)) in children.iter().zip(&child_ops) {
            tx.execute(
                "UPDATE collections SET parent_id = ?2, updated_at = ?3, hlc = ?4 WHERE id = ?1",
                params![child.id, child.parent_id, now_millis, child_hlc],
            )?;
            tx.execute(
                "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'collections',?3,?4,?5)",
                params![child_hlc, self.node_id, child.id, child_json, child_ms],
            )?;
        }
        tx.execute(
            "DELETE FROM item_collections WHERE collection_id = ?1",
            params![id],
        )?;
        tx.execute("DELETE FROM collections WHERE id = ?1", params![id])?;
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'collections',?3,?4,?5)",
            params![hlc, self.node_id, id, op_json, ms],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "collections".to_owned(),
            entity_id: id.to_owned(),
            op: serde_json::from_str(&op_json)?,
            ts: ms,
        })
    }

    /// Keyset item listing: rows ordered by `filter.sort`, over-fetched by
    /// one to compute `next_cursor`. Never scans the whole table.
    ///
    /// The cursor format follows the active sort: a bare ULID for the two
    /// `Added*` orders, `"<year>|<ulid>"` for `YearNewest` and
    /// `"<title>|<ulid>"` for `TitleAz`.
    pub fn list_items_keyset(
        &self,
        cursor: Option<&str>,
        limit: usize,
        filter: &ItemFilter,
    ) -> Result<Page<ItemSummary>, DbError> {
        let limit = limit.clamp(1, 200);
        let sort = filter.sort;
        let decoded = decode_cursor(cursor, sort)?;
        // ?1 = cursor key (ULID / year / title), ?2 = cursor ULID (composite
        // sorts only); filters are numbered explicitly from ?3 in order;
        // LIMIT takes the last number.
        let (cursor_cond, order_by, mut next_idx) = match sort {
            ItemSort::AddedOldest => (
                "(?1 IS NULL OR i.id > ?1)".to_owned(),
                "i.id ASC".to_owned(),
                2,
            ),
            ItemSort::AddedNewest => (
                "(?1 IS NULL OR i.id < ?1)".to_owned(),
                "i.id DESC".to_owned(),
                2,
            ),
            ItemSort::YearNewest => (
                "(?1 IS NULL OR COALESCE(i.year, 0) < ?1 \
                 OR (COALESCE(i.year, 0) = ?1 AND i.id < ?2))"
                    .to_owned(),
                "COALESCE(i.year, 0) DESC, i.id DESC".to_owned(),
                3,
            ),
            ItemSort::TitleAz => (
                "(?1 IS NULL OR i.title COLLATE NOCASE > ?1 \
                 OR (i.title COLLATE NOCASE = ?1 AND i.id > ?2))"
                    .to_owned(),
                "i.title COLLATE NOCASE ASC, i.id ASC".to_owned(),
                3,
            ),
            ItemSort::PriorityQueue => (
                "(?1 IS NULL OR i.priority < ?1 \
                 OR (i.priority = ?1 AND i.id > ?2))"
                    .to_owned(),
                "i.priority DESC, i.id ASC".to_owned(),
                3,
            ),
        };
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        match &decoded {
            KeyCursor::None => match sort {
                ItemSort::YearNewest | ItemSort::PriorityQueue => {
                    args.push(Box::new(None::<i32>));
                    args.push(Box::new(None::<String>));
                }
                ItemSort::TitleAz => {
                    args.push(Box::new(None::<String>));
                    args.push(Box::new(None::<String>));
                }
                _ => args.push(Box::new(None::<String>)),
            },
            KeyCursor::Id(id) => args.push(Box::new(Some(id.clone()))),
            KeyCursor::Year(year, id) => {
                args.push(Box::new(Some(*year)));
                args.push(Box::new(Some(id.clone())));
            }
            KeyCursor::Title(title, id) => {
                args.push(Box::new(Some(title.clone())));
                args.push(Box::new(Some(id.clone())));
            }
        }
        let mut conds = String::new();

        if let Some(q) = &filter.query {
            // The search box promises "papers, authors, tags", so the query
            // has to look in every place a user would expect. Each branch
            // below is one of those places, OR-ed together:
            //
            //   title / DOI   — the FTS index (fast), or a LIKE fallback
            //                   when the query has no indexable token;
            //   abstract      — free text the producer attached;
            //   authors       — family or given name of any creator;
            //   tags          — the item's own tags.
            //
            // The LIKE branches share one escaped pattern; `%` and `_` in
            // the user's query are escaped so they stay literal.
            let like = format!("%{}%", escape_like(q));
            let mut branches: Vec<String> = Vec::new();

            if let Some(mq) = fts_query(q) {
                branches.push(format!(
                    "i.rowid IN (SELECT rowid FROM items_fts WHERE items_fts MATCH ?{next_idx})"
                ));
                args.push(Box::new(mq));
                next_idx += 1;
            } else {
                branches.push(format!(
                    "i.title LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE"
                ));
                args.push(Box::new(like.clone()));
                next_idx += 1;
            }

            branches.push(format!(
                "i.abstract_text LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE"
            ));
            args.push(Box::new(like.clone()));
            next_idx += 1;

            // Rich fields: journal, publisher and the identifiers a user
            // might paste into the search box.
            branches.push(format!(
                "(i.container_title LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE \
                  OR i.publisher LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE \
                  OR i.isbn LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE \
                  OR i.issn LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE \
                  OR i.arxiv_id LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE \
                  OR i.pmid LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE)"
            ));
            args.push(Box::new(like.clone()));
            next_idx += 1;

            branches.push(format!(
                "EXISTS (SELECT 1 FROM item_creators ic \
                 JOIN creators c ON c.id = ic.creator_id \
                 WHERE ic.item_id = i.id \
                 AND (c.family_name LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE \
                   OR c.given_name LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE))"
            ));
            args.push(Box::new(like.clone()));
            next_idx += 1;

            branches.push(format!(
                "EXISTS (SELECT 1 FROM item_tags t WHERE t.item_id = i.id \
                 AND t.tag LIKE ?{next_idx} ESCAPE '\\' COLLATE NOCASE)"
            ));
            args.push(Box::new(like));
            next_idx += 1;

            conds.push_str(&format!(" AND ({})", branches.join(" OR ")));
        }
        if let Some(col) = &filter.collection_id {
            // Recursive, like the sidebar count: selecting a parent
            // shows its subcollections' papers too. UNION (not UNION
            // ALL) keeps a parent cycle from recursing forever.
            conds.push_str(&format!(
                " AND EXISTS (WITH RECURSIVE subtree(id) AS \
                    (SELECT ?{next_idx} \
                     UNION SELECT c.id FROM collections c \
                     JOIN subtree s ON c.parent_id = s.id) \
                 SELECT 1 FROM item_collections x WHERE x.item_id = i.id \
                   AND x.collection_id IN (SELECT id FROM subtree))"
            ));
            args.push(Box::new(col.clone()));
            next_idx += 1;
        }
        // Multi-tag: `all` = one EXISTS per tag (the item carries every
        // selected tag), `any` = one EXISTS over the set. Same all/any
        // semantics as saved-search tag conditions.
        let tags = filter.effective_tags();
        if !tags.is_empty() {
            match filter.tag_mode {
                SearchMatchMode::All => {
                    for tag in &tags {
                        conds.push_str(&format!(
                            " AND EXISTS (SELECT 1 FROM item_tags x WHERE x.item_id = i.id AND x.tag = ?{next_idx})"
                        ));
                        args.push(Box::new(tag.clone()));
                        next_idx += 1;
                    }
                }
                SearchMatchMode::Any => {
                    let marks = tags
                        .iter()
                        .map(|_| {
                            let mark = format!("?{next_idx}");
                            next_idx += 1;
                            mark
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    conds.push_str(&format!(
                        " AND EXISTS (SELECT 1 FROM item_tags x WHERE x.item_id = i.id AND x.tag IN ({marks}))"
                    ));
                    for tag in &tags {
                        args.push(Box::new(tag.clone()));
                    }
                }
            }
        }
        if let Some(t) = &filter.item_type {
            conds.push_str(&format!(" AND i.item_type = ?{next_idx}"));
            args.push(Box::new(t.as_str()));
            next_idx += 1;
        }
        if let Some(fav) = filter.favorites {
            conds.push_str(&format!(" AND i.is_favorite = ?{next_idx}"));
            args.push(Box::new(i64::from(fav)));
            next_idx += 1;
        }
        if let Some(unfiled) = filter.unfiled {
            let exists = "EXISTS (SELECT 1 FROM item_collections x WHERE x.item_id = i.id)";
            if unfiled {
                conds.push_str(&format!(" AND NOT {exists}"));
            } else {
                conds.push_str(&format!(" AND {exists}"));
            }
        }
        if !filter.reading_statuses.is_empty() {
            let marks = filter
                .reading_statuses
                .iter()
                .map(|_| {
                    let mark = format!("?{next_idx}");
                    next_idx += 1;
                    mark
                })
                .collect::<Vec<_>>()
                .join(", ");
            conds.push_str(&format!(" AND i.reading_status IN ({marks})"));
            for status in &filter.reading_statuses {
                args.push(Box::new(status.clone()));
            }
        }
        if let Some(retracted) = filter.retracted {
            conds.push_str(&format!(" AND i.retracted = ?{next_idx}"));
            args.push(Box::new(i64::from(retracted)));
            next_idx += 1;
        }
        if !filter.include_deleted {
            conds.push_str(" AND i.deleted = 0");
        }
        let sql = format!(
            "SELECT i.id, i.item_type, i.title, i.year,
                    COALESCE(GROUP_CONCAT(c.family_name || ', ' || c.given_name, '; ' ORDER BY ic.position), '') AS creators,
                    i.is_favorite,
                    COALESCE((SELECT GROUP_CONCAT(t.tag, char(31)) FROM item_tags t WHERE t.item_id = i.id), '') AS tags,
                    i.updated_at, i.container_title, i.reading_status, i.priority, i.retracted
             FROM items i
             LEFT JOIN item_creators ic ON ic.item_id = i.id
             LEFT JOIN creators c ON c.id = ic.creator_id
             WHERE {cursor_cond}{conds}
             GROUP BY i.id, i.item_type, i.title, i.year, i.is_favorite, i.updated_at, i.container_title, i.reading_status, i.priority, i.retracted, i.reading_status, i.priority, i.retracted
             ORDER BY {order_by} LIMIT ?{next_idx}"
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
                is_favorite: r.get::<_, i64>(5)? != 0,
                tags: r
                    .get::<_, String>(6)?
                    .split('\u{1f}')
                    .filter(|t| !t.is_empty())
                    .map(str::to_string)
                    .collect(),
                updated_at: r.get(7)?,
                container_title: r.get(8)?,
                reading_status: r.get(9)?,
                priority: r.get(10)?,
                retracted: r.get::<_, i64>(11)? != 0,
            });
        }
        let next_cursor = if items.len() > limit {
            items.pop();
            items.last().map(|i| match sort {
                ItemSort::AddedOldest | ItemSort::AddedNewest => i.id.clone(),
                ItemSort::YearNewest => format!("{}|{}", i.year.unwrap_or(0), i.id),
                ItemSort::PriorityQueue => format!("{}|{}", i.priority, i.id),
                ItemSort::TitleAz => format!("{}|{}", i.title, i.id),
            })
        } else {
            None
        };
        Ok(Page { items, next_cursor })
    }

    /// Whole-library search for the command palette (issue #14).
    ///
    /// The palette used to filter only the page already loaded in the
    /// centre pane, so a paper beyond page one (or outside the current
    /// sidebar filter) could never be jumped to. This queries the live
    /// library directly — title/DOI/abstract/rich fields via the same
    /// branches as the global search box, plus authors and tags — and
    /// returns at most `limit` summaries (clamped to 1..=50), newest
    /// first. An empty query returns the most recently added papers,
    /// which is what the palette shows before the user types. Trashed
    /// papers are never returned.
    pub fn palette_search(&self, query: &str, limit: usize) -> Result<Vec<ItemSummary>, DbError> {
        let query = query.trim();
        let filter = ItemFilter {
            query: (!query.is_empty()).then(|| query.to_string()),
            sort: ItemSort::AddedNewest,
            ..ItemFilter::default()
        };
        Ok(self
            .list_items_keyset(None, limit.clamp(1, 50), &filter)?
            .items)
    }

    /// Full item by id, or `None`. Reconstructs creators (position order),
    /// tags, and collections. Returns soft-deleted rows too (caller filters).
    pub fn get_item(&self, id: &str) -> Result<Option<Item>, DbError> {
        let row = self
            .conn
            .query_row(
                "SELECT id, item_type, title, date, year, doi, url, container_title, volume, issue, pages, publisher, isbn, issn, edition, arxiv_id, pmid, abstract_text, deleted, created_at, updated_at FROM items WHERE id = ?1",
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
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, Option<String>>(8)?,
                        r.get::<_, Option<String>>(9)?,
                        r.get::<_, Option<String>>(10)?,
                        r.get::<_, Option<String>>(11)?,
                        r.get::<_, Option<String>>(12)?,
                        r.get::<_, Option<String>>(13)?,
                        r.get::<_, Option<String>>(14)?,
                        r.get::<_, Option<String>>(15)?,
                        r.get::<_, Option<String>>(16)?,
                        r.get::<_, Option<String>>(17)?,
                        r.get::<_, bool>(18)?,
                        r.get::<_, i64>(19)?,
                        r.get::<_, i64>(20)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            id,
            type_str,
            title,
            date,
            year,
            doi,
            url,
            container_title,
            volume,
            issue,
            pages,
            publisher,
            isbn,
            issn,
            edition,
            arxiv_id,
            pmid,
            abstract_text,
            deleted,
            created_at,
            updated_at,
        )) = row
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
            container_title,
            volume,
            issue,
            pages,
            publisher,
            isbn,
            issn,
            edition,
            arxiv_id,
            pmid,
            abstract_text,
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
                // State ops carry {"op": "delete"|"restore"|"purge", ...};
                // anything else is a full item snapshot (upsert).
                if let Some(kind @ ("delete" | "restore" | "purge")) =
                    entry.op.get("op").and_then(serde_json::Value::as_str)
                {
                    return self.replay_item_state_op(kind, entry);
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
                // A purge leaves no row to compare HLCs against, so an
                // older upsert replayed after it would resurrect the
                // paper. The purge op itself is the tombstone: skip any
                // upsert it beats. (A NEWER upsert — a deliberate
                // re-import under the same id — still applies.)
                let purged_after: bool = self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM op_log
                     WHERE entity = 'items' AND entity_id = ?1 AND hlc > ?2
                       AND json_extract(op, '$.op') = 'purge')",
                    params![item.id, entry.hlc],
                    |r| r.get(0),
                )?;
                if purged_after {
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
                // Delete ops carry {"op": "delete", ...}; anything else is
                // a full collection snapshot.
                if entry.op.get("op").and_then(serde_json::Value::as_str) == Some("delete") {
                    let cur: Option<String> = self
                        .conn
                        .query_row(
                            "SELECT hlc FROM collections WHERE id = ?1",
                            params![entry.entity_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                        return Ok(false);
                    }
                    // Children move up to the deleted collection's
                    // parent, exactly as a local delete does — from
                    // the op's `reparent_to` when present (the row may
                    // already be gone here), else from the row itself.
                    // A parent this library does not have means top
                    // level rather than a dangling reference.
                    let reparent_to: Option<String> = entry
                        .op
                        .get("reparent_to")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| {
                            self.conn
                                .query_row(
                                    "SELECT parent_id FROM collections WHERE id = ?1",
                                    params![entry.entity_id],
                                    |r| r.get::<_, Option<String>>(0),
                                )
                                .optional()
                                .ok()
                                .flatten()
                                .flatten()
                        })
                        .filter(|parent| {
                            parent != &entry.entity_id
                                && self
                                    .conn
                                    .query_row(
                                        "SELECT EXISTS(SELECT 1 FROM collections WHERE id = ?1)",
                                        params![parent],
                                        |r| r.get::<_, bool>(0),
                                    )
                                    .unwrap_or(false)
                        });
                    let tx = self
                        .conn
                        .transaction_with_behavior(TransactionBehavior::Immediate)?;
                    tx.execute(
                        "UPDATE collections SET parent_id = ?2 WHERE parent_id = ?1",
                        params![entry.entity_id, reparent_to],
                    )?;
                    tx.execute(
                        "DELETE FROM item_collections WHERE collection_id = ?1",
                        params![entry.entity_id],
                    )?;
                    tx.execute(
                        "DELETE FROM collections WHERE id = ?1",
                        params![entry.entity_id],
                    )?;
                    tx.execute(
                        "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                         VALUES (?1,?2,'collections',?3,?4,?5) ON CONFLICT(hlc) DO NOTHING",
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
                    return Ok(true);
                }
                // An older upsert replayed after a delete must not
                // resurrect the collection (the delete op is the tombstone).
                let deleted_after: bool = self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM op_log
                     WHERE entity = 'collections' AND entity_id = ?1 AND hlc > ?2
                       AND json_extract(op, '$.op') = 'delete')",
                    params![entry.entity_id, entry.hlc],
                    |r| r.get(0),
                )?;
                if deleted_after {
                    return Ok(false);
                }
                let mut col: Collection =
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
                // A parent this library cannot honour — itself, a
                // collection it does not have yet, or one that would
                // close a cycle from concurrent moves — lands at top
                // level instead of failing the whole sync batch or
                // storing a cycle. Local upserts reject these outright;
                // replay must converge, not error.
                if Self::validate_collection(&self.conn, &col).is_err() {
                    col.parent_id = None;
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
            "saved_searches" => {
                let is_delete =
                    entry.op.get("op").and_then(serde_json::Value::as_str) == Some("delete");
                let cur: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT hlc FROM saved_searches WHERE id = ?1",
                        params![entry.entity_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                    return Ok(false);
                }
                if !is_delete {
                    let deleted_after: bool = self.conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM op_log
                         WHERE entity = 'saved_searches' AND entity_id = ?1 AND hlc > ?2
                           AND json_extract(op, '$.op') = 'delete')",
                        params![entry.entity_id, entry.hlc],
                        |r| r.get(0),
                    )?;
                    if deleted_after {
                        return Ok(false);
                    }
                }
                let op_json = serde_json::to_string(&entry.op)?;
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                if is_delete {
                    tx.execute(
                        "DELETE FROM saved_searches WHERE id = ?1",
                        params![entry.entity_id],
                    )?;
                } else {
                    let search: SavedSearch =
                        serde_json::from_value(entry.op.clone()).map_err(DbError::OpEncode)?;
                    tx.execute(
                        "INSERT INTO saved_searches (id, name, definition, created_at, updated_at, hlc)
                         VALUES (?1,?2,?3,?4,?5,?6)
                         ON CONFLICT(id) DO UPDATE SET name=excluded.name,
                           definition=excluded.definition,
                           updated_at=excluded.updated_at, hlc=excluded.hlc",
                        params![
                            search.id,
                            search.name,
                            op_json,
                            search.created_at,
                            entry.ts,
                            entry.hlc
                        ],
                    )?;
                }
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                     VALUES (?1,?2,'saved_searches',?3,?4,?5) ON CONFLICT(hlc) DO NOTHING",
                    params![entry.hlc, entry.node_id, entry.entity_id, op_json, entry.ts],
                )?;
                tx.commit()?;
                self.observe_hlc(&entry.hlc);
                Ok(true)
            }
            "tags" => {
                let kind = entry
                    .op
                    .get("op")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let from = entry.entity_id.clone();
                let cur: Option<String> = self
                    .conn
                    .query_row("SELECT hlc FROM tags WHERE name = ?1", params![from], |r| {
                        r.get(0)
                    })
                    .optional()?;
                if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                    return Ok(false);
                }
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                match kind {
                    "delete" => {
                        tx.execute("DELETE FROM item_tags WHERE tag = ?1", params![from])?;
                        tx.execute("DELETE FROM tags WHERE name = ?1", params![from])?;
                    }
                    "update" => {
                        let to = entry
                            .op
                            .get("to")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or(&from)
                            .to_owned();
                        let color = entry.op.get("color").and_then(|v| v.as_str());
                        tx.execute(
                            "INSERT INTO tags (name, color, hlc) VALUES (?1,?2,?3)
                             ON CONFLICT(name) DO UPDATE SET color=excluded.color, hlc=excluded.hlc",
                            params![to, color, entry.hlc],
                        )?;
                        if to != from {
                            tx.execute(
                                "INSERT OR IGNORE INTO item_tags (item_id, tag)
                                 SELECT item_id, ?2 FROM item_tags WHERE tag = ?1",
                                params![from, to],
                            )?;
                            tx.execute("DELETE FROM item_tags WHERE tag = ?1", params![from])?;
                            tx.execute("DELETE FROM tags WHERE name = ?1", params![from])?;
                            rewrite_saved_search_tag(
                                &tx,
                                &from,
                                &to,
                                entry.ts,
                                &self.hlc,
                                &self.node_id,
                            )?;
                        }
                    }
                    _ => return Ok(false),
                }
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                     VALUES (?1,?2,'tags',?3,?4,?5) ON CONFLICT(hlc) DO NOTHING",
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

            "item_relations" => {
                let kind = entry
                    .op
                    .get("op")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let (Some(a), Some(b)) = (
                    entry.op.get("a").and_then(serde_json::Value::as_str),
                    entry.op.get("b").and_then(serde_json::Value::as_str),
                ) else {
                    return Ok(false);
                };
                let (item_a, item_b) = Self::relation_pair(a, b);
                if item_a == item_b {
                    return Ok(false);
                }
                let cur: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT hlc FROM item_relations WHERE item_a = ?1 AND item_b = ?2",
                        params![item_a, item_b],
                        |r| r.get(0),
                    )
                    .optional()?;
                if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                    return Ok(false);
                }
                let deleted = match kind {
                    "link" => 0,
                    "unlink" => 1,
                    _ => return Ok(false),
                };
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute(
                    "INSERT INTO item_relations (item_a, item_b, created_at, hlc, deleted) VALUES (?1,?2,?3,?4,?5)
                     ON CONFLICT(item_a, item_b) DO UPDATE SET deleted = excluded.deleted, hlc = excluded.hlc",
                    params![item_a, item_b, entry.ts, entry.hlc, deleted],
                )?;
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'item_relations',?3,?4,?5) ON CONFLICT(hlc) DO NOTHING",
                    params![entry.hlc, entry.node_id, entry.entity_id, serde_json::to_string(&entry.op)?, entry.ts],
                )?;
                tx.commit()?;
                self.observe_hlc(&entry.hlc);
                Ok(true)
            }
            // Favourites / reading state / notes (issue #33). Each is
            // its own entity with its own last-writer HLC column, so
            // these ops LWW against each other only — a star toggle
            // never blocks a concurrent metadata edit, and an item
            // snapshot never clobbers them (snapshots do not carry
            // them). Older peers do not know these entities and skip
            // them via the `_` arm below, exactly as this build skips
            // entities from the future.
            "item_favorites" => {
                let Some(favorite) = entry
                    .op
                    .get("favorite")
                    .and_then(serde_json::Value::as_bool)
                    .filter(|_| {
                        entry.op.get("op").and_then(serde_json::Value::as_str) == Some("set")
                    })
                else {
                    return Ok(false);
                };
                let cur: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT favorite_hlc FROM items WHERE id = ?1",
                        params![entry.entity_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                    return Ok(false);
                }
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                // A trashed item still takes the star (restore revives
                // it as it was). A missing item (purged, or its upsert
                // has not arrived) records the op so it keeps
                // propagating, but applies nothing and reports skipped;
                // re-pushing it after the item lands applies it.
                let changed = tx.execute(
                    "UPDATE items SET is_favorite = ?2, favorite_hlc = ?3 WHERE id = ?1",
                    params![entry.entity_id, i64::from(favorite), entry.hlc],
                )?;
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                     VALUES (?1,?2,'item_favorites',?3,?4,?5) ON CONFLICT(hlc) DO NOTHING",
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
                Ok(changed > 0)
            }
            "item_reading" => {
                // The op carries the FULL status+priority pair, so a
                // partial local edit still converges as one LWW unit.
                // `last_read_page` is deliberately not in the op: it
                // is device-local (see `set_last_read_page`).
                let (Some(status), Some(priority)) = (
                    entry.op.get("status").and_then(serde_json::Value::as_str),
                    entry.op.get("priority").and_then(serde_json::Value::as_i64),
                ) else {
                    return Ok(false);
                };
                if entry.op.get("op").and_then(serde_json::Value::as_str) != Some("set")
                    || !matches!(status, "unread" | "reading" | "read")
                {
                    return Ok(false);
                }
                let cur: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT reading_hlc FROM items WHERE id = ?1",
                        params![entry.entity_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                    return Ok(false);
                }
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                let changed = tx.execute(
                    "UPDATE items SET reading_status = ?2, priority = ?3, reading_hlc = ?4
                     WHERE id = ?1",
                    params![entry.entity_id, status, priority.clamp(0, 3), entry.hlc],
                )?;
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                     VALUES (?1,?2,'item_reading',?3,?4,?5) ON CONFLICT(hlc) DO NOTHING",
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
                Ok(changed > 0)
            }
            "notes" => {
                // Delete ops carry {"op": "delete", ...}; anything
                // else is a full note snapshot. Concurrent edits (and
                // edit-vs-delete) resolve whole-note LWW by HLC: the
                // newer op wins entire, there is no text merge.
                let is_delete =
                    entry.op.get("op").and_then(serde_json::Value::as_str) == Some("delete");
                let cur: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT hlc FROM notes WHERE id = ?1",
                        params![entry.entity_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                    return Ok(false);
                }
                if !is_delete {
                    // The delete op is the tombstone: an older upsert
                    // replayed after it must not resurrect the note.
                    // A NEWER upsert (a deliberate re-create/edit that
                    // post-dates the delete) still applies.
                    let deleted_after: bool = self.conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM op_log
                         WHERE entity = 'notes' AND entity_id = ?1 AND hlc > ?2
                           AND json_extract(op, '$.op') = 'delete')",
                        params![entry.entity_id, entry.hlc],
                        |r| r.get(0),
                    )?;
                    if deleted_after {
                        return Ok(false);
                    }
                }
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                let mut applied = true;
                if is_delete {
                    tx.execute("DELETE FROM notes WHERE id = ?1", params![entry.entity_id])?;
                } else {
                    let note: Note =
                        serde_json::from_value(entry.op.clone()).map_err(DbError::OpEncode)?;
                    if note.id != entry.entity_id {
                        return Ok(false);
                    }
                    // The note's item may be trashed (fine: the row
                    // exists and restore revives both) or missing
                    // entirely (purged, or its upsert has not
                    // arrived). Missing must not fail the batch on
                    // the foreign key: record the op so it keeps
                    // propagating, apply nothing, report skipped.
                    // Re-pushing after the item lands applies it.
                    let item_exists: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM items WHERE id = ?1)",
                        params![note.item_id],
                        |r| r.get(0),
                    )?;
                    if item_exists {
                        tx.execute(
                            "INSERT INTO notes (id, item_id, body, created_at, updated_at, hlc)
                             VALUES (?1,?2,?3,?4,?5,?6)
                             ON CONFLICT(id) DO UPDATE SET
                               item_id = excluded.item_id,
                               body = excluded.body,
                               created_at = excluded.created_at,
                               updated_at = excluded.updated_at,
                               hlc = excluded.hlc",
                            params![
                                note.id,
                                note.item_id,
                                note.body,
                                note.created_at,
                                note.updated_at,
                                entry.hlc
                            ],
                        )?;
                    } else {
                        applied = false;
                    }
                }
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                     VALUES (?1,?2,'notes',?3,?4,?5) ON CONFLICT(hlc) DO NOTHING",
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
                Ok(applied)
            }
            // Annotations / attachments (issue #33 remainder): same
            // shape as notes — own row HLC, whole-snapshot LWW,
            // tombstone deletes, trashed item preserved, missing
            // item recorded-but-skipped so re-push after the item
            // lands applies it. Older peers skip both entities via
            // the `_` arm.
            "annotations" => {
                let is_delete =
                    entry.op.get("op").and_then(serde_json::Value::as_str) == Some("delete");
                let cur: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT hlc FROM annotations WHERE id = ?1",
                        params![entry.entity_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                    return Ok(false);
                }
                if !is_delete {
                    let deleted_after: bool = self.conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM op_log
                         WHERE entity = 'annotations' AND entity_id = ?1 AND hlc > ?2
                           AND json_extract(op, '$.op') = 'delete')",
                        params![entry.entity_id, entry.hlc],
                        |r| r.get(0),
                    )?;
                    if deleted_after {
                        return Ok(false);
                    }
                }
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                let mut applied = true;
                if is_delete {
                    tx.execute(
                        "DELETE FROM annotations WHERE id = ?1",
                        params![entry.entity_id],
                    )?;
                } else {
                    let ann: Annotation =
                        serde_json::from_value(entry.op.clone()).map_err(DbError::OpEncode)?;
                    if ann.id != entry.entity_id {
                        return Ok(false);
                    }
                    let item_exists: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM items WHERE id = ?1)",
                        params![ann.item_id],
                        |r| r.get(0),
                    )?;
                    if item_exists {
                        // `chunk_id` is a local indexing rowid and
                        // never travels: a fresh row lands with NULL,
                        // an existing row keeps its local grounding.
                        tx.execute(
                            "INSERT INTO annotations
                                 (id, item_id, chunk_id, page, bbox, text, note, color,
                                  created_at, updated_at, hlc)
                             VALUES (?1,?2,NULL,?3,?4,?5,?6,?7,?8,?9,?10)
                             ON CONFLICT(id) DO UPDATE SET
                               item_id = excluded.item_id,
                               page = excluded.page,
                               bbox = excluded.bbox,
                               text = excluded.text,
                               note = excluded.note,
                               color = excluded.color,
                               created_at = excluded.created_at,
                               updated_at = excluded.updated_at,
                               hlc = excluded.hlc",
                            params![
                                ann.id,
                                ann.item_id,
                                ann.page,
                                ann.bbox,
                                ann.text,
                                ann.note,
                                ann.color,
                                ann.created_at,
                                ann.updated_at,
                                entry.hlc
                            ],
                        )?;
                    } else {
                        applied = false;
                    }
                }
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                     VALUES (?1,?2,'annotations',?3,?4,?5) ON CONFLICT(hlc) DO NOTHING",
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
                Ok(applied)
            }
            "attachments" => {
                let is_delete =
                    entry.op.get("op").and_then(serde_json::Value::as_str) == Some("delete");
                let cur: Option<String> = self
                    .conn
                    .query_row(
                        "SELECT hlc FROM attachments WHERE id = ?1",
                        params![entry.entity_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
                    return Ok(false);
                }
                if !is_delete {
                    let deleted_after: bool = self.conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM op_log
                         WHERE entity = 'attachments' AND entity_id = ?1 AND hlc > ?2
                           AND json_extract(op, '$.op') = 'delete')",
                        params![entry.entity_id, entry.hlc],
                        |r| r.get(0),
                    )?;
                    if deleted_after {
                        return Ok(false);
                    }
                }
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                let mut applied = true;
                if is_delete {
                    let row: Option<(String, Option<String>)> = tx
                        .query_row(
                            "SELECT item_id, blob_hash FROM attachments WHERE id = ?1",
                            params![entry.entity_id],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    tx.execute(
                        "DELETE FROM attachments WHERE id = ?1",
                        params![entry.entity_id],
                    )?;
                    if let Some((item_id, blob_hash)) = row {
                        Self::unlink_blob_if_unreferenced(&tx, &item_id, blob_hash.as_deref())?;
                    }
                    // The blob bytes/`blobs` row stay (append-only
                    // store; another item may share the hash).
                } else {
                    let att: Attachment =
                        serde_json::from_value(entry.op.clone()).map_err(DbError::OpEncode)?;
                    if att.id != entry.entity_id {
                        return Ok(false);
                    }
                    // A peer-supplied hash reaches filesystem paths
                    // and URLs later: only a well-formed digest may
                    // be stored. A malformed one skips the op, it
                    // never fails the batch.
                    if att.blob_hash.as_deref().is_some_and(|h| !is_blob_hash(h)) {
                        return Ok(false);
                    }
                    let item_exists: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM items WHERE id = ?1)",
                        params![att.item_id],
                        |r| r.get(0),
                    )?;
                    if item_exists {
                        if let Some(hash) = &att.blob_hash {
                            // Placeholder blob row: size/mime are
                            // known from the op, the bytes may not
                            // have arrived yet (not-downloaded). A
                            // real size never regresses to 0.
                            tx.execute(
                                "INSERT INTO blobs (hash, size, mime, created_at)
                                 VALUES (?1,?2,?3,?4)
                                 ON CONFLICT(hash) DO UPDATE SET
                                   size = MAX(blobs.size, excluded.size),
                                   mime = COALESCE(blobs.mime, excluded.mime)",
                                params![
                                    hash,
                                    att.blob_size.unwrap_or(0).max(0),
                                    att.mime,
                                    entry.ts
                                ],
                            )?;
                            tx.execute(
                                "INSERT INTO item_blobs (item_id, hash) VALUES (?1,?2)
                                 ON CONFLICT DO NOTHING",
                                params![att.item_id, hash],
                            )?;
                        }
                        tx.execute(
                            "INSERT INTO attachments (id, item_id, blob_hash, filename, hlc)
                             VALUES (?1,?2,?3,?4,?5)
                             ON CONFLICT(id) DO UPDATE SET
                               item_id = excluded.item_id,
                               blob_hash = excluded.blob_hash,
                               filename = excluded.filename,
                               hlc = excluded.hlc",
                            params![att.id, att.item_id, att.blob_hash, att.filename, entry.hlc],
                        )?;
                    } else {
                        applied = false;
                    }
                }
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                     VALUES (?1,?2,'attachments',?3,?4,?5) ON CONFLICT(hlc) DO NOTHING",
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
                Ok(applied)
            }
            _ => Ok(false),
        }
    }

    /// Replay a trash state op (`delete` / `restore` / `purge`) with the
    /// same LWW rule as upserts: it applies only when its HLC beats the
    /// row's last-writer HLC. Relations/chunks are preserved on delete
    /// exactly as locally, so a peer that receives delete-then-restore
    /// converges with the paper intact. A state op for an unknown id
    /// still records the op (the purge tombstone guard in
    /// [`Self::replay_op`] relies on it).
    fn replay_item_state_op(&mut self, kind: &str, entry: &OpLogEntry) -> Result<bool, DbError> {
        let id = &entry.entity_id;
        let cur: Option<String> = self
            .conn
            .query_row("SELECT hlc FROM items WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        if cur.as_deref().is_some_and(|h| entry.hlc.as_str() <= h) {
            return Ok(false);
        }
        // `at` is the originating wall-clock stamp; older delete ops have
        // none, so fall back to the op's physical timestamp.
        let at = entry
            .op
            .get("at")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(entry.ts);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        match kind {
            // The items_au_trash / items_au_restore triggers maintain
            // items_fts; a missing row updates nothing.
            "delete" => {
                tx.execute(
                    "UPDATE items SET deleted = 1, updated_at = ?1, hlc = ?2 WHERE id = ?3",
                    params![at, entry.hlc, id],
                )?;
            }
            "restore" => {
                tx.execute(
                    "UPDATE items SET deleted = 0, updated_at = ?1, hlc = ?2 WHERE id = ?3",
                    params![at, entry.hlc, id],
                )?;
            }
            // Purge wins over whatever state the row is in locally: LWW
            // already decided this op is the newest word on the item.
            _ => Self::purge_item_rows(&tx, self.vec_enabled, id)?,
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

    /// Whether `chunks_vec` KNN search is available in this process.
    pub fn vec_enabled(&self) -> bool {
        self.vec_enabled
    }

    /// Store one text chunk; returns its `chunk_id` (== FTS rowid).
    pub fn insert_chunk(
        &mut self,
        item_id: &str,
        idx: i64,
        text: &str,
        bbox_json: &str,
    ) -> Result<i64, DbError> {
        self.conn.execute(
            "INSERT INTO chunks (item_id, idx, text, bbox) VALUES (?1,?2,?3,?4)",
            params![item_id, idx, text, bbox_json],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Store a chunk AND its embedding in ONE transaction.
    ///
    /// Writing the text row and the vector row separately can leave a chunk
    /// with text but no embedding (or the reverse) if the process dies
    /// between the two statements — that chunk then silently drops out of
    /// one leg of the hybrid search. Here both rows commit or neither does.
    pub fn upsert_chunk_with_vec(
        &mut self,
        item_id: &str,
        idx: i64,
        text: &str,
        bbox_json: &str,
        embedding: &[i8; 384],
    ) -> Result<i64, DbError> {
        if !self.vec_enabled {
            return Err(DbError::VecUnavailable);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO chunks (item_id, idx, text, bbox) VALUES (?1,?2,?3,?4)",
            params![item_id, idx, text, bbox_json],
        )?;
        let chunk_id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO chunks_vec (chunk_id, embedding) VALUES (?1, vec_int8(?2))",
            params![chunk_id, int8_to_match(embedding)],
        )?;
        tx.commit()?;
        Ok(chunk_id)
    }

    /// Full chunk record `(item_id, idx, text)`, or `None`.
    pub fn get_chunk(&self, chunk_id: i64) -> Result<Option<(String, i64, String)>, DbError> {
        Ok(self
            .conn
            .query_row(
                "SELECT item_id, idx, text FROM chunks WHERE chunk_id = ?1",
                params![chunk_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?)
    }

    /// Every chunk stored for one item, oldest chunk first.
    pub fn list_item_chunks(
        &self,
        item_id: &str,
    ) -> Result<Vec<scholara_models::ItemChunk>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT chunk_id, idx, text, bbox, page, attachment_id FROM chunks \
             WHERE item_id = ?1 ORDER BY idx, chunk_id",
        )?;
        let rows = stmt.query_map(params![item_id], |r| {
            Ok(scholara_models::ItemChunk {
                chunk_id: r.get(0)?,
                idx: r.get(1)?,
                text: r.get(2)?,
                bbox: r.get(3)?,
                page: r.get(4)?,
                attachment_id: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Replace every chunk indexed from one attachment, atomically:
    /// old chunk rows (and their vectors) go, new ones land, in one
    /// transaction — a re-index can never leave a half-old index.
    /// `chunks` is `(idx, text, bbox_json, page, embedding)`.
    pub fn replace_attachment_chunks(
        &mut self,
        item_id: &str,
        attachment_id: &str,
        chunks: &[ChunkRow],
    ) -> Result<usize, DbError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if self.vec_enabled {
            tx.execute(
                "DELETE FROM chunks_vec WHERE chunk_id IN
                 (SELECT chunk_id FROM chunks WHERE attachment_id = ?1)",
                params![attachment_id],
            )?;
        }
        tx.execute(
            "DELETE FROM chunks WHERE attachment_id = ?1",
            params![attachment_id],
        )?;
        for (idx, text, bbox, page, embedding) in chunks {
            tx.execute(
                "INSERT INTO chunks (item_id, idx, text, bbox, page, attachment_id)
                 VALUES (?1,?2,?3,?4,?5,?6)",
                params![item_id, idx, text, bbox, page, attachment_id],
            )?;
            if self.vec_enabled
                && let Some(embedding) = embedding
            {
                let chunk_id = tx.last_insert_rowid();
                tx.execute(
                    "INSERT INTO chunks_vec (chunk_id, embedding) VALUES (?1, vec_int8(?2))",
                    params![chunk_id, int8_to_match(embedding)],
                )?;
            }
        }
        tx.commit()?;
        Ok(chunks.len())
    }

    /// Every attachment with a blob, for indexing backfill.
    pub fn list_all_attachments(&self) -> Result<Vec<Attachment>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT a.id, a.item_id, a.blob_hash, a.filename, b.size, b.mime
             FROM attachments a
             JOIN items i ON i.id = a.item_id AND i.deleted = 0
             LEFT JOIN blobs b ON b.hash = a.blob_hash
             WHERE a.blob_hash IS NOT NULL ORDER BY a.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Attachment {
                id: r.get(0)?,
                item_id: r.get(1)?,
                blob_hash: r.get(2)?,
                filename: r.get(3)?,
                blob_size: r.get(4)?,
                mime: r.get(5)?,
                downloaded: false,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The blob-store root for a library file: `<library dir>/blobs`.
    ///
    /// The daemon, the desktop app and backup/restore must all agree on
    /// this location, so the rule lives here exactly once.
    #[must_use]
    pub fn storage_root_for(db_path: &Path) -> PathBuf {
        db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join("blobs")
    }

    /// Write a consistent copy of the whole database to `dest` with
    /// `VACUUM INTO`.
    ///
    /// This is the backup primitive: SQLite produces a transactionally
    /// consistent snapshot (WAL contents included, no `-wal` sidecar to
    /// lose) even while the single writer keeps working, and it works
    /// from a read-only connection. `dest` must not already exist.
    pub fn vacuum_into(&self, dest: &Path) -> Result<(), DbError> {
        if dest.exists() {
            return Err(DbError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("{} already exists", dest.display()),
            )));
        }
        if let Some(parent) = dest.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        // `open_ro` sets `query_only`, which refuses VACUUM even though
        // it writes only to the destination file. Lift it for this one
        // statement and put it back: the connection itself stays
        // SQLITE_OPEN_READ_ONLY, so the source cannot be written.
        let query_only: i64 = self
            .conn
            .pragma_query_value(None, "query_only", |r| r.get(0))
            .unwrap_or(0);
        if query_only != 0 {
            self.conn.pragma_update(None, "query_only", "OFF")?;
        }
        let result = self
            .conn
            .execute("VACUUM INTO ?1", params![dest.to_string_lossy().as_ref()]);
        if query_only != 0 {
            let _ = self.conn.pragma_update(None, "query_only", "ON");
        }
        result?;
        Ok(())
    }

    /// Every blob hash an attachment references — including attachments
    /// of trashed papers, whose files a backup must keep so a restore
    /// can still bring them back. Sorted, deduplicated, well-formed
    /// hashes only.
    pub fn referenced_blob_hashes(&self) -> Result<Vec<String>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT blob_hash FROM attachments
             WHERE blob_hash IS NOT NULL ORDER BY blob_hash",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut hashes = Vec::new();
        for hash in rows {
            let hash = hash?;
            if is_blob_hash(&hash) {
                hashes.push(hash);
            }
        }
        Ok(hashes)
    }

    /// `PRAGMA quick_check`: true when SQLite finds no corruption.
    /// Restore validates a backup's database with this before it is
    /// allowed anywhere near the live library file.
    pub fn quick_check_ok(&self) -> Result<bool, DbError> {
        let verdict: String = self
            .conn
            .query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        Ok(verdict == "ok")
    }

    /// How many chunks are indexed from one attachment (0 = not indexed).
    pub fn attachment_chunk_count(&self, attachment_id: &str) -> Result<i64, DbError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM chunks WHERE attachment_id = ?1",
            params![attachment_id],
            |r| r.get(0),
        )?)
    }

    /// Full-text hits for already-ranked `(chunk_id, score)` pairs, in
    /// the ranked order, with a snippet windowed around the query terms.
    pub fn chunk_hits(
        &self,
        ranked: &[(i64, f64)],
        query: &str,
    ) -> Result<Vec<FullTextHit>, DbError> {
        let mut out = Vec::new();
        for (chunk_id, score) in ranked {
            let row = self
                .conn
                .query_row(
                    "SELECT c.item_id, i.title, c.page, c.bbox, c.text
                     FROM chunks c JOIN items i ON i.id = c.item_id AND i.deleted = 0
                     WHERE c.chunk_id = ?1",
                    params![chunk_id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, Option<i32>>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()?;
            if let Some((item_id, title, page, bbox, text)) = row {
                out.push(FullTextHit {
                    item_id,
                    title,
                    chunk_id: *chunk_id,
                    page,
                    bbox,
                    snippet: snippet_around(&text, query),
                    score: *score,
                });
            }
        }
        Ok(out)
    }

    /// BM25 chunk search over `chunks_fts`; `(chunk_id, rank)` best first.
    ///
    /// Chunks survive in the trash (so restore is exact), so the search
    /// joins back to the owning item and only live papers match.
    pub fn fts_chunks(&self, query: &str, limit: usize) -> Result<Vec<(i64, f32)>, DbError> {
        let Some(mq) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            "SELECT chunks_fts.rowid, chunks_fts.rank FROM chunks_fts
             JOIN chunks c ON c.chunk_id = chunks_fts.rowid
             JOIN items i ON i.id = c.item_id AND i.deleted = 0
             WHERE chunks_fts MATCH ?1 ORDER BY chunks_fts.rank LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![mq, limit.clamp(1, 5000) as i64], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Store an int8 embedding for a chunk (replace). Requires vec support.
    /// vec0 has no UPSERT, so this is DELETE + INSERT (single writer: atomic).
    pub fn upsert_chunk_vec(
        &mut self,
        chunk_id: i64,
        embedding: &[i8; 384],
    ) -> Result<(), DbError> {
        if !self.vec_enabled {
            return Err(DbError::VecUnavailable);
        }
        self.conn.execute(
            "DELETE FROM chunks_vec WHERE chunk_id = ?1",
            params![chunk_id],
        )?;
        self.conn.execute(
            "INSERT INTO chunks_vec (chunk_id, embedding) VALUES (?1, vec_int8(?2))",
            params![chunk_id, int8_to_match(embedding)],
        )?;
        Ok(())
    }

    /// KNN over `chunks_vec`; `(chunk_id, distance)` nearest first.
    ///
    /// Embeddings survive in the trash (so restore is exact), so hits
    /// belonging to trashed items are filtered out. vec0 cannot join, so
    /// when trashed hits crowd the first page the fetch widens until `k`
    /// live hits are found or the index is exhausted.
    pub fn knn_chunks(&self, embedding: &[i8; 384], k: usize) -> Result<Vec<(i64, f32)>, DbError> {
        if !self.vec_enabled {
            return Err(DbError::VecUnavailable);
        }
        let k = k.clamp(1, 500);
        let needle = int8_to_match(embedding);
        let mut fetch = k;
        loop {
            let mut stmt = self.conn.prepare(
                "SELECT chunk_id, distance FROM chunks_vec WHERE embedding MATCH vec_int8(?1) ORDER BY distance LIMIT ?2",
            )?;
            let rows = stmt
                .query_map(params![needle, fetch as i64], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, f32>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            drop(stmt);
            if rows.is_empty() {
                return Ok(rows);
            }
            // Which of these chunks belong to live items? One query.
            let placeholders = rows
                .iter()
                .enumerate()
                .map(|(n, _)| format!("?{}", n + 1))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT c.chunk_id FROM chunks c
                 JOIN items i ON i.id = c.item_id AND i.deleted = 0
                 WHERE c.chunk_id IN ({placeholders})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let ids: Vec<&dyn rusqlite::ToSql> = rows
                .iter()
                .map(|(chunk_id, _)| chunk_id as &dyn rusqlite::ToSql)
                .collect();
            let live: std::collections::HashSet<i64> = stmt
                .query_map(ids.as_slice(), |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            drop(stmt);
            let exhausted = rows.len() < fetch;
            let mut hits: Vec<(i64, f32)> = rows
                .into_iter()
                .filter(|(chunk_id, _)| live.contains(chunk_id))
                .collect();
            if hits.len() >= k || exhausted {
                hits.truncate(k);
                return Ok(hits);
            }
            fetch = fetch.saturating_mul(4);
        }
    }

    /// Star or unstar an item, appending an `item_favorites` op in
    /// the same transaction so the star syncs (issue #33). Conflict
    /// rule: last writer wins by HLC against `favorite_hlc` only.
    /// A missing id is a silent no-op (`None`, no op) — the historical
    /// behaviour for a stale UI row; a trashed item still takes it.
    pub fn set_favorite(
        &mut self,
        id: &str,
        favorite: bool,
    ) -> Result<Option<OpLogEntry>, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let op = serde_json::json!({"op": "set", "favorite": favorite});
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE items SET is_favorite = ?2, favorite_hlc = ?3 WHERE id = ?1",
            params![id, i64::from(favorite), hlc],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'item_favorites',?3,?4,?5)",
            params![hlc, self.node_id, id, op.to_string(), ms],
        )?;
        tx.commit()?;
        Ok(Some(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "item_favorites".to_owned(),
            entity_id: id.to_owned(),
            op,
            ts: ms,
        }))
    }

    /// True when the item is starred.
    pub fn is_favorite(&self, id: &str) -> Result<bool, DbError> {
        let v: Option<i64> = self
            .conn
            .query_row(
                "SELECT is_favorite FROM items WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.unwrap_or(0) != 0)
    }

    /// All collections, ordered by name. Used by the desktop app's sidebar
    /// tree (the counts themselves come from [`Self::sidebar_counts`]).
    pub fn list_collections(&self) -> Result<Vec<Collection>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, parent_id FROM collections ORDER BY name COLLATE NOCASE, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Collection {
                id: r.get(0)?,
                name: r.get(1)?,
                parent_id: r.get(2)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Merge `drop_id` into `keep_id`: the kept record gains every field
    /// it was missing, the union of tags/collections, and the dropped
    /// record's notes, annotations and attachments; the dropped record
    /// is then trashed (restorable, so a mistaken merge is undoable).
    ///
    /// The merged item and the trash both enter the op log, so group
    /// sync sees the merge. Moved notes and a gained favourite emit
    /// their own ops too (issue #33), as do moved annotations and
    /// attachments (a dropped duplicate attachment emits its
    /// tombstone). The kept
    /// record's reading state wins; the dropped record's is lost
    /// with its trash op.
    pub fn merge_items(
        &mut self,
        keep_id: &str,
        drop_id: &str,
        now_millis: i64,
    ) -> Result<Item, DbError> {
        if keep_id == drop_id {
            return Err(DbError::ItemNotFound(
                "cannot merge an item into itself".into(),
            ));
        }
        let keep = self
            .get_item(keep_id)?
            .filter(|i| !i.deleted)
            .ok_or_else(|| DbError::ItemNotFound(keep_id.to_owned()))?;
        let drop = self
            .get_item(drop_id)?
            .filter(|i| !i.deleted)
            .ok_or_else(|| DbError::ItemNotFound(drop_id.to_owned()))?;
        let mut merged = keep;
        macro_rules! fill {
            ($field:ident) => {
                if merged.$field.is_none() {
                    merged.$field = drop.$field.clone();
                }
            };
        }
        fill!(year);
        fill!(date);
        fill!(doi);
        fill!(url);
        fill!(abstract_text);
        fill!(container_title);
        fill!(volume);
        fill!(issue);
        fill!(pages);
        fill!(publisher);
        fill!(isbn);
        fill!(issn);
        fill!(edition);
        fill!(arxiv_id);
        fill!(pmid);
        if merged.creators.is_empty() {
            merged.creators = drop.creators.clone();
        }
        for tag in &drop.tags {
            if !merged.tags.contains(tag) {
                merged.tags.push(tag.clone());
            }
        }
        for col in &drop.collections {
            if !merged.collections.contains(col) {
                merged.collections.push(col.clone());
            }
        }
        // State that must move with its own sync op: the dropped
        // record's notes, and whether the merge stars the kept one.
        let moved_notes = self.list_notes(drop_id)?;
        let moved_annotations = self.list_annotations(drop_id)?;
        let drop_attachments = self.list_attachments(drop_id)?;
        let keep_hashes: std::collections::HashSet<Option<String>> = self
            .list_attachments(keep_id)?
            .into_iter()
            .map(|a| a.blob_hash)
            .collect();
        let keep_was_favorite = self.is_favorite(keep_id)?;
        let merged_favorite = keep_was_favorite || self.is_favorite(drop_id)?;
        merged.updated_at = now_millis;
        self.insert_item(&merged)?;
        if merged_favorite && !keep_was_favorite {
            self.set_favorite(keep_id, true)?;
        }
        // Move the dropped record's children across. Attachments whose
        // blob the kept record already has are dropped, not duplicated.
        self.conn.execute(
            "UPDATE notes SET item_id = ?1 WHERE item_id = ?2",
            params![keep_id, drop_id],
        )?;
        self.conn.execute(
            "UPDATE annotations SET item_id = ?1 WHERE item_id = ?2",
            params![keep_id, drop_id],
        )?;
        self.conn.execute(
            "DELETE FROM attachments WHERE item_id = ?2 AND blob_hash IN
                (SELECT blob_hash FROM attachments WHERE item_id = ?1)",
            params![keep_id, drop_id],
        )?;
        self.conn.execute(
            "UPDATE attachments SET item_id = ?1 WHERE item_id = ?2",
            params![keep_id, drop_id],
        )?;
        self.conn.execute(
            "INSERT OR IGNORE INTO item_blobs (item_id, hash)
             SELECT ?1, hash FROM item_blobs WHERE item_id = ?2",
            params![keep_id, drop_id],
        )?;
        // Rewire relations from the dropped record to the kept one.
        let related: Vec<String> = {
            let mut stmt = self.conn.prepare(
                "SELECT CASE WHEN item_a = ?1 THEN item_b ELSE item_a END FROM item_relations WHERE deleted = 0 AND (item_a = ?1 OR item_b = ?1)",
            )?;
            let rows = stmt.query_map(params![drop_id], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for other in related {
            if other != keep_id {
                let _ = self.link_items(keep_id, &other, now_millis);
            }
        }
        self.conn.execute(
            "UPDATE item_relations SET deleted = 1 WHERE item_a = ?1 OR item_b = ?1",
            params![drop_id],
        )?;
        // Re-emit each moved note under the kept record so peers
        // converge on the move (the SQL above already moved them
        // locally; the upsert stamps a fresh HLC and op).
        for note in &moved_notes {
            let mut moved = note.clone();
            moved.item_id = keep_id.to_owned();
            self.upsert_note(&moved)?;
        }
        // Same for moved annotations (chunk grounding stays local).
        for ann in &moved_annotations {
            let mut moved = ann.clone();
            moved.item_id = keep_id.to_owned();
            self.upsert_annotation(&moved)?;
        }
        // Attachments: moved ones re-emit under the kept record;
        // ones dropped as duplicates of a blob the kept record
        // already has emit their tombstone, so peers drop them too
        // instead of resurrecting them under the trashed record.
        for att in &drop_attachments {
            if att.blob_hash.is_some() && keep_hashes.contains(&att.blob_hash) {
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                Self::emit_attachment_delete(
                    &tx,
                    &self.hlc,
                    &self.node_id,
                    &att.id,
                    drop_id,
                    att.blob_hash.as_deref(),
                )?;
                tx.commit()?;
            } else {
                let mut moved = att.clone();
                moved.item_id = keep_id.to_owned();
                let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute(
                    "UPDATE attachments SET hlc = ?2 WHERE id = ?1",
                    params![moved.id, hlc],
                )?;
                tx.execute(
                    "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                     VALUES (?1,?2,'attachments',?3,?4,?5)",
                    params![
                        hlc,
                        self.node_id,
                        moved.id,
                        serde_json::to_string(&moved)?,
                        ms
                    ],
                )?;
                tx.commit()?;
            }
        }
        self.delete_item(drop_id, now_millis)?;
        Ok(merged)
    }

    /// Groups of records that look like the same paper.
    ///
    /// Zotero calls this its "duplicate items" view. Two records are
    /// duplicates when they carry the same DOI; when they have no DOI, they
    /// are duplicates when their titles are the same once case, punctuation
    /// and spacing are ignored.
    ///
    /// The DOI wins: a pair that shares a DOI is reported once, as a DOI
    /// group, and never again as a title group.
    ///
    /// Only the identifying columns are read for the whole library; the
    /// full list rows are fetched afterwards for the records that actually
    /// turned out to be duplicates, so the scan stays cheap.
    pub fn find_duplicates(&self) -> Result<Vec<DuplicateGroup>, DbError> {
        // One cheap pass over the live records: what could they be grouped
        // by? Titles and DOIs are all that is needed to find the groups.
        let mut stmt = self
            .conn
            .prepare("SELECT id, title, doi, isbn FROM items WHERE deleted = 0 ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?;

        let mut by_doi: Vec<(String, Vec<String>)> = Vec::new();
        let mut by_isbn: Vec<(String, Vec<String>)> = Vec::new();
        let mut isbn_index: Vec<(String, usize)> = Vec::new();
        let mut by_title: Vec<(String, Vec<String>)> = Vec::new();
        let mut doi_index: Vec<(String, usize)> = Vec::new();
        let mut title_index: Vec<(String, usize)> = Vec::new();
        // The records that already belong to a DOI group must not be
        // reported a second time as a title group.
        let mut in_doi_group: Vec<String> = Vec::new();

        for row in rows {
            let (id, title, doi, isbn) = row?;
            if let Some(doi) = doi.as_deref().map(normalise_doi)
                && !doi.is_empty()
            {
                match doi_index.iter().find(|(key, _)| key == &doi) {
                    Some(&(_, at)) => by_doi[at].1.push(id.clone()),
                    None => {
                        doi_index.push((doi.clone(), by_doi.len()));
                        by_doi.push((doi, vec![id.clone()]));
                    }
                }
                in_doi_group.push(id);
                continue;
            }
            if let Some(isbn) = isbn.as_deref().map(normalise_isbn)
                && !isbn.is_empty()
            {
                match isbn_index.iter().find(|(key, _)| key == &isbn) {
                    Some(&(_, at)) => by_isbn[at].1.push(id.clone()),
                    None => {
                        isbn_index.push((isbn.clone(), by_isbn.len()));
                        by_isbn.push((isbn, vec![id.clone()]));
                    }
                }
                in_doi_group.push(id);
                continue;
            }
            let key = normalise_title(&title);
            if key.is_empty() {
                continue;
            }
            match title_index.iter().find(|(other, _)| other == &key) {
                Some(&(_, at)) => by_title[at].1.push(id),
                None => {
                    title_index.push((key.clone(), by_title.len()));
                    by_title.push((key, vec![id]));
                }
            }
        }

        let mut groups: Vec<DuplicateGroup> = Vec::new();
        for (key, ids) in by_doi {
            if ids.len() < 2 {
                continue;
            }
            groups.push(DuplicateGroup {
                key,
                matched_on: DuplicateMatch::Doi,
                items: self.item_summaries_by_ids(&ids)?,
            });
        }
        for (key, ids) in by_isbn {
            if ids.len() < 2 {
                continue;
            }
            groups.push(DuplicateGroup {
                key,
                matched_on: DuplicateMatch::Isbn,
                items: self.item_summaries_by_ids(&ids)?,
            });
        }
        for (key, ids) in by_title {
            if ids.len() < 2 {
                continue;
            }
            // Skip the records a DOI group already reported.
            let ids: Vec<String> = ids
                .into_iter()
                .filter(|id| !in_doi_group.contains(id))
                .collect();
            if ids.len() < 2 {
                continue;
            }
            groups.push(DuplicateGroup {
                key,
                matched_on: DuplicateMatch::Title,
                items: self.item_summaries_by_ids(&ids)?,
            });
        }
        Ok(groups)
    }

    /// The live record that already represents `item`, if any: matched by
    /// DOI, then ISBN, then arXiv id, then PMID, then normalised title.
    /// Returns `(existing_id, existing_title, matched_on)`. The magic-wand
    /// add uses this so pasting the same identifier twice never creates a
    /// second copy.
    pub fn find_existing_duplicate(
        &self,
        item: &Item,
    ) -> Result<Option<(String, String, &'static str)>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, doi, isbn, arxiv_id, pmid FROM items
             WHERE deleted = 0 AND id != ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![item.id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        let want_doi = item.doi.as_deref().map(normalise_doi);
        let want_isbn = item.isbn.as_deref().map(normalise_isbn);
        let want_title = normalise_title(&item.title);
        let mut title_hit: Option<(String, String, &'static str)> = None;
        for row in rows {
            let (id, title, doi, isbn, arxiv_id, pmid) = row?;
            if let (Some(want), Some(have)) = (&want_doi, &doi)
                && !want.is_empty()
                && &normalise_doi(have) == want
            {
                return Ok(Some((id, title, "doi")));
            }
            if let (Some(want), Some(have)) = (&want_isbn, &isbn)
                && !want.is_empty()
                && &normalise_isbn(have) == want
            {
                return Ok(Some((id, title, "isbn")));
            }
            if let (Some(want), Some(have)) = (&item.arxiv_id, &arxiv_id)
                && want == have
            {
                return Ok(Some((id, title, "arxiv")));
            }
            if let (Some(want), Some(have)) = (&item.pmid, &pmid)
                && want == have
            {
                return Ok(Some((id, title, "pmid")));
            }
            if title_hit.is_none()
                && !want_title.is_empty()
                && normalise_title(&title) == want_title
            {
                title_hit = Some((id, title, "title"));
            }
        }
        Ok(title_hit)
    }

    /// The list rows of the given records, in the order the ids came in.
    fn item_summaries_by_ids(&self, ids: &[String]) -> Result<Vec<ItemSummary>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = ids
            .iter()
            .enumerate()
            .map(|(n, _)| format!("?{}", n + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT i.id, i.item_type, i.title, i.year,
                    COALESCE(GROUP_CONCAT(c.family_name || ', ' || c.given_name, '; ' ORDER BY ic.position), '') AS creators,
                    i.is_favorite,
                    COALESCE((SELECT GROUP_CONCAT(t.tag, char(31)) FROM item_tags t WHERE t.item_id = i.id), '') AS tags,
                    i.updated_at, i.container_title, i.reading_status, i.priority, i.retracted
             FROM items i
             LEFT JOIN item_creators ic ON ic.item_id = i.id
             LEFT JOIN creators c ON c.id = ic.creator_id
             WHERE i.deleted = 0 AND i.id IN ({placeholders})
             GROUP BY i.id, i.item_type, i.title, i.year, i.is_favorite, i.updated_at, i.container_title, i.reading_status, i.priority, i.retracted"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::ToSql> =
            ids.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
        let rows = stmt.query_map(params.as_slice(), |r| {
            let type_str: String = r.get(1)?;
            Ok(ItemSummary {
                id: r.get(0)?,
                item_type: type_str.parse().expect("ItemType parse is infallible"),
                title: r.get(2)?,
                year: r.get(3)?,
                creators: r.get(4)?,
                is_favorite: r.get::<_, i64>(5)? != 0,
                tags: r
                    .get::<_, String>(6)?
                    .split('\u{1f}')
                    .filter(|t| !t.is_empty())
                    .map(str::to_string)
                    .collect(),
                updated_at: r.get(7)?,
                container_title: r.get(8)?,
                reading_status: r.get(9)?,
                priority: r.get(10)?,
                retracted: r.get::<_, i64>(11)? != 0,
            })
        })?;
        let mut found: Vec<ItemSummary> = Vec::new();
        for row in rows {
            found.push(row?);
        }
        // Keep the order the caller asked for (oldest record first).
        found.sort_by_key(|item| {
            ids.iter()
                .position(|id| id == &item.id)
                .unwrap_or(usize::MAX)
        });
        Ok(found)
    }

    fn relation_pair(a: &str, b: &str) -> (String, String) {
        if a < b {
            (a.to_owned(), b.to_owned())
        } else {
            (b.to_owned(), a.to_owned())
        }
    }

    /// Link two papers as related (bidirectional, synced).
    pub fn link_items(&mut self, a: &str, b: &str, now_millis: i64) -> Result<OpLogEntry, DbError> {
        if a == b {
            return Err(DbError::ItemNotFound(
                "a paper cannot be related to itself".into(),
            ));
        }
        for id in [a, b] {
            let live: Option<i64> = self
                .conn
                .query_row(
                    "SELECT deleted FROM items WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )
                .optional()?;
            match live {
                None => return Err(DbError::ItemNotFound(id.to_owned())),
                Some(1) => return Err(DbError::ItemNotFound(format!("{id} is in the trash"))),
                _ => {}
            }
        }
        let (item_a, item_b) = Self::relation_pair(a, b);
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let op = serde_json::json!({"op": "link", "a": item_a, "b": item_b, "at": now_millis});
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO item_relations (item_a, item_b, created_at, hlc, deleted) VALUES (?1,?2,?3,?4,0)
             ON CONFLICT(item_a, item_b) DO UPDATE SET deleted = 0, hlc = excluded.hlc",
            params![item_a, item_b, now_millis, hlc],
        )?;
        let entity_id = format!("{item_a}|{item_b}");
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'item_relations',?3,?4,?5)",
            params![hlc, self.node_id, entity_id, op.to_string(), ms],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "item_relations".into(),
            entity_id,
            op,
            ts: ms,
        })
    }

    /// Remove a related-items link (synced tombstone).
    pub fn unlink_items(
        &mut self,
        a: &str,
        b: &str,
        now_millis: i64,
    ) -> Result<OpLogEntry, DbError> {
        let (item_a, item_b) = Self::relation_pair(a, b);
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let op = serde_json::json!({"op": "unlink", "a": item_a, "b": item_b, "at": now_millis});
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO item_relations (item_a, item_b, created_at, hlc, deleted) VALUES (?1,?2,?3,?4,1)
             ON CONFLICT(item_a, item_b) DO UPDATE SET deleted = 1, hlc = excluded.hlc",
            params![item_a, item_b, now_millis, hlc],
        )?;
        let entity_id = format!("{item_a}|{item_b}");
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts) VALUES (?1,?2,'item_relations',?3,?4,?5)",
            params![hlc, self.node_id, entity_id, op.to_string(), ms],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "item_relations".into(),
            entity_id,
            op,
            ts: ms,
        })
    }

    /// Live papers related to `id`, title order.
    pub fn list_related(&self, id: &str) -> Result<Vec<ItemSummary>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT CASE WHEN item_a = ?1 THEN item_b ELSE item_a END FROM item_relations WHERE deleted = 0 AND (item_a = ?1 OR item_b = ?1)",
        )?;
        let rows = stmt.query_map(params![id], |r| r.get::<_, String>(0))?;
        let ids = rows.collect::<Result<Vec<_>, _>>()?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut summaries = self.item_summaries_by_ids(&ids)?;
        summaries.sort_by(|x, y| {
            x.title
                .to_ascii_lowercase()
                .cmp(&y.title.to_ascii_lowercase())
        });
        Ok(summaries)
    }

    /// Add/replace a local feed subscription.
    pub fn upsert_feed(&mut self, feed: &Feed) -> Result<Feed, DbError> {
        self.conn.execute(
            "INSERT INTO feeds (id, name, url, collection_id, created_at, last_refreshed_at, last_error)
             VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(url) DO UPDATE SET name=excluded.name, collection_id=excluded.collection_id",
            params![feed.id, feed.name, feed.url, feed.collection_id, feed.created_at, feed.last_refreshed_at, feed.last_error],
        )?;
        self.get_feed_by_url(&feed.url)?
            .ok_or_else(|| DbError::ItemNotFound(feed.url.clone()))
    }
    pub fn get_feed(&self, id: &str) -> Result<Option<Feed>, DbError> {
        Ok(self.conn.query_row(
            "SELECT id, name, url, collection_id, created_at, last_refreshed_at, last_error FROM feeds WHERE id = ?1",
            params![id], |r| Ok(Feed { id: r.get(0)?, name: r.get(1)?, url: r.get(2)?, collection_id: r.get(3)?, created_at: r.get(4)?, last_refreshed_at: r.get(5)?, last_error: r.get(6)? }),
        ).optional()?)
    }
    pub fn get_feed_by_url(&self, url: &str) -> Result<Option<Feed>, DbError> {
        Ok(self.conn.query_row(
            "SELECT id, name, url, collection_id, created_at, last_refreshed_at, last_error FROM feeds WHERE url = ?1",
            params![url], |r| Ok(Feed { id: r.get(0)?, name: r.get(1)?, url: r.get(2)?, collection_id: r.get(3)?, created_at: r.get(4)?, last_refreshed_at: r.get(5)?, last_error: r.get(6)? }),
        ).optional()?)
    }
    pub fn list_feeds(&self) -> Result<Vec<Feed>, DbError> {
        let mut stmt = self.conn.prepare("SELECT id, name, url, collection_id, created_at, last_refreshed_at, last_error FROM feeds ORDER BY name COLLATE NOCASE, id")?;
        let rows = stmt.query_map([], |r| {
            Ok(Feed {
                id: r.get(0)?,
                name: r.get(1)?,
                url: r.get(2)?,
                collection_id: r.get(3)?,
                created_at: r.get(4)?,
                last_refreshed_at: r.get(5)?,
                last_error: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
    pub fn delete_feed(&mut self, id: &str) -> Result<bool, DbError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM feed_entries WHERE feed_id = ?1", params![id])?;
        let changed = tx.execute("DELETE FROM feeds WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(changed > 0)
    }
    pub fn feed_entry_seen(&self, feed_id: &str, entry_key: &str) -> Result<bool, DbError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM feed_entries WHERE feed_id=?1 AND entry_key=?2)",
            params![feed_id, entry_key],
            |r| r.get(0),
        )?)
    }
    pub fn mark_feed_entry(
        &mut self,
        feed_id: &str,
        entry_key: &str,
        item_id: Option<&str>,
        seen_at: i64,
    ) -> Result<(), DbError> {
        self.conn.execute("INSERT OR IGNORE INTO feed_entries (feed_id, entry_key, item_id, seen_at) VALUES (?1,?2,?3,?4)", params![feed_id, entry_key, item_id, seen_at])?;
        Ok(())
    }
    pub fn set_feed_refresh_state(
        &mut self,
        id: &str,
        at: i64,
        error: Option<&str>,
    ) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE feeds SET last_refreshed_at=?2, last_error=?3 WHERE id=?1",
            params![id, at, error],
        )?;
        Ok(())
    }
    /// File an existing item into a collection without clobbering it.
    pub fn add_item_to_collection(
        &mut self,
        item_id: &str,
        collection_id: &str,
        now_millis: i64,
    ) -> Result<(), DbError> {
        let Some(mut item) = self.get_item(item_id)? else {
            return Err(DbError::ItemNotFound(item_id.to_owned()));
        };
        if !item.collections.iter().any(|c| c == collection_id) {
            item.collections.push(collection_id.to_owned());
            item.updated_at = now_millis;
            self.insert_item(&item)?;
        }
        Ok(())
    }

    // ------------------------------------------------------ saved searches

    /// Insert or replace a saved search, appending its op-log row in the
    /// same transaction so it travels through group sync like collections.
    pub fn upsert_saved_search(
        &mut self,
        search: &SavedSearch,
        now_millis: i64,
    ) -> Result<OpLogEntry, DbError> {
        search
            .validate()
            .map_err(|e| DbError::ItemNotFound(e.to_string()))?;
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let op_json = serde_json::to_string(search)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO saved_searches (id, name, definition, created_at, updated_at, hlc)
             VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name,
               definition=excluded.definition, updated_at=excluded.updated_at,
               hlc=excluded.hlc",
            params![
                search.id,
                search.name,
                op_json,
                search.created_at,
                now_millis,
                hlc
            ],
        )?;
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'saved_searches',?3,?4,?5)",
            params![hlc, self.node_id, search.id, op_json, ms],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "saved_searches".to_owned(),
            entity_id: search.id.clone(),
            op: serde_json::from_str(&op_json)?,
            ts: ms,
        })
    }

    /// Delete a saved search; the delete op syncs, and its tombstone in
    /// the op log stops an older upsert resurrecting it on replay.
    pub fn delete_saved_search(
        &mut self,
        id: &str,
        now_millis: i64,
    ) -> Result<OpLogEntry, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let op_json = serde_json::json!({"op": "delete", "id": id, "at": now_millis}).to_string();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM saved_searches WHERE id = ?1", params![id])?;
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'saved_searches',?3,?4,?5)",
            params![hlc, self.node_id, id, op_json, ms],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "saved_searches".to_owned(),
            entity_id: id.to_owned(),
            op: serde_json::from_str(&op_json)?,
            ts: ms,
        })
    }

    /// Every saved search, name order.
    pub fn list_saved_searches(&self) -> Result<Vec<SavedSearch>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT definition FROM saved_searches ORDER BY name COLLATE NOCASE, id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    }

    /// One saved search by id.
    pub fn get_saved_search(&self, id: &str) -> Result<Option<SavedSearch>, DbError> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT definition FROM saved_searches WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(raw) => Ok(Some(serde_json::from_str(&raw)?)),
            None => Ok(None),
        }
    }

    /// Saved searches with live result counts, for the sidebar.
    pub fn saved_search_summaries(&self) -> Result<Vec<SavedSearchSummary>, DbError> {
        let mut out = Vec::new();
        for search in self.list_saved_searches()? {
            let count = self.saved_search_count(&search)?;
            out.push(SavedSearchSummary {
                saved_search: search,
                count,
            });
        }
        Ok(out)
    }

    /// Live result count of one saved search.
    pub fn saved_search_count(&self, search: &SavedSearch) -> Result<i64, DbError> {
        let (conds, args) = saved_search_sql(search);
        let sql = format!("SELECT COUNT(*) FROM items i WHERE i.deleted = 0 AND ({conds})");
        let params_ref: Vec<&dyn rusqlite::ToSql> = args.iter().map(AsRef::as_ref).collect();
        Ok(self
            .conn
            .query_row(&sql, params_ref.as_slice(), |r| r.get(0))?)
    }

    /// One keyset page of a saved search's live results.
    pub fn list_saved_search_items(
        &self,
        search: &SavedSearch,
        cursor: Option<&str>,
        limit: usize,
        sort: ItemSort,
    ) -> Result<Page<ItemSummary>, DbError> {
        let limit = limit.clamp(1, 200);
        let decoded = decode_cursor(cursor, sort)?;
        let (cursor_cond, order_by, mut next_idx) = match sort {
            ItemSort::AddedOldest => ("(?1 IS NULL OR i.id > ?1)".to_owned(), "i.id ASC".to_owned(), 2),
            ItemSort::AddedNewest => ("(?1 IS NULL OR i.id < ?1)".to_owned(), "i.id DESC".to_owned(), 2),
            ItemSort::YearNewest => (
                "(?1 IS NULL OR COALESCE(i.year, 0) < ?1 OR (COALESCE(i.year, 0) = ?1 AND i.id < ?2))"
                    .to_owned(),
                "COALESCE(i.year, 0) DESC, i.id DESC".to_owned(),
                3,
            ),
            ItemSort::TitleAz => (
                "(?1 IS NULL OR i.title COLLATE NOCASE > ?1 OR (i.title COLLATE NOCASE = ?1 AND i.id > ?2))"
                    .to_owned(),
                "i.title COLLATE NOCASE ASC, i.id ASC".to_owned(),
                3,
            ),
            ItemSort::PriorityQueue => (
                "(?1 IS NULL OR i.priority < ?1 OR (i.priority = ?1 AND i.id > ?2))"
                    .to_owned(),
                "i.priority DESC, i.id ASC".to_owned(),
                3,
            ),
        };
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        match &decoded {
            KeyCursor::None => match sort {
                ItemSort::YearNewest | ItemSort::PriorityQueue => {
                    args.push(Box::new(None::<i32>));
                    args.push(Box::new(None::<String>));
                }
                ItemSort::TitleAz => {
                    args.push(Box::new(None::<String>));
                    args.push(Box::new(None::<String>));
                }
                _ => args.push(Box::new(None::<String>)),
            },
            KeyCursor::Id(id) => args.push(Box::new(Some(id.clone()))),
            KeyCursor::Year(year, id) => {
                args.push(Box::new(Some(*year)));
                args.push(Box::new(Some(id.clone())));
            }
            KeyCursor::Title(title, id) => {
                args.push(Box::new(Some(title.clone())));
                args.push(Box::new(Some(id.clone())));
            }
        }
        let (conds, cond_args) = saved_search_sql_from(search, next_idx);
        next_idx += cond_args.len();
        args.extend(cond_args);
        let sql = format!(
            "SELECT i.id, i.item_type, i.title, i.year,
                    COALESCE(GROUP_CONCAT(c.family_name || ', ' || c.given_name, '; ' ORDER BY ic.position), '') AS creators,
                    i.is_favorite,
                    COALESCE((SELECT GROUP_CONCAT(t.tag, char(31)) FROM item_tags t WHERE t.item_id = i.id), '') AS tags,
                    i.updated_at, i.container_title, i.reading_status, i.priority, i.retracted
             FROM items i
             LEFT JOIN item_creators ic ON ic.item_id = i.id
             LEFT JOIN creators c ON c.id = ic.creator_id
             WHERE {cursor_cond} AND i.deleted = 0 AND ({conds})
             GROUP BY i.id, i.item_type, i.title, i.year, i.is_favorite, i.updated_at, i.container_title, i.reading_status, i.priority, i.retracted, i.reading_status, i.priority, i.retracted
             ORDER BY {order_by} LIMIT ?{next_idx}"
        );
        args.push(Box::new((limit + 1) as i64));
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
                is_favorite: r.get::<_, i64>(5)? != 0,
                tags: r
                    .get::<_, String>(6)?
                    .split('\u{1f}')
                    .filter(|t| !t.is_empty())
                    .map(str::to_string)
                    .collect(),
                updated_at: r.get(7)?,
                container_title: r.get(8)?,
                reading_status: r.get(9)?,
                priority: r.get(10)?,
                retracted: r.get::<_, i64>(11)? != 0,
            });
        }
        let next_cursor = if items.len() > limit {
            items.pop();
            items.last().map(|i| match sort {
                ItemSort::AddedOldest | ItemSort::AddedNewest => i.id.clone(),
                ItemSort::YearNewest => format!("{}|{}", i.year.unwrap_or(0), i.id),
                ItemSort::PriorityQueue => format!("{}|{}", i.priority, i.id),
                ItemSort::TitleAz => format!("{}|{}", i.title, i.id),
            })
        } else {
            None
        };
        Ok(Page { items, next_cursor })
    }

    /// Set reading state (status and/or priority), appending an
    /// `item_reading` op carrying the FULL resulting pair in the same
    /// transaction, so it syncs as one LWW unit against
    /// `reading_hlc` (issue #33): concurrent edits to status on one
    /// device and priority on another resolve to the newer pair
    /// entire, not a field-wise merge. Item snapshots never clobber
    /// it. A trashed or missing item errors, as before.
    pub fn set_reading_state(
        &mut self,
        id: &str,
        status: Option<&str>,
        priority: Option<i64>,
    ) -> Result<OpLogEntry, DbError> {
        if let Some(status) = status
            && !matches!(status, "unread" | "reading" | "read")
        {
            return Err(DbError::InvalidTag(format!(
                "reading status must be unread, reading or read, got {status:?}"
            )));
        }
        let priority = priority.map(|p| p.clamp(0, 3));
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<(String, i64)> = tx
            .query_row(
                "SELECT reading_status, priority FROM items WHERE id = ?1 AND deleted = 0",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((cur_status, cur_priority)) = current else {
            return Err(DbError::ItemNotFound(id.to_owned()));
        };
        let status = status.unwrap_or(&cur_status).to_owned();
        let priority = priority.unwrap_or(cur_priority);
        tx.execute(
            "UPDATE items SET reading_status = ?2, priority = ?3, reading_hlc = ?4
             WHERE id = ?1",
            params![id, status, priority, hlc],
        )?;
        let op = serde_json::json!({"op": "set", "status": status, "priority": priority});
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'item_reading',?3,?4,?5)",
            params![hlc, self.node_id, id, op.to_string(), ms],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "item_reading".to_owned(),
            entity_id: id.to_owned(),
            op,
            ts: ms,
        })
    }

    /// Remember the last-read PDF page for a paper. Deliberately
    /// DEVICE-LOCAL, unlike status/priority: page turns are
    /// high-frequency (an op per page would flood the log) and the
    /// position is per-device/per-file, so it never enters the op
    /// log and reading-state replay never touches it.
    pub fn set_last_read_page(&mut self, id: &str, page: i32) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE items SET last_read_page = ?2 WHERE id = ?1",
            params![id, page.max(0)],
        )?;
        Ok(())
    }

    /// `(reading_status, priority, last_read_page)` for one paper.
    pub fn reading_state(&self, id: &str) -> Result<Option<(String, i64, Option<i32>)>, DbError> {
        Ok(self
            .conn
            .query_row(
                "SELECT reading_status, priority, last_read_page FROM items WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?)
    }

    /// Record a retraction check result (local derived cache, not synced).
    pub fn set_retraction_state(
        &mut self,
        id: &str,
        retracted: bool,
        note: Option<&str>,
        checked_at: i64,
    ) -> Result<(), DbError> {
        let changed = self.conn.execute(
            "UPDATE items SET retracted = ?2, retraction_note = ?3, retraction_checked_at = ?4 WHERE id = ?1 AND deleted = 0",
            params![id, i64::from(retracted), note, checked_at],
        )?;
        if changed == 0 {
            return Err(DbError::ItemNotFound(id.to_owned()));
        }
        Ok(())
    }

    /// `(retracted, note, checked_at)` for one paper.
    pub fn retraction_state(&self, id: &str) -> Result<Option<RetractionState>, DbError> {
        Ok(self
            .conn
            .query_row(
                "SELECT retracted, retraction_note, retraction_checked_at FROM items WHERE id = ?1",
                params![id],
                |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?, r.get(2)?)),
            )
            .optional()?)
    }

    /// Live papers with DOIs, oldest check first, for retraction sweeps.
    pub fn list_doi_items(&self, limit: usize) -> Result<Vec<(String, String, String)>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, doi FROM items WHERE deleted = 0 AND doi IS NOT NULL AND doi != '' ORDER BY COALESCE(retraction_checked_at, 0) ASC, id ASC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 500) as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Every tag in the vocabulary with its colour and live count.
    pub fn list_tags(&self) -> Result<Vec<TagCount>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.name, t.color,
                    (SELECT COUNT(*) FROM item_tags it
                     JOIN items i ON i.id = it.item_id AND i.deleted = 0
                     WHERE it.tag = t.name) AS n
             FROM tags t ORDER BY t.name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(TagCount {
                tag: r.get(0)?,
                color: r.get(1)?,
                count: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Rename / merge / recolour one tag atomically.
    ///
    /// `color`: `None` keeps the current colour, `Some(None)` clears it,
    /// `Some(Some(hex))` sets it. Renaming onto an existing tag merges:
    /// links union, the target colour wins (inheriting the source colour
    /// only when the target has none, unless `color` overrides).
    /// Saved-search tag conditions follow the rename. One transaction,
    /// one op-log entry, so group peers converge.
    pub fn update_tag(
        &mut self,
        old: &str,
        new: &str,
        color: Option<Option<&str>>,
        now_millis: i64,
    ) -> Result<(OpLogEntry, TagOutcome), DbError> {
        let new = validate_tag_name(new)?;
        let color = match color {
            Some(Some(hex)) => Some(Some(validate_tag_color(hex)?)),
            other => other.map(|_| None),
        };
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let source_color: Option<Option<String>> = tx
            .query_row(
                "SELECT color FROM tags WHERE name = ?1",
                params![old],
                |r| r.get(0),
            )
            .optional()?;
        let Some(source_color) = source_color else {
            return Err(DbError::TagNotFound(old.to_owned()));
        };
        let affected: i64 = tx.query_row(
            "SELECT COUNT(*) FROM item_tags WHERE tag = ?1",
            params![old],
            |r| r.get(0),
        )?;
        let merged = new != old
            && tx
                .query_row("SELECT 1 FROM tags WHERE name = ?1", params![new], |_| {
                    Ok(())
                })
                .optional()?
                .is_some();
        let target_color: Option<String> = if merged {
            tx.query_row(
                "SELECT color FROM tags WHERE name = ?1",
                params![new],
                |r| r.get(0),
            )?
        } else {
            None
        };
        let final_color: Option<String> = match &color {
            Some(c) => c.clone(),
            None => target_color.clone().or(source_color),
        };
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        if new != old {
            tx.execute(
                "INSERT INTO tags (name, color, hlc) VALUES (?1, ?2, ?3)
                 ON CONFLICT(name) DO UPDATE SET color = excluded.color, hlc = excluded.hlc",
                params![new, final_color, hlc],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO item_tags (item_id, tag)
                 SELECT item_id, ?2 FROM item_tags WHERE tag = ?1",
                params![old, new],
            )?;
            tx.execute("DELETE FROM item_tags WHERE tag = ?1", params![old])?;
            tx.execute("DELETE FROM tags WHERE name = ?1", params![old])?;
            rewrite_saved_search_tag(&tx, old, &new, now_millis, &self.hlc, &self.node_id)?;
        } else {
            tx.execute(
                "UPDATE tags SET color = ?2, hlc = ?3 WHERE name = ?1",
                params![old, final_color, hlc],
            )?;
        }
        let op = serde_json::json!({
            "op": "update", "from": old, "to": new, "color": final_color,
        });
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'tags',?3,?4,?5)",
            params![hlc, self.node_id, old, op.to_string(), ms],
        )?;
        let entry = OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "tags".to_owned(),
            entity_id: old.to_owned(),
            op,
            ts: ms,
        };
        tx.commit()?;
        Ok((
            entry,
            TagOutcome {
                tag: new,
                merged,
                affected,
            },
        ))
    }

    /// Delete one tag: links and vocabulary row go, papers stay.
    pub fn delete_tag(
        &mut self,
        name: &str,
        now_millis: i64,
    ) -> Result<(OpLogEntry, TagOutcome), DbError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists = tx
            .query_row("SELECT 1 FROM tags WHERE name = ?1", params![name], |_| {
                Ok(())
            })
            .optional()?
            .is_some();
        if !exists {
            return Err(DbError::TagNotFound(name.to_owned()));
        }
        let affected: i64 = tx.query_row(
            "SELECT COUNT(*) FROM item_tags WHERE tag = ?1",
            params![name],
            |r| r.get(0),
        )?;
        tx.execute("DELETE FROM item_tags WHERE tag = ?1", params![name])?;
        tx.execute("DELETE FROM tags WHERE name = ?1", params![name])?;
        let _ = now_millis;
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let op = serde_json::json!({"op": "delete", "name": name});
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'tags',?3,?4,?5)",
            params![hlc, self.node_id, name, op.to_string(), ms],
        )?;
        let entry = OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "tags".to_owned(),
            entity_id: name.to_owned(),
            op,
            ts: ms,
        };
        tx.commit()?;
        Ok((
            entry,
            TagOutcome {
                tag: name.to_owned(),
                merged: false,
                affected,
            },
        ))
    }

    /// Live counts for the left sidebar: totals, favourites, unfiled items,
    /// and per-collection / per-tag counts.
    ///
    /// Computed in one round trip so the sidebar never mixes counts from
    /// different database snapshots. Trashed items are excluded everywhere.
    pub fn sidebar_counts(&self) -> Result<SidebarCounts, DbError> {
        let all: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM items WHERE deleted = 0", [], |r| {
                    r.get(0)
                })?;
        let favorites: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM items WHERE deleted = 0 AND is_favorite = 1",
            [],
            |r| r.get(0),
        )?;
        let unfiled: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM items i
             WHERE i.deleted = 0
               AND NOT EXISTS (SELECT 1 FROM item_collections x WHERE x.item_id = i.id)",
            [],
            |r| r.get(0),
        )?;

        // Own count plus rollup (distinct papers in the collection or
        // any descendant — what selecting it shows). The recursive CTE
        // uses UNION so a parent cycle terminates.
        let mut stmt = self.conn.prepare(
            "WITH RECURSIVE tree(root, id) AS (
                 SELECT id, id FROM collections
                 UNION
                 SELECT t.root, c.id FROM tree t
                 JOIN collections c ON c.parent_id = t.id
             )
             SELECT c.id, COUNT(i.id),
                    (SELECT COUNT(DISTINCT x2.item_id)
                     FROM tree t
                     JOIN item_collections x2 ON x2.collection_id = t.id
                     JOIN items i2 ON i2.id = x2.item_id AND i2.deleted = 0
                     WHERE t.root = c.id)
             FROM collections c
             LEFT JOIN item_collections x ON x.collection_id = c.id
             LEFT JOIN items i ON i.id = x.item_id AND i.deleted = 0
             GROUP BY c.id
             ORDER BY c.name COLLATE NOCASE",
        )?;
        let collections = stmt
            .query_map([], |r| {
                Ok(CollectionCount {
                    collection_id: r.get(0)?,
                    count: r.get(1)?,
                    rollup_count: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut stmt = self.conn.prepare(
            "SELECT t.name, COUNT(i.id), t.color
             FROM tags t
             LEFT JOIN item_tags x ON x.tag = t.name
             LEFT JOIN items i ON i.id = x.item_id AND i.deleted = 0
             GROUP BY t.name
             ORDER BY t.name COLLATE NOCASE",
        )?;
        let tags = stmt
            .query_map([], |r| {
                Ok(TagCount {
                    tag: r.get(0)?,
                    count: r.get(1)?,
                    color: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let trash: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM items WHERE deleted = 1", [], |r| {
                    r.get(0)
                })?;
        let reading_queue: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM items WHERE deleted = 0 AND reading_status IN ('unread','reading')",
            [],
            |r| r.get(0),
        )?;
        let retracted: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM items WHERE deleted = 0 AND retracted = 1",
            [],
            |r| r.get(0),
        )?;
        Ok(SidebarCounts {
            all,
            favorites,
            unfiled,
            collections,
            tags,
            trash,
            reading_queue,
            retracted,
        })
    }

    /// Insert or replace a note (Markdown body) for an item,
    /// appending a `notes` op carrying the full snapshot in the same
    /// transaction so notes sync (issue #33). Concurrent edits
    /// resolve whole-note LWW by HLC on replay. An existing note
    /// keeps its original `created_at` (callers pass "now" on every
    /// save) and the emitted snapshot carries that original stamp,
    /// so peers converge on it; `item_id` may move (duplicate
    /// merge). The item must exist (foreign key); a trashed item is
    /// fine, restore revives the note with it.
    pub fn upsert_note(&mut self, note: &Note) -> Result<OpLogEntry, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let created_at: i64 = tx
            .query_row(
                "SELECT created_at FROM notes WHERE id = ?1",
                params![note.id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(note.created_at);
        let effective = Note {
            created_at,
            ..note.clone()
        };
        tx.execute(
            "INSERT INTO notes (id, item_id, body, created_at, updated_at, hlc)
             VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(id) DO UPDATE SET
               item_id = excluded.item_id,
               body = excluded.body,
               updated_at = excluded.updated_at,
               hlc = excluded.hlc",
            params![
                effective.id,
                effective.item_id,
                effective.body,
                effective.created_at,
                effective.updated_at,
                hlc
            ],
        )?;
        let op_json = serde_json::to_string(&effective)?;
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'notes',?3,?4,?5)",
            params![hlc, self.node_id, effective.id, op_json, ms],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "notes".to_owned(),
            entity_id: effective.id.clone(),
            op: serde_json::to_value(&effective)?,
            ts: ms,
        })
    }

    /// All notes for an item, newest first.
    pub fn list_notes(&self, item_id: &str) -> Result<Vec<Note>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, item_id, body, created_at, updated_at
             FROM notes WHERE item_id = ?1 ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = stmt
            .query_map(params![item_id], |r| {
                Ok(Note {
                    id: r.get(0)?,
                    item_id: r.get(1)?,
                    body: r.get(2)?,
                    created_at: r.get(3)?,
                    updated_at: r.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Delete one note, appending a `notes` tombstone op in the
    /// same transaction so the delete syncs and beats older upserts
    /// on replay (issue #33). Returns true when a row was removed;
    /// deleting an unknown id is a no-op with no op (a note this
    /// library has never seen cannot be deleted from here).
    pub fn delete_note(&mut self, id: &str) -> Result<bool, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item_id: Option<String> = tx
            .query_row(
                "SELECT item_id FROM notes WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(item_id) = item_id else {
            return Ok(false);
        };
        tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
        let op = serde_json::json!({"op": "delete", "id": id, "item_id": item_id});
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'notes',?3,?4,?5)",
            params![hlc, self.node_id, id, op.to_string(), ms],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Insert or replace a PDF highlight / annotation, appending an
    /// `annotations` op carrying the full snapshot in the same
    /// transaction so highlights sync (issue #33). Concurrent edits
    /// resolve whole-annotation LWW by HLC on replay. The snapshot's
    /// `chunk_id` is nulled — chunk ids are local indexing rowids —
    /// while the local row keeps the caller's. An existing
    /// annotation keeps its original `created_at`, and the snapshot
    /// carries that stamp so peers converge on it; `item_id` may
    /// move (duplicate merge). The item must exist (foreign key); a
    /// trashed item is fine, restore revives the highlight with it.
    pub fn upsert_annotation(&mut self, ann: &Annotation) -> Result<OpLogEntry, DbError> {
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let created_at: i64 = tx
            .query_row(
                "SELECT created_at FROM annotations WHERE id = ?1",
                params![ann.id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(ann.created_at);
        let effective = Annotation {
            created_at,
            ..ann.clone()
        };
        tx.execute(
            "INSERT INTO annotations
                 (id, item_id, chunk_id, page, bbox, text, note, color, created_at, updated_at, hlc)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(id) DO UPDATE SET
               item_id = excluded.item_id,
               chunk_id = excluded.chunk_id,
               page = excluded.page,
               bbox = excluded.bbox,
               text = excluded.text,
               note = excluded.note,
               color = excluded.color,
               updated_at = excluded.updated_at,
               hlc = excluded.hlc",
            params![
                effective.id,
                effective.item_id,
                effective.chunk_id,
                effective.page,
                effective.bbox,
                effective.text,
                effective.note,
                effective.color,
                effective.created_at,
                effective.updated_at,
                hlc
            ],
        )?;
        let snapshot = Annotation {
            chunk_id: None,
            ..effective.clone()
        };
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'annotations',?3,?4,?5)",
            params![
                hlc,
                self.node_id,
                effective.id,
                serde_json::to_string(&snapshot)?,
                ms
            ],
        )?;
        tx.commit()?;
        Ok(OpLogEntry {
            hlc,
            node_id: self.node_id.clone(),
            entity: "annotations".to_owned(),
            entity_id: effective.id.clone(),
            op: serde_json::to_value(&snapshot)?,
            ts: ms,
        })
    }

    /// All annotations for an item, in page order.
    pub fn list_annotations(&self, item_id: &str) -> Result<Vec<Annotation>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, item_id, chunk_id, page, bbox, text, note, color, created_at, updated_at
             FROM annotations WHERE item_id = ?1
             ORDER BY COALESCE(page, 0) ASC, created_at ASC",
        )?;
        let rows = stmt
            .query_map(params![item_id], |r| {
                Ok(Annotation {
                    id: r.get(0)?,
                    item_id: r.get(1)?,
                    chunk_id: r.get(2)?,
                    page: r.get(3)?,
                    bbox: r.get(4)?,
                    text: r.get(5)?,
                    note: r.get(6)?,
                    color: r.get(7)?,
                    created_at: r.get(8)?,
                    updated_at: r.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Delete one annotation, appending an `annotations` tombstone
    /// op in the same transaction so the delete syncs and beats
    /// older upserts on replay (issue #33). Returns true when a row
    /// was removed; deleting an unknown id is a no-op with no op.
    pub fn delete_annotation(&mut self, id: &str) -> Result<bool, DbError> {
        let item_id: Option<String> = self
            .conn
            .query_row(
                "SELECT item_id FROM annotations WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(item_id) = item_id else {
            return Ok(false);
        };
        let (hlc, ms) = Self::next_hlc(&self.hlc, &self.node_id);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM annotations WHERE id = ?1", params![id])?;
        let op = serde_json::json!({"op": "delete", "id": id, "item_id": item_id});
        tx.execute(
            "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
             VALUES (?1,?2,'annotations',?3,?4,?5)",
            params![hlc, self.node_id, id, op.to_string(), ms],
        )?;
        tx.commit()?;
        Ok(true)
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
    fn alpha3_library_upgrades_in_place_with_rich_fields() {
        // An alpha.3-shaped database: items table without the rich
        // columns, one live row. Opening it must migrate in place and
        // preserve the row, reading the new fields back as None.
        let n = N.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("scholara-alpha3-{}-{n}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE items (
                    id TEXT PRIMARY KEY, item_type TEXT NOT NULL,
                    title TEXT NOT NULL, date TEXT, year INTEGER, doi TEXT,
                    url TEXT, abstract_text TEXT,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    is_favorite INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
                    hlc TEXT NOT NULL DEFAULT '');
                 CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO items VALUES
                    ('01ARZ3NDEKTSV4RRFFQ69G5FAV','journal_article','Old Paper',
                     '2020',2020,'10.1000/old',NULL,NULL,0,0,1,1,'');",
            )
            .unwrap();
        }
        let mut db = LibraryDb::open_rw(&path).unwrap();
        let old = db
            .get_item("01ARZ3NDEKTSV4RRFFQ69G5FAV")
            .unwrap()
            .expect("alpha.3 row survives migration");
        assert_eq!(old.title, "Old Paper");
        assert!(old.container_title.is_none() && old.isbn.is_none());

        // Rich fields round-trip through insert + get.
        let mut it = sample("Rich Paper", None);
        it.container_title = Some("Journal of Examples".into());
        it.volume = Some("12".into());
        it.issue = Some("3".into());
        it.pages = Some("123-145".into());
        it.publisher = Some("Example Press".into());
        it.isbn = Some("9780306406157".into());
        it.issn = Some("2049-3630".into());
        it.edition = Some("2nd".into());
        it.arxiv_id = Some("1706.03762".into());
        it.pmid = Some("12345678".into());
        db.insert_item(&it).unwrap();
        let back = db.get_item(&it.id).unwrap().unwrap();
        assert_eq!(back.container_title.as_deref(), Some("Journal of Examples"));
        assert_eq!(back.volume.as_deref(), Some("12"));
        assert_eq!(back.issue.as_deref(), Some("3"));
        assert_eq!(back.pages.as_deref(), Some("123-145"));
        assert_eq!(back.publisher.as_deref(), Some("Example Press"));
        assert_eq!(back.isbn.as_deref(), Some("9780306406157"));
        assert_eq!(back.issn.as_deref(), Some("2049-3630"));
        assert_eq!(back.edition.as_deref(), Some("2nd"));
        assert_eq!(back.arxiv_id.as_deref(), Some("1706.03762"));
        assert_eq!(back.pmid.as_deref(), Some("12345678"));

        // Duplicate lookup matches by ISBN even with hyphens, and by DOI.
        let mut probe = sample("Another Title Entirely", None);
        probe.isbn = Some("978-0-306-40615-7".into());
        let hit = db.find_existing_duplicate(&probe).unwrap().unwrap();
        assert_eq!(hit.0, it.id);
        assert_eq!(hit.2, "isbn");
        drop(db);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
    }

    #[test]
    fn palette_search_covers_the_whole_library_by_title_author_and_tag() {
        let mut t = TempDb::new();
        // 60 filler papers push the target beyond the first keyset page
        // (50), which is exactly where the old palette lost it.
        for i in 0..60 {
            t.db.insert_item(&sample(&format!("Filler Paper {i}"), None))
                .unwrap();
        }
        let mut target = sample("Quantum Widgets Revisited", Some("widgetry"));
        target.creators[0].family_name = "Zebra".into();
        target.creators[0].given_name = "Zelda".into();
        let target_id = target.id.clone();
        t.db.insert_item(&target).unwrap();
        // A trashed match must not surface.
        let trashed = sample("Quantum Widgets in the Trash", Some("widgetry"));
        let trashed_id = trashed.id.clone();
        t.db.insert_item(&trashed).unwrap();
        t.db.delete_item(&trashed_id, 1_700_000_000_001).unwrap();

        for query in ["Quantum Widgets", "Zebra", "zelda", "widgetry"] {
            let hits = t.db.palette_search(query, 50).unwrap();
            assert_eq!(
                hits.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
                vec![target_id.as_str()],
                "query {query:?} finds only the live target"
            );
        }
        // Empty query: recent papers, capped at the limit.
        assert_eq!(t.db.palette_search("", 50).unwrap().len(), 50);
        assert_eq!(t.db.palette_search("  ", 5).unwrap().len(), 5);
        // The limit is clamped, never unbounded.
        assert_eq!(t.db.palette_search("", 10_000).unwrap().len(), 50);
        assert!(
            t.db.palette_search("no such paper xyzzy", 50)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn empty_trash_purges_only_trashed_and_syncs() {
        let mut t = TempDb::new();
        let live = sample("Live Paper", None);
        let dead1 = sample("Dead One", None);
        let dead2 = sample("Dead Two", None);
        for it in [&live, &dead1, &dead2] {
            t.db.insert_item(it).unwrap();
        }
        t.db.delete_item(&dead1.id, 1_700_000_000_000).unwrap();
        t.db.delete_item(&dead2.id, 1_700_000_000_001).unwrap();
        assert_eq!(t.db.trash_count().unwrap(), 2);
        assert_eq!(t.db.sidebar_counts().unwrap().trash, 2);
        let entries = t.db.empty_trash(1_700_000_000_002).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(t.db.trash_count().unwrap(), 0);
        assert!(t.db.get_item(&live.id).unwrap().is_some());
        assert!(t.db.get_item(&dead1.id).unwrap().is_none());
        // Second empty is a no-op with no ops.
        assert!(t.db.empty_trash(1_700_000_000_003).unwrap().is_empty());
        // Peer replay converges to absence.
        let ops = t.db.read_ops(None, 5000).unwrap();
        let mut peer = TempDb::new();
        for op in &ops {
            peer.db.replay_op(op).unwrap();
        }
        assert!(peer.db.get_item(&live.id).unwrap().is_some());
        assert!(peer.db.get_item(&dead2.id).unwrap().is_none());
    }

    #[test]
    fn tags_rename_merge_colour_and_sync() {
        let mut t = TempDb::new();
        let mut a = sample("Neural Widgets", None);
        a.tags = vec!["ml".into(), "vision".into()];
        let mut b = sample("Cooking Widgets", None);
        b.tags = vec!["food".into(), "vision".into()];
        t.db.insert_item(&a).unwrap();
        t.db.insert_item(&b).unwrap();

        // Colour set + invalid colour rejected.
        let (_, out) =
            t.db.update_tag("ml", "ml", Some(Some("#38BDF8")), 1_700_000_000_000)
                .unwrap();
        assert_eq!(out.affected, 1);
        assert!(
            t.db.update_tag("ml", "ml", Some(Some("blue")), 1_700_000_000_001)
                .is_err()
        );
        let tags = t.db.list_tags().unwrap();
        assert_eq!(
            tags.iter()
                .find(|x| x.tag == "ml")
                .unwrap()
                .color
                .as_deref(),
            Some("#38bdf8")
        );

        // Rename carries links + colour; saved search follows.
        let search = SavedSearch::new(
            "ML papers".to_string(),
            SearchMatchMode::All,
            vec![SearchCondition::parse("tag:is:ml").unwrap()],
            1_700_000_000_002,
        )
        .unwrap();
        t.db.upsert_saved_search(&search, 1_700_000_000_003)
            .unwrap();
        t.db.update_tag("ml", "machine learning", None, 1_700_000_000_004)
            .unwrap();
        assert_eq!(
            t.db.get_item(&a.id).unwrap().unwrap().tags,
            vec!["machine learning".to_string(), "vision".to_string()]
        );
        assert_eq!(t.db.saved_search_summaries().unwrap()[0].count, 1);

        // Merge into existing: union, dedupe, target colour wins.
        t.db.update_tag("vision", "vision", Some(Some("#f87171")), 1_700_000_000_005)
            .unwrap();
        let (_, out) =
            t.db.update_tag("machine learning", "vision", None, 1_700_000_000_006)
                .unwrap();
        assert!(out.merged);
        assert_eq!(
            t.db.get_item(&a.id).unwrap().unwrap().tags,
            vec!["vision".to_string()]
        );
        let tags = t.db.list_tags().unwrap();
        assert_eq!(
            tags.iter()
                .find(|x| x.tag == "vision")
                .unwrap()
                .color
                .as_deref(),
            Some("#f87171")
        );
        assert_eq!(tags.iter().find(|x| x.tag == "vision").unwrap().count, 2);

        // Replay all ops into a peer: tags converge.
        let ops = t.db.read_ops(None, 5000).unwrap();
        let mut peer = TempDb::new();
        for op in &ops {
            peer.db.replay_op(op).unwrap();
        }
        let peer_tags = peer.db.list_tags().unwrap();
        assert_eq!(peer_tags.len(), 2);
        assert_eq!(
            peer.db.get_item(&a.id).unwrap().unwrap().tags,
            vec!["vision".to_string()]
        );

        // Delete removes links, papers stay; missing tag errors.
        let (_, out) = t.db.delete_tag("vision", 1_700_000_000_007).unwrap();
        assert_eq!(out.affected, 2);
        assert!(t.db.get_item(&a.id).unwrap().unwrap().tags.is_empty());
        assert!(t.db.delete_tag("vision", 1_700_000_000_008).is_err());
    }

    #[test]
    fn saved_searches_are_live_and_sync() {
        let mut t = TempDb::new();
        let mut a = sample("Neural Widgets", Some("ml"));
        a.year = Some(2024);
        let mut b = sample("Neural Gadgets", Some("ml"));
        b.year = Some(2019);
        let mut c = sample("Cooking Widgets", Some("food"));
        c.year = Some(2024);
        for it in [&a, &b, &c] {
            t.db.insert_item(it).unwrap();
        }
        let cond = |raw: &str| SearchCondition::parse(raw).unwrap();
        let recent_ml = SavedSearch::new(
            "Recent ML",
            SearchMatchMode::All,
            vec![cond("tag:is:ml"), cond("year:greater_than:2020")],
            1_700_000_000_000,
        )
        .unwrap();
        t.db.upsert_saved_search(&recent_ml, 1_700_000_000_001)
            .unwrap();
        let summaries = t.db.saved_search_summaries().unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].count, 1);
        let page =
            t.db.list_saved_search_items(&recent_ml, None, 10, ItemSort::AddedOldest)
                .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, a.id);

        // Any-mode + a value that looks like SQL injection stays a value.
        let any = SavedSearch::new(
            "Any",
            SearchMatchMode::Any,
            vec![
                cond("title:contains:cooking"),
                cond("title:contains:' OR 1=1 --"),
            ],
            1_700_000_000_000,
        )
        .unwrap();
        assert_eq!(t.db.saved_search_count(&any).unwrap(), 1);

        // Live: trashing the match empties the smart collection.
        t.db.delete_item(&a.id, 1_700_000_000_002).unwrap();
        assert_eq!(t.db.saved_search_count(&recent_ml).unwrap(), 0);
        t.db.restore_item(&a.id, 1_700_000_000_003).unwrap();
        assert_eq!(t.db.saved_search_count(&recent_ml).unwrap(), 1);

        // Sync: ops replay into a fresh library, delete included, and an
        // older upsert replayed after the delete does not resurrect it.
        let ops = t.db.read_ops(None, 5000).unwrap();
        let mut other = TempDb::new();
        for op in &ops {
            other.db.replay_op(op).unwrap();
        }
        assert_eq!(other.db.list_saved_searches().unwrap().len(), 1);
        let del =
            t.db.delete_saved_search(&recent_ml.id, 1_700_000_000_004)
                .unwrap();
        assert!(other.db.replay_op(&del).unwrap());
        assert!(other.db.list_saved_searches().unwrap().is_empty());
        let stale = ops
            .iter()
            .find(|o| o.entity == "saved_searches")
            .unwrap()
            .clone();
        assert!(!other.db.replay_op(&stale).unwrap());
        assert!(other.db.list_saved_searches().unwrap().is_empty());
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
    fn duplicates_are_grouped_by_doi_and_by_title() {
        let mut t = TempDb::new();

        // Two records that share a DOI — the strongest signal.
        let mut a = sample("Deep Learning", None);
        a.doi = Some("10.1000/xyz".into());
        let mut b = sample("Deep Learning, revisited", None);
        b.doi = Some("https://doi.org/10.1000/XYZ".into());
        t.db.insert_item(&a).unwrap();
        t.db.insert_item(&b).unwrap();

        // Two records whose titles differ only in case and punctuation.
        let mut c = sample("Cooking Basics", None);
        c.doi = None;
        let mut d = sample("cooking  basics.", None);
        d.doi = None;
        t.db.insert_item(&c).unwrap();
        t.db.insert_item(&d).unwrap();

        // A paper that is alone is never a duplicate.
        t.db.insert_item(&sample("Something Else", None)).unwrap();

        let groups = t.db.find_duplicates().unwrap();
        assert_eq!(groups.len(), 2);

        let doi_group = groups
            .iter()
            .find(|g| g.matched_on == DuplicateMatch::Doi)
            .expect("a DOI group");
        assert_eq!(doi_group.key, "10.1000/xyz");
        assert_eq!(doi_group.items.len(), 2);

        let title_group = groups
            .iter()
            .find(|g| g.matched_on == DuplicateMatch::Title)
            .expect("a title group");
        assert_eq!(title_group.key, "cooking basics");
        assert_eq!(title_group.items.len(), 2);
    }

    #[test]
    fn a_deleted_record_is_not_a_duplicate() {
        let mut t = TempDb::new();
        let mut a = sample("Deep Learning", None);
        a.doi = Some("10.1000/xyz".into());
        let mut b = sample("Deep Learning", None);
        b.doi = Some("10.1000/xyz".into());
        let id = b.id.clone();
        t.db.insert_item(&a).unwrap();
        t.db.insert_item(&b).unwrap();
        assert_eq!(t.db.find_duplicates().unwrap().len(), 1);

        t.db.delete_item(&id, 1_700_000_000_000).unwrap();
        assert!(t.db.find_duplicates().unwrap().is_empty());
    }

    #[test]
    fn deleting_a_collection_keeps_the_papers() {
        let mut t = TempDb::new();
        let item = sample("Deep Learning", None);
        let item_id = item.id.clone();
        t.db.insert_item(&item).unwrap();

        let col = Collection {
            id: ulid::Ulid::new().to_string(),
            name: "Machine Learning".into(),
            parent_id: None,
        };
        t.db.upsert_collection(&col, 1_700_000_000_000).unwrap();
        let mut linked = sample("Deep Learning", None);
        linked.collections.push(col.id.clone());
        t.db.insert_item(&linked).unwrap();

        assert_eq!(t.db.list_collections().unwrap().len(), 1);

        t.db.delete_collection(&col.id, 1_700_000_000_001).unwrap();

        // The collection is gone ...
        assert!(t.db.list_collections().unwrap().is_empty());
        // ... the papers are not ...
        let f = ItemFilter::default();
        assert_eq!(t.db.list_items_keyset(None, 10, &f).unwrap().items.len(), 2);
        // ... and no link points at it any more.
        assert!(
            t.db.list_items_keyset(
                None,
                10,
                &ItemFilter {
                    collection_id: Some(col.id.clone()),
                    ..Default::default()
                }
            )
            .unwrap()
            .items
            .is_empty()
        );
        assert!(t.db.get_item(&item_id).unwrap().is_some());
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

    /// The whole trash round-trip: delete -> trash list -> restore, with
    /// creators/tags/collections/notes/attachments/annotations intact,
    /// and live views (list, search, sidebar counts) excluding the
    /// trashed paper in between.
    #[test]
    fn trash_restore_round_trip_preserves_everything() {
        let mut t = TempDb::new();
        let col = Collection {
            id: ulid::Ulid::new().to_string(),
            name: "Thesis".into(),
            parent_id: None,
        };
        t.db.upsert_collection(&col, 1_700_000_000_000).unwrap();
        let mut item = sample("Restorable Paper", Some("rice"));
        item.doi = Some("10.1000/restore".into());
        item.collections.push(col.id.clone());
        t.db.insert_item(&item).unwrap();
        t.db.set_favorite(&item.id, true).unwrap();
        let note = Note {
            id: ulid::Ulid::new().to_string(),
            item_id: item.id.clone(),
            body: "keep me".into(),
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        };
        t.db.upsert_note(&note).unwrap();
        let chunk_id =
            t.db.insert_chunk(&item.id, 0, "restorable chunk", "[]")
                .unwrap();
        let ann = Annotation {
            id: ulid::Ulid::new().to_string(),
            item_id: item.id.clone(),
            chunk_id: Some(chunk_id),
            page: Some(1),
            bbox: "[[1,2,3,4]]".into(),
            text: "highlight".into(),
            note: String::new(),
            color: None,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        };
        t.db.upsert_annotation(&ann).unwrap();
        let src = t.path.with_extension("pdf");
        std::fs::write(&src, b"%PDF-1.7 fake").unwrap();
        let root = t.path.with_extension("blobstore");
        let (hash, _) = t.db.ingest_blob(&src, &root).unwrap();
        t.db.insert_attachment(&item.id, &hash, "paper.pdf")
            .unwrap();
        t.db.link_blob(&item.id, &hash).unwrap();

        // Trash it.
        t.db.delete_item(&item.id, 1_700_000_010_000).unwrap();

        // Gone from live views, present in the trash with its relations.
        assert!(
            t.db.list_items_keyset(None, 10, &ItemFilter::default())
                .unwrap()
                .items
                .is_empty()
        );
        let searched =
            t.db.list_items_keyset(
                None,
                10,
                &ItemFilter {
                    query: Some("Restorable".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(searched.items.is_empty(), "trashed title must not search");
        let counts = t.db.sidebar_counts().unwrap();
        assert_eq!(counts.all, 0);
        assert_eq!(counts.favorites, 0);
        assert_eq!(counts.collections[0].count, 0);
        assert_eq!(counts.tags[0].count, 0);
        let trash = t.db.list_trashed_items(None, 10).unwrap();
        assert_eq!(trash.items.len(), 1);
        assert_eq!(trash.items[0].id, item.id);
        assert!(trash.items[0].creators.contains("Doe"));
        assert_eq!(trash.items[0].tags, vec!["rice".to_string()]);
        assert_eq!(trash.items[0].updated_at, 1_700_000_010_000);
        assert!(trash.next_cursor.is_none());
        let got = t.db.get_item(&item.id).unwrap().unwrap();
        assert!(got.deleted);
        assert_eq!(got.creators.len(), 1);
        assert_eq!(got.tags, vec!["rice".to_string()]);
        assert_eq!(got.collections, vec![col.id.clone()]);

        // Restore: everything back, op logged.
        let ops_before = t.db.op_log_len().unwrap();
        let entry = t.db.restore_item(&item.id, 1_700_000_020_000).unwrap();
        assert_eq!(entry.op["op"], "restore");
        assert_eq!(t.db.op_log_len().unwrap(), ops_before + 1);
        assert!(t.db.list_trashed_items(None, 10).unwrap().items.is_empty());
        let got = t.db.get_item(&item.id).unwrap().unwrap();
        assert!(!got.deleted);
        assert_eq!(got.creators[0].family_name, "Doe");
        assert_eq!(got.tags, vec!["rice".to_string()]);
        assert_eq!(got.collections, vec![col.id.clone()]);
        assert!(t.db.is_favorite(&item.id).unwrap());
        assert_eq!(t.db.list_notes(&item.id).unwrap().len(), 1);
        assert_eq!(t.db.list_attachments(&item.id).unwrap().len(), 1);
        let anns = t.db.list_annotations(&item.id).unwrap();
        assert_eq!(anns.len(), 1);
        assert_eq!(anns[0].chunk_id, Some(chunk_id));
        assert_eq!(t.db.list_item_chunks(&item.id).unwrap().len(), 1);
        // Searchable by title again (FTS entry re-added by trigger).
        let searched =
            t.db.list_items_keyset(
                None,
                10,
                &ItemFilter {
                    query: Some("Restorable".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(searched.items.len(), 1);
        let counts = t.db.sidebar_counts().unwrap();
        assert_eq!(counts.all, 1);
        assert_eq!(counts.collections[0].count, 1);
        assert_eq!(counts.tags[0].count, 1);

        let _ = std::fs::remove_file(&src);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn permanent_delete_removes_everything_and_only_from_trash() {
        let mut t = TempDb::new();
        let item = sample("Purge Me", Some("gone"));
        t.db.insert_item(&item).unwrap();
        t.db.upsert_note(&Note {
            id: ulid::Ulid::new().to_string(),
            item_id: item.id.clone(),
            body: "bye".into(),
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        })
        .unwrap();

        // A live paper cannot be purged, and a ghost cannot be restored.
        assert!(matches!(
            t.db.delete_item_permanent(&item.id, 1_700_000_001_000),
            Err(DbError::ItemNotTrashed(_))
        ));
        assert!(matches!(
            t.db.restore_item(&item.id, 1_700_000_001_000),
            Err(DbError::ItemNotTrashed(_))
        ));
        assert!(matches!(
            t.db.restore_item("no-such-item", 1_700_000_001_000),
            Err(DbError::ItemNotFound(_))
        ));
        assert!(matches!(
            t.db.delete_item_permanent("no-such-item", 1_700_000_001_000),
            Err(DbError::ItemNotFound(_))
        ));
        assert!(t.db.get_item(&item.id).unwrap().is_some());

        t.db.delete_item(&item.id, 1_700_000_002_000).unwrap();
        let entry =
            t.db.delete_item_permanent(&item.id, 1_700_000_003_000)
                .unwrap();
        assert_eq!(entry.op["op"], "purge");
        assert!(t.db.get_item(&item.id).unwrap().is_none());
        assert!(t.db.list_trashed_items(None, 10).unwrap().items.is_empty());
        assert!(t.db.list_notes(&item.id).unwrap().is_empty());
        // Gone means gone: restoring now is ItemNotFound.
        assert!(matches!(
            t.db.restore_item(&item.id, 1_700_000_004_000),
            Err(DbError::ItemNotFound(_))
        ));
    }

    #[test]
    fn trash_list_pages_most_recent_first() {
        let mut t = TempDb::new();
        let mut ids = Vec::new();
        for i in 0..3 {
            let item = sample(&format!("Trashed {i}"), None);
            t.db.insert_item(&item).unwrap();
            t.db.delete_item(&item.id, 1_700_000_000_000 + i * 1000)
                .unwrap();
            ids.push(item.id);
        }
        let p1 = t.db.list_trashed_items(None, 2).unwrap();
        assert_eq!(p1.items.len(), 2);
        assert_eq!(p1.items[0].id, ids[2]);
        assert_eq!(p1.items[1].id, ids[1]);
        let cursor = p1.next_cursor.clone().unwrap();
        let p2 = t.db.list_trashed_items(Some(&cursor), 2).unwrap();
        assert_eq!(p2.items.len(), 1);
        assert_eq!(p2.items[0].id, ids[0]);
        assert!(p2.next_cursor.is_none());
        assert!(matches!(
            t.db.list_trashed_items(Some("bogus"), 2),
            Err(DbError::InvalidCursor(_))
        ));
    }

    /// Delete/restore/purge converge on a peer through op replay, in
    /// order, and an older upsert replayed after a purge does not
    /// resurrect the paper.
    #[test]
    fn trash_ops_replay_on_a_peer() {
        let mut a = TempDb::new();
        let mut b = TempDb::new();
        let item = sample("Synced Trash", Some("sync"));
        a.db.insert_item(&item).unwrap();
        a.db.delete_item(&item.id, 1_700_000_001_000).unwrap();

        let ops = a.db.read_ops(None, 100).unwrap();
        for op in &ops {
            assert!(b.db.replay_op(op).unwrap());
        }
        let got = b.db.get_item(&item.id).unwrap().unwrap();
        assert!(got.deleted);
        assert_eq!(got.tags, vec!["sync".to_string()], "relations travel");
        assert_eq!(b.db.list_trashed_items(None, 10).unwrap().items.len(), 1);

        // Restore on A, replay just the new op on B.
        let restore = a.db.restore_item(&item.id, 1_700_000_002_000).unwrap();
        assert!(b.db.replay_op(&restore).unwrap());
        assert!(!b.db.get_item(&item.id).unwrap().unwrap().deleted);
        // Replaying it again is an LWW no-op.
        assert!(!b.db.replay_op(&restore).unwrap());

        // Trash + purge on A; B converges to absence.
        let del = a.db.delete_item(&item.id, 1_700_000_003_000).unwrap();
        let purge =
            a.db.delete_item_permanent(&item.id, 1_700_000_004_000)
                .unwrap();
        assert!(b.db.replay_op(&del).unwrap());
        assert!(b.db.replay_op(&purge).unwrap());
        assert!(b.db.get_item(&item.id).unwrap().is_none());

        // The original upsert, replayed late, must not resurrect it.
        assert!(!b.db.replay_op(&ops[0]).unwrap());
        assert!(b.db.get_item(&item.id).unwrap().is_none());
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

    #[test]
    fn vec_extension_loads_and_knns() {
        let mut t = TempDb::new();
        assert!(t.db.vec_enabled(), "sqlite-vec failed to register");

        // Two chunks with orthogonal embeddings; KNN must return the exact match first.
        let ia = scholara_models::Item::new(
            scholara_models::ItemType::Preprint,
            "alpha beta",
            1_700_000_000_000,
        )
        .unwrap();
        let ib = scholara_models::Item::new(
            scholara_models::ItemType::Preprint,
            "gamma delta",
            1_700_000_000_000,
        )
        .unwrap();
        t.db.insert_item(&ia).unwrap();
        t.db.insert_item(&ib).unwrap();
        let c1 = t.db.insert_chunk(&ia.id, 0, "alpha beta", "[]").unwrap();
        let c2 = t.db.insert_chunk(&ib.id, 0, "gamma delta", "[]").unwrap();
        let mut e1 = [0i8; 384];
        e1[0] = 127;
        let mut e2 = [0i8; 384];
        e2[1] = 127;
        t.db.upsert_chunk_vec(c1, &e1).unwrap();
        t.db.upsert_chunk_vec(c2, &e2).unwrap();

        let hits = t.db.knn_chunks(&e1, 2).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0, c1, "exact match must rank first, got {hits:?}");
        assert!(hits[0].1 <= hits[1].1);

        // FTS sees the same chunks.
        let fts = t.db.fts_chunks("alpha", 10).unwrap();
        assert_eq!(fts.len(), 1);
        assert_eq!(fts[0].0, c1);
    }

    #[test]
    fn vec_table_declares_cosine_metric() {
        let t = TempDb::new();
        let sql: Option<String> =
            t.db.conn
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE type='table' AND name='chunks_vec'",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .unwrap();
        assert!(
            sql.as_deref()
                .unwrap_or_default()
                .contains("distance_metric=cosine"),
            "vec0 table must pin the distance metric, got {sql:?}"
        );
    }

    #[test]
    fn upsert_chunk_with_vec_writes_both_atomically() {
        let mut t = TempDb::new();
        let item = sample("Atomic paper", None);
        t.db.insert_item(&item).unwrap();
        let mut e = [0i8; 384];
        e[3] = 127;
        let chunk_id =
            t.db.upsert_chunk_with_vec(&item.id, 0, "atomic chunk text", "[]", &e)
                .unwrap();
        // Both legs of the hybrid search must see the chunk.
        assert_eq!(
            t.db.get_chunk(chunk_id).unwrap().unwrap().2,
            "atomic chunk text"
        );
        let knn = t.db.knn_chunks(&e, 5).unwrap();
        assert_eq!(knn.len(), 1);
        assert_eq!(knn[0].0, chunk_id);
        let fts = t.db.fts_chunks("atomic", 5).unwrap();
        assert_eq!(fts.len(), 1);
        assert_eq!(fts[0].0, chunk_id);
    }

    /// Trash semantics (changed from the old hard-cleanup delete): chunks
    /// and embeddings are PRESERVED so restore is exact, but search must
    /// not surface a trashed paper. Permanent delete removes them.
    #[test]
    fn trash_preserves_chunks_but_hides_them_from_search() {
        let mut t = TempDb::new();
        let item = sample("Doomed paper", None);
        t.db.insert_item(&item).unwrap();
        let mut e = [0i8; 384];
        e[7] = 127;
        let chunk_id =
            t.db.upsert_chunk_with_vec(&item.id, 0, "secret chunk text", "[]", &e)
                .unwrap();
        // The chunk is searchable before the delete.
        assert_eq!(t.db.fts_chunks("secret", 5).unwrap().len(), 1);
        assert_eq!(t.db.knn_chunks(&e, 5).unwrap().len(), 1);

        t.db.delete_item(&item.id, 1_700_000_000_000).unwrap();

        // Preserved for restore...
        assert!(t.db.get_chunk(chunk_id).unwrap().is_some());
        // ...but invisible to both search legs.
        assert!(
            t.db.fts_chunks("secret", 5).unwrap().is_empty(),
            "FTS must not surface a trashed item's chunks"
        );
        if t.db.vec_enabled() {
            assert!(
                t.db.knn_chunks(&e, 5).unwrap().is_empty(),
                "KNN must not surface a trashed item's embeddings"
            );
        }

        // Restore makes it searchable again, embedding included.
        t.db.restore_item(&item.id, 1_700_000_000_001).unwrap();
        assert_eq!(t.db.fts_chunks("secret", 5).unwrap().len(), 1);
        assert_eq!(t.db.knn_chunks(&e, 5).unwrap().len(), 1);

        // Permanent delete (via the trash) removes text + vector for good.
        t.db.delete_item(&item.id, 1_700_000_000_002).unwrap();
        t.db.delete_item_permanent(&item.id, 1_700_000_000_003)
            .unwrap();
        assert!(t.db.get_chunk(chunk_id).unwrap().is_none());
        assert!(t.db.fts_chunks("secret", 5).unwrap().is_empty());
        if t.db.vec_enabled() {
            assert!(t.db.knn_chunks(&e, 5).unwrap().is_empty());
        }
    }

    #[test]
    fn fts_lone_quote_falls_back_instead_of_erroring() {
        let mut t = TempDb::new();
        t.db.insert_item(&sample("Quoted \"paper\"", None)).unwrap();
        // A lone quote produces no FTS tokens — the query must degrade to a
        // LIKE scan instead of raising an FTS5 syntax error.
        let p =
            t.db.list_items_keyset(
                None,
                10,
                &ItemFilter {
                    query: Some("\"".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            p.items.len(),
            1,
            "LIKE fallback should match a title containing a quote"
        );
        // Pure punctuation: still no error, and no match (no title has it).
        let p =
            t.db.list_items_keyset(
                None,
                10,
                &ItemFilter {
                    query: Some("* -".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(p.items.is_empty());
        // A normal query still uses FTS and finds the item.
        let p =
            t.db.list_items_keyset(
                None,
                10,
                &ItemFilter {
                    query: Some("Quoted".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(p.items.len(), 1);
    }

    #[test]
    fn favorite_flag_round_trips_and_counts() {
        let mut t = TempDb::new();
        let a = sample("Starred", None);
        let b = sample("Plain", None);
        t.db.insert_item(&a).unwrap();
        t.db.insert_item(&b).unwrap();
        assert!(!t.db.is_favorite(&a.id).unwrap());
        t.db.set_favorite(&a.id, true).unwrap();
        assert!(t.db.is_favorite(&a.id).unwrap());
        t.db.set_favorite(&a.id, false).unwrap();
        assert!(!t.db.is_favorite(&a.id).unwrap());

        t.db.set_favorite(&a.id, true).unwrap();
        let counts = t.db.sidebar_counts().unwrap();
        assert_eq!(counts.all, 2);
        assert_eq!(counts.favorites, 1);
        // Neither item is in a collection.
        assert_eq!(counts.unfiled, 2);
        // The star is visible in the list projection.
        let p =
            t.db.list_items_keyset(None, 10, &ItemFilter::default())
                .unwrap();
        assert_eq!(p.items.iter().filter(|i| i.is_favorite).count(), 1);
    }

    #[test]
    fn notes_round_trip() {
        let mut t = TempDb::new();
        let item = sample("Noted paper", None);
        t.db.insert_item(&item).unwrap();
        let mut note = Note {
            id: ulid::Ulid::new().to_string(),
            item_id: item.id.clone(),
            body: "# Heading\n\nsome **markdown**".into(),
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        };
        t.db.upsert_note(&note).unwrap();
        let notes = t.db.list_notes(&item.id).unwrap();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].body.contains("markdown"));

        // Update in place.
        note.body = "edited".into();
        note.updated_at = 1_700_000_001_000;
        t.db.upsert_note(&note).unwrap();
        let notes = t.db.list_notes(&item.id).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].body, "edited");

        assert!(t.db.delete_note(&note.id).unwrap());
        assert!(t.db.list_notes(&item.id).unwrap().is_empty());
    }

    #[test]
    fn annotations_round_trip() {
        let mut t = TempDb::new();
        let item = sample("Annotated paper", None);
        t.db.insert_item(&item).unwrap();
        let ann = Annotation {
            id: ulid::Ulid::new().to_string(),
            item_id: item.id.clone(),
            chunk_id: None,
            page: Some(3),
            bbox: "[[10,20,30,40]]".into(),
            text: "highlighted span".into(),
            note: "why this matters".into(),
            color: Some("#ffcc00".into()),
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        };
        t.db.upsert_annotation(&ann).unwrap();
        let anns = t.db.list_annotations(&item.id).unwrap();
        assert_eq!(anns.len(), 1);
        assert_eq!(anns[0].page, Some(3));
        assert_eq!(anns[0].text, "highlighted span");
        assert!(t.db.delete_annotation(&ann.id).unwrap());
        assert!(t.db.list_annotations(&item.id).unwrap().is_empty());
    }

    #[test]
    fn list_item_chunks_returns_them_oldest_first() {
        let mut t = TempDb::new();
        let item = sample("Chunked paper", None);
        t.db.insert_item(&item).unwrap();
        let c1 = t.db.insert_chunk(&item.id, 0, "first chunk", "[]").unwrap();
        let c2 =
            t.db.insert_chunk(&item.id, 1, "second chunk", "[[1,2,3,4]]")
                .unwrap();
        // Another item's chunks must not leak in.
        let other = sample("Other paper", None);
        t.db.insert_item(&other).unwrap();
        t.db.insert_chunk(&other.id, 0, "not this item", "[]")
            .unwrap();

        let chunks = t.db.list_item_chunks(&item.id).unwrap();
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].chunk_id, c1);
        assert_eq!(chunks[0].text, "first chunk");
        assert_eq!(chunks[1].chunk_id, c2);
        assert_eq!(chunks[1].idx, 1);
        assert_eq!(chunks[1].bbox, "[[1,2,3,4]]");
        assert!(t.db.list_item_chunks("no-such-item").unwrap().is_empty());
    }

    #[test]
    fn hlc_resumes_past_corrupt_entry() {
        // A corrupt op_log row must not poison the clock: MAX() is a
        // lexicographic MAX over TEXT, so a garbage row can win it.
        let t = TempDb::new();
        t.db.conn
            .execute(
                "INSERT INTO op_log (hlc, node_id, entity, entity_id, op, ts)
                 VALUES ('9999999999999999-999999-x', 'x', 'items', 'i', '{}', 0)",
                [],
            )
            .unwrap();
        // Reopening must not adopt the absurd timestamp.
        let st = HlcState::from_max_hlc(&t.db.conn).unwrap();
        assert!(
            st.last_ms <= now_ms() + MAX_CLOCK_SKEW_MS,
            "clock adopted a corrupt entry: {}",
            st.last_ms
        );
    }

    #[test]
    fn attachment_insert_and_list_roundtrip() {
        let mut t = TempDb::new();
        let item = sample("Attached paper", None);
        let other = sample("Unattached paper", None);
        t.db.insert_item(&item).unwrap();
        t.db.insert_item(&other).unwrap();

        // The `blob_hash` foreign key is enforced — the blob must exist.
        let src = t.path.with_extension("pdf");
        std::fs::write(&src, b"%PDF-1.7 hello").unwrap();
        let root = t.path.with_extension("blobstore");
        let (hash, _created) = t.db.ingest_blob(&src, &root).unwrap();

        let att =
            t.db.insert_attachment(&item.id, &hash, "paper.pdf")
                .unwrap();
        assert_eq!(att.item_id, item.id);
        assert_eq!(att.blob_hash.as_deref(), Some(hash.as_str()));
        assert_eq!(att.filename, "paper.pdf");

        let list = t.db.list_attachments(&item.id).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0], att);

        // Another item has no attachments.
        assert!(t.db.list_attachments(&other.id).unwrap().is_empty());

        let _ = std::fs::remove_file(&src);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sort_orders_are_stable_across_pages() {
        let mut t = TempDb::new();
        // Two items share a title and two share a year, so the `i.id`
        // tie-break is exercised on every order.
        let rows: [(&str, Option<i32>); 6] = [
            ("beta", Some(2020)),
            ("Alpha", Some(2021)),
            ("beta", Some(2021)),
            ("gamma", None),
            ("Alpha", Some(2019)),
            ("delta", Some(2020)),
        ];
        let mut items: Vec<(String, String, Option<i32>)> = Vec::new();
        for (title, year) in rows {
            let mut it = Item::new(ItemType::JournalArticle, title, 1_700_000_000_000).unwrap();
            it.year = year;
            items.push((it.id.clone(), it.title.clone(), it.year));
            t.db.insert_item(&it).unwrap();
        }

        let mut by_id_asc = items.clone();
        by_id_asc.sort_by(|a, b| a.0.cmp(&b.0));
        let mut by_id_desc = items.clone();
        by_id_desc.sort_by(|a, b| b.0.cmp(&a.0));
        let mut by_year_desc = items.clone();
        by_year_desc.sort_by(|a, b| {
            b.2.unwrap_or(0)
                .cmp(&a.2.unwrap_or(0))
                .then_with(|| b.0.cmp(&a.0))
        });
        let mut by_title = items.clone();
        by_title.sort_by(|a, b| {
            a.1.to_ascii_lowercase()
                .cmp(&b.1.to_ascii_lowercase())
                .then_with(|| a.0.cmp(&b.0))
        });

        for (sort, expected) in [
            (ItemSort::AddedOldest, by_id_asc),
            (ItemSort::AddedNewest, by_id_desc),
            (ItemSort::YearNewest, by_year_desc),
            (ItemSort::TitleAz, by_title),
        ] {
            let f = ItemFilter {
                sort,
                ..Default::default()
            };
            let mut seen: Vec<String> = Vec::new();
            let mut cursor: Option<String> = None;
            for _ in 0..10 {
                let page = t.db.list_items_keyset(cursor.as_deref(), 2, &f).unwrap();
                seen.extend(page.items.iter().map(|i| i.id.clone()));
                match page.next_cursor {
                    Some(c) => cursor = Some(c),
                    None => break,
                }
            }
            let expected: Vec<String> = expected.into_iter().map(|e| e.0).collect();
            assert_eq!(seen, expected, "wrong order for {sort:?}");
            let mut uniq = seen.clone();
            uniq.sort();
            uniq.dedup();
            assert_eq!(uniq.len(), seen.len(), "duplicate row for {sort:?}");
        }
    }

    #[test]
    fn invalid_cursor_is_rejected() {
        let t = TempDb::new();
        for sort in [
            ItemSort::AddedOldest,
            ItemSort::AddedNewest,
            ItemSort::YearNewest,
            ItemSort::TitleAz,
        ] {
            let err =
                t.db.list_items_keyset(
                    Some("not-a-cursor"),
                    10,
                    &ItemFilter {
                        sort,
                        ..Default::default()
                    },
                )
                .unwrap_err();
            assert!(
                matches!(err, DbError::InvalidCursor(_)),
                "sort {sort:?} accepted a bogus cursor"
            );
        }
        // A composite cursor needs both parts.
        let year = ItemFilter {
            sort: ItemSort::YearNewest,
            ..Default::default()
        };
        assert!(matches!(
            t.db.list_items_keyset(Some("2024"), 10, &year).unwrap_err(),
            DbError::InvalidCursor(_)
        ));
        assert!(matches!(
            t.db.list_items_keyset(Some("2024|not-a-ulid"), 10, &year)
                .unwrap_err(),
            DbError::InvalidCursor(_)
        ));
        let title = ItemFilter {
            sort: ItemSort::TitleAz,
            ..Default::default()
        };
        assert!(matches!(
            t.db.list_items_keyset(Some("Title|not-a-ulid"), 10, &title)
                .unwrap_err(),
            DbError::InvalidCursor(_)
        ));
    }

    #[test]
    fn blob_path_matches_ingest_blob() {
        let mut t = TempDb::new();
        let src = t.path.with_extension("pdf");
        std::fs::write(&src, b"%PDF-1.7 hello").unwrap();
        let root = t.path.with_extension("blobstore");
        let (hash, _created) = t.db.ingest_blob(&src, &root).unwrap();
        let path = LibraryDb::blob_path(&root, &hash);
        assert_eq!(
            path,
            root.join(&hash[..2])
                .join(&hash[2..4])
                .join(format!("{hash}.pdf"))
        );
        assert!(path.exists(), "blob_path must point at the ingested file");
        // A hash too short to split must not panic.
        assert_eq!(LibraryDb::blob_path(&root, "ab"), root.join("ab.pdf"));
        let _ = std::fs::remove_file(&src);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The search box promises "papers, authors, tags", so the query has to
    /// reach every one of those places — not just the title.
    #[test]
    fn search_covers_abstract_authors_and_tags() {
        let mut t = TempDb::new();

        let mut target = sample("A Neutral Title", Some("rice"));
        target.creators = vec![Creator {
            id: ulid::Ulid::new().to_string(),
            given_name: "Rahman".into(),
            family_name: "Chowdhury".into(),
            role: "author".into(),
        }];
        target.abstract_text = Some("Assesses salinity intrusion in coastal polders.".into());
        t.db.insert_item(&target).unwrap();

        // A second paper that must NOT match any of the three queries.
        t.db.insert_item(&sample("Cooking Basics", Some("food")))
            .unwrap();

        let hits = |q: &str| -> Vec<String> {
            let f = ItemFilter {
                query: Some(q.into()),
                ..Default::default()
            };
            t.db.list_items_keyset(None, 10, &f)
                .unwrap()
                .items
                .into_iter()
                .map(|i| i.title)
                .collect()
        };

        // By title (the FTS path).
        assert_eq!(hits("neutral"), vec!["A Neutral Title".to_string()]);
        // By author family name.
        assert_eq!(hits("chowdhury"), vec!["A Neutral Title".to_string()]);
        // By author given name.
        assert_eq!(hits("rahman"), vec!["A Neutral Title".to_string()]);
        // By tag.
        assert_eq!(hits("rice"), vec!["A Neutral Title".to_string()]);
        // By a word that only appears in the abstract.
        assert_eq!(hits("salinity"), vec!["A Neutral Title".to_string()]);
        // A term that is in none of them matches nothing.
        assert!(hits("nonexistentterm").is_empty());
        // A `%` in the query stays literal — it must not match everything.
        assert!(hits("%").is_empty());
    }
    #[test]
    fn merge_items_keeps_best_of_both() {
        let mut t = TempDb::new();
        let db = &mut t.db;
        let mut keep = sample("Same Paper", None);
        keep.doi = Some("10.1000/same".into());
        keep.tags = vec!["keep-tag".into()];
        let mut drop = sample("Same Paper", None);
        drop.doi = Some("10.1000/same".into());
        drop.container_title = Some("Journal of Examples".into());
        drop.volume = Some("12".into());
        drop.tags = vec!["drop-tag".into()];
        db.insert_item(&keep).unwrap();
        db.insert_item(&drop).unwrap();
        db.upsert_note(&Note {
            id: ulid::Ulid::new().to_string(),
            item_id: drop.id.clone(),
            body: "a note".into(),
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();
        db.set_favorite(&drop.id, true).unwrap();
        db.upsert_annotation(&Annotation {
            id: ulid::Ulid::new().to_string(),
            item_id: drop.id.clone(),
            chunk_id: None,
            page: Some(1),
            bbox: "[[1,2,3,4]]".into(),
            text: "highlight".into(),
            note: String::new(),
            color: None,
            created_at: 1,
            updated_at: 1,
        })
        .unwrap();
        let src = t.path.with_extension("merge.pdf");
        std::fs::write(&src, b"%PDF-1.4 merge fake").unwrap();
        let root = t.path.with_extension("merge-blobstore");
        let (hash, _) = db.ingest_blob(&src, &root).unwrap();
        db.insert_attachment(&drop.id, &hash, "merge.pdf").unwrap();

        let merged = db.merge_items(&keep.id, &drop.id, 2_000).unwrap();
        assert_eq!(
            merged.container_title.as_deref(),
            Some("Journal of Examples")
        );
        assert_eq!(merged.volume.as_deref(), Some("12"));
        assert!(merged.tags.contains(&"keep-tag".to_owned()));
        assert!(merged.tags.contains(&"drop-tag".to_owned()));
        // The note moved, the duplicate is trashed, one live copy remains.
        assert_eq!(db.list_notes(&keep.id).unwrap().len(), 1);
        // The gained star and the moved note emit sync ops (issue
        // #33), so a peer converges on the merge, not just the trash.
        assert!(db.is_favorite(&keep.id).unwrap());
        let ops = db.read_ops(None, 5000).unwrap();
        assert!(ops.iter().any(|op| op.entity == "item_favorites"
            && op.entity_id == keep.id
            && op.op["favorite"] == true));
        assert!(
            ops.iter()
                .any(|op| op.entity == "notes" && op.op["item_id"] == keep.id.as_str())
        );
        // Moved annotation + attachment re-emit under the kept
        // record too (issue #33 remainder).
        assert_eq!(db.list_annotations(&keep.id).unwrap().len(), 1);
        assert_eq!(db.list_attachments(&keep.id).unwrap().len(), 1);
        assert!(
            ops.iter()
                .any(|op| op.entity == "annotations" && op.op["item_id"] == keep.id.as_str())
        );
        assert!(
            ops.iter()
                .any(|op| op.entity == "attachments" && op.op["item_id"] == keep.id.as_str())
        );
        let _ = std::fs::remove_file(&src);
        let _ = std::fs::remove_dir_all(&root);
        assert!(db.get_item(&drop.id).unwrap().unwrap().deleted);
        assert!(db.find_duplicates().unwrap().is_empty());
        assert!(db.merge_items(&keep.id, &keep.id, 3_000).is_err());
    }
    #[test]
    fn reading_queue_orders_by_priority_and_remembers_page() {
        let mut t = TempDb::new();
        let low = sample("Low Priority Paper", None);
        let high = sample("High Priority Paper", None);
        let done = sample("Finished Paper", None);
        for item in [&low, &high, &done] {
            t.db.insert_item(item).unwrap();
        }
        t.db.set_reading_state(&low.id, Some("unread"), Some(1))
            .unwrap();
        t.db.set_reading_state(&high.id, Some("reading"), Some(3))
            .unwrap();
        t.db.set_reading_state(&done.id, Some("read"), Some(3))
            .unwrap();
        t.db.set_last_read_page(&high.id, 7).unwrap();
        assert!(
            t.db.set_reading_state(&high.id, Some("bogus"), None)
                .is_err()
        );
        let filter = ItemFilter {
            reading_statuses: vec!["unread".into(), "reading".into()],
            sort: ItemSort::PriorityQueue,
            ..Default::default()
        };
        let page = t.db.list_items_keyset(None, 10, &filter).unwrap();
        assert_eq!(
            page.items
                .iter()
                .map(|i| i.title.as_str())
                .collect::<Vec<_>>(),
            vec!["High Priority Paper", "Low Priority Paper"]
        );
        assert_eq!(page.items[0].reading_status, "reading");
        assert_eq!(
            t.db.reading_state(&high.id).unwrap(),
            Some(("reading".into(), 3, Some(7)))
        );
        assert_eq!(t.db.sidebar_counts().unwrap().reading_queue, 2);
    }
    #[test]
    fn related_items_link_unlink_trash_and_sync() {
        let mut t = TempDb::new();
        let a = sample("Alpha Paper", None);
        let b = sample("Beta Paper", None);
        let c = sample("Gamma Paper", None);
        for item in [&a, &b, &c] {
            t.db.insert_item(item).unwrap();
        }
        assert!(t.db.link_items(&a.id, &a.id, 1).is_err());
        t.db.link_items(&b.id, &a.id, 2).unwrap();
        t.db.link_items(&a.id, &c.id, 3).unwrap();
        assert_eq!(
            t.db.list_related(&a.id)
                .unwrap()
                .iter()
                .map(|i| i.title.as_str())
                .collect::<Vec<_>>(),
            vec!["Beta Paper", "Gamma Paper"]
        );
        assert_eq!(t.db.list_related(&b.id).unwrap()[0].id, a.id);
        t.db.delete_item(&c.id, 4).unwrap();
        assert_eq!(t.db.list_related(&a.id).unwrap().len(), 1);
        t.db.restore_item(&c.id, 5).unwrap();
        assert_eq!(t.db.list_related(&a.id).unwrap().len(), 2);
        t.db.unlink_items(&a.id, &b.id, 6).unwrap();
        assert_eq!(t.db.list_related(&a.id).unwrap()[0].id, c.id);
        let ops = t.db.read_ops(None, 5000).unwrap();
        let mut peer = TempDb::new();
        for op in &ops {
            peer.db.replay_op(op).unwrap();
        }
        assert_eq!(
            peer.db
                .list_related(&a.id)
                .unwrap()
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            vec![c.id.as_str()]
        );
        assert!(peer.db.list_related(&b.id).unwrap().is_empty());
    }

    fn col(name: &str, parent_id: Option<&str>) -> Collection {
        Collection {
            id: ulid::Ulid::new().to_string(),
            name: name.into(),
            parent_id: parent_id.map(str::to_owned),
        }
    }

    #[test]
    fn multi_tag_filter_all_any_and_keyset_pagination() {
        let mut t = TempDb::new();
        // (title, tags): both, ml-only, vision-only, both again, neither.
        let specs: Vec<(&str, Vec<&str>)> = vec![
            ("Both One", vec!["ml", "vision"]),
            ("Ml Only", vec!["ml"]),
            ("Vision Only", vec!["vision"]),
            ("Both Two", vec!["ml", "vision", "nlp"]),
            ("Neither", vec!["food"]),
        ];
        for (title, tags) in &specs {
            let mut item = sample(title, None);
            item.tags = tags.iter().map(|t| t.to_string()).collect();
            t.db.insert_item(&item).unwrap();
        }
        let titles = |db: &LibraryDb, filter: &ItemFilter| {
            db.list_items_keyset(None, 10, filter)
                .unwrap()
                .items
                .iter()
                .map(|i| i.title.clone())
                .collect::<Vec<_>>()
        };
        let all = ItemFilter {
            tags: vec!["ml".into(), "vision".into()],
            tag_mode: SearchMatchMode::All,
            ..Default::default()
        };
        assert_eq!(titles(&t.db, &all), vec!["Both One", "Both Two"]);
        let any = ItemFilter {
            tag_mode: SearchMatchMode::Any,
            ..all.clone()
        };
        // ULID ids are not guaranteed to preserve insertion order
        // (items inserted in the same millisecond can have ids in
        // any order), so compare the tag-filtered sets, not their
        // sequence.
        let mut expected_any = vec!["Both One", "Ml Only", "Vision Only", "Both Two"];
        expected_any.sort();
        let mut actual_any = titles(&t.db, &any);
        actual_any.sort();
        assert_eq!(actual_any, expected_any);
        // Legacy single tag merges with the list.
        let legacy = ItemFilter {
            tag: Some("ml".into()),
            tags: vec!["vision".into()],
            ..Default::default()
        };
        assert_eq!(titles(&t.db, &legacy), vec!["Both One", "Both Two"]);
        // Keyset pagination walks the any-filter without repeats/gaps.
        let mut seen = Vec::new();
        let mut cursor = None;
        loop {
            let page = t.db.list_items_keyset(cursor.as_deref(), 2, &any).unwrap();
            seen.extend(page.items.iter().map(|i| i.title.clone()));
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        let mut expected_seen = vec!["Both One", "Ml Only", "Vision Only", "Both Two"];
        expected_seen.sort();
        let mut actual_seen = seen;
        actual_seen.sort();
        assert_eq!(actual_seen, expected_seen);
    }

    #[test]
    fn subcollections_tree_counts_recursive_list_and_safe_delete() {
        let mut t = TempDb::new();
        let root = col("Root", None);
        let child = col("Child", Some(&root.id));
        let grandchild = col("Grandchild", Some(&child.id));
        for c in [&root, &child, &grandchild] {
            t.db.upsert_collection(c, 1_700_000_000_000).unwrap();
        }
        // Cycle / self-parent / missing parent / blank name all refuse.
        let mut cyclic = root.clone();
        cyclic.parent_id = Some(grandchild.id.clone());
        assert!(matches!(
            t.db.upsert_collection(&cyclic, 1),
            Err(DbError::InvalidCollection(_))
        ));
        let selfish = Collection {
            parent_id: Some(child.id.clone()),
            ..child.clone()
        };
        assert!(t.db.upsert_collection(&selfish, 1).is_err());
        assert!(
            t.db.upsert_collection(&col("Orphan", Some("nope")), 1)
                .is_err()
        );
        assert!(t.db.upsert_collection(&col("  ", None), 1).is_err());

        // One paper per level, plus one filed in both root and grandchild.
        let mut ids = Vec::new();
        for (title, cols) in [
            ("Root Paper", vec![root.id.clone()]),
            ("Child Paper", vec![child.id.clone()]),
            ("Grandchild Paper", vec![grandchild.id.clone()]),
            ("Shared Paper", vec![root.id.clone(), grandchild.id.clone()]),
        ] {
            let mut item = sample(title, None);
            item.collections = cols;
            t.db.insert_item(&item).unwrap();
            ids.push(item.id);
        }
        // Selecting the root shows the whole subtree, each paper once.
        let page =
            t.db.list_items_keyset(
                None,
                10,
                &ItemFilter {
                    collection_id: Some(root.id.clone()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(page.items.len(), 4);
        // Own vs rollup counts (shared paper counted once in rollup).
        let counts = t.db.sidebar_counts().unwrap();
        let by_id = |id: &str| {
            counts
                .collections
                .iter()
                .find(|c| c.collection_id == id)
                .unwrap()
        };
        assert_eq!(
            (by_id(&root.id).count, by_id(&root.id).rollup_count),
            (2, 4)
        );
        assert_eq!(
            (by_id(&child.id).count, by_id(&child.id).rollup_count),
            (1, 3)
        );
        assert_eq!(by_id(&grandchild.id).rollup_count, 2);
        // A saved search naming the root is recursive too.
        let search = SavedSearch::new(
            "In Root",
            SearchMatchMode::All,
            vec![SearchCondition::parse("collection:is:Root").unwrap()],
            1_700_000_000_000,
        )
        .unwrap();
        assert_eq!(t.db.saved_search_count(&search).unwrap(), 4);

        // Deleting the middle: grandchild moves up to root, papers stay,
        // the child paper is unfiled but alive.
        t.db.delete_collection(&child.id, 1_700_000_000_001)
            .unwrap();
        let cols = t.db.list_collections().unwrap();
        let moved = cols.iter().find(|c| c.id == grandchild.id).unwrap();
        assert_eq!(moved.parent_id.as_deref(), Some(root.id.as_str()));
        assert!(!cols.iter().any(|c| c.id == child.id));
        for id in &ids {
            assert!(t.db.get_item(id).unwrap().is_some());
        }
        assert_eq!(
            t.db.get_item(&ids[1]).unwrap().unwrap().collections,
            Vec::<String>::new()
        );
    }

    #[test]
    fn subcollection_tree_and_delete_sync_to_a_peer() {
        let mut t = TempDb::new();
        let root = col("Root", None);
        let child = col("Child", Some(&root.id));
        let grandchild = col("Grandchild", Some(&child.id));
        for c in [&root, &child, &grandchild] {
            t.db.upsert_collection(c, 1_700_000_000_000).unwrap();
        }
        let mut item = sample("Filed Deep", None);
        item.collections = vec![grandchild.id.clone()];
        t.db.insert_item(&item).unwrap();

        // Whole tree converges on a fresh library.
        let ops = t.db.read_ops(None, 5000).unwrap();
        let mut peer = TempDb::new();
        for op in &ops {
            peer.db.replay_op(op).unwrap();
        }
        assert_eq!(
            peer.db.list_collections().unwrap(),
            t.db.list_collections().unwrap()
        );
        assert_eq!(
            peer.db
                .list_items_keyset(
                    None,
                    10,
                    &ItemFilter {
                        collection_id: Some(root.id.clone()),
                        ..Default::default()
                    },
                )
                .unwrap()
                .items
                .len(),
            1
        );

        // Deleting the middle collection syncs: grandchild reparents to
        // root on the peer too, and the paper survives there.
        t.db.delete_collection(&child.id, 1_700_000_000_001)
            .unwrap();
        let new_ops = t.db.read_ops(None, 5000).unwrap();
        for op in new_ops.iter().skip(ops.len()) {
            peer.db.replay_op(op).unwrap();
        }
        assert_eq!(
            peer.db.list_collections().unwrap(),
            t.db.list_collections().unwrap()
        );
        let moved = peer
            .db
            .list_collections()
            .unwrap()
            .into_iter()
            .find(|c| c.id == grandchild.id)
            .unwrap();
        assert_eq!(moved.parent_id.as_deref(), Some(root.id.as_str()));
        assert!(peer.db.get_item(&item.id).unwrap().is_some());
    }

    #[test]
    fn alpha_library_without_parent_id_upgrades_in_place() {
        // A collections table from before parent_id existed: opening the
        // library adds the column, keeps the row as top-level, and then
        // accepts subcollections under it.
        let n = N.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "scholara-alpha-collections-{}-{n}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE collections (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL,
                    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
                 INSERT INTO collections VALUES
                    ('01ARZ3NDEKTSV4RRFFQ69G5FAV','Old Collection',1,1);",
            )
            .unwrap();
        }
        let mut db = LibraryDb::open_rw(&path).unwrap();
        let cols = db.list_collections().unwrap();
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].name, "Old Collection");
        assert_eq!(cols[0].parent_id, None);
        let child = col("New Child", Some(&cols[0].id));
        db.upsert_collection(&child, 1_700_000_000_000).unwrap();
        assert_eq!(db.list_collections().unwrap().len(), 2);
        drop(db);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
    }
}
