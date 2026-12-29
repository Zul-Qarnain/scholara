//! Zotero interchange import (Spec 01 AT1): reads a `zotero.sqlite` EAV
//! schema + `storage/` dir into normalized `Item`s, ingests PDF blobs
//! content-addressed with BLAKE3 dedup, and commits one atomic batch.
//!
//! Defensive by design: table/column presence is probed via `sqlite_master`
//! and `PRAGMA table_info`, so variant Zotero schemas import what they can
//! and report the rest in [`ImportReport`] instead of failing.

use super::{ImportReport, IngestError, ZoteroImporter};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use scholara_models::{Creator, Item, ItemType};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// SQLite-backed Zotero importer.
pub struct ZoteroSqliteImporter;

fn has_table(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![table],
        |_| Ok(1i32),
    )
    .optional()
    .map(|r| r.is_some())
    .unwrap_or(false)
}

fn has_column(conn: &Connection, table: &str, col: &str) -> bool {
    conn.prepare(&format!("SELECT {col} FROM {table} LIMIT 0"))
        .is_ok()
}

fn table_first_present(conn: &Connection, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find(|n| has_table(conn, n))
        .map(|s| s.to_string())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn zotero_type(t: &str) -> ItemType {
    match t {
        "journalArticle" => ItemType::JournalArticle,
        "conferencePaper" => ItemType::ConferencePaper,
        "book" => ItemType::Book,
        "bookSection" => ItemType::BookSection,
        "thesis" => ItemType::Thesis,
        "report" => ItemType::Report,
        "webpage" => ItemType::WebPage,
        "preprint" => ItemType::Preprint,
        "attachment" => ItemType::Attachment,
        "note" => ItemType::Note,
        other => ItemType::Other(format!("zotero:{other}")),
    }
}

fn year_of(date: Option<&str>) -> Option<i32> {
    date.and_then(|d| d.get(..4)).and_then(|y| y.parse().ok())
}

/// Tags whose markup ends a line of text; they become a space so paragraphs
/// do not run together once the tags are dropped.
const BLOCK_TAGS: [&str; 8] = ["p", "br", "div", "li", "ul", "ol", "h1", "h2"];

/// Strip Zotero's HTML markup from a field value, leaving plain text.
///
/// Zotero stores `abstractNote` as HTML (e.g. `<p>Hello</p>`). This removes
/// tags, decodes the handful of common entities (`&amp;` `&lt;` `&gt;`
/// `&quot;` `&#39;` `&nbsp;`), and collapses whitespace runs into a single
/// space. Limitation: the tag matcher is a hand-written scanner, so a bare
/// `<` or `>` in ordinary prose that happens to look like a tag is dropped
/// together with the text between the angle brackets.
fn html_to_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if !after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
            // Not a tag opening: keep the '<' as ordinary text.
            out.push('<');
            rest = after;
            continue;
        }
        let Some(end) = after.find('>') else {
            // Unterminated tag: keep the remainder as ordinary text.
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let tag = &after[..end];
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if BLOCK_TAGS.contains(&name.as_str()) {
            out.push(' ');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);

    // Entities are decoded after tag stripping so `&lt;p&gt;` stays literal.
    let mut decoded = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(pos) = rest.find('&') {
        decoded.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let Some(semi) = rest.find(';') else {
            decoded.push('&');
            rest = &rest[1..];
            continue;
        };
        let replacement = match &rest[1..semi] {
            "amp" => Some("&"),
            "lt" => Some("<"),
            "gt" => Some(">"),
            "quot" => Some("\""),
            "#39" => Some("'"),
            "nbsp" => Some(" "),
            _ => None,
        };
        match replacement {
            Some(text) => {
                decoded.push_str(text);
                rest = &rest[semi + 1..];
            }
            None => {
                decoded.push('&');
                rest = &rest[1..];
            }
        }
    }
    decoded.push_str(rest);

    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Collect `(itemID, tag)` rows tolerantly (any row failure skips the row).
fn collect_pairs(conn: &Connection, sql: &str) -> Vec<(i64, String)> {
    let Ok(mut stmt) = conn.prepare(sql) else {
        return Vec::new();
    };
    stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map(|it| it.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

impl ZoteroImporter for ZoteroSqliteImporter {
    fn import(
        zotero_sqlite_path: &Path,
        zotero_storage_dir: &Path,
        target_db: &mut scholara_db::LibraryDb,
        storage_root: &Path,
    ) -> Result<ImportReport, IngestError>
    where
        Self: Sized,
    {
        let mut report = ImportReport {
            items_imported: 0,
            blobs_deduped: 0,
            skipped: 0,
            errors: vec![],
        };
        let conn =
            Connection::open_with_flags(zotero_sqlite_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|e| IngestError::Unsupported(format!("open zotero.sqlite: {e}")))?;

        for req in ["items", "itemData", "itemDataValues", "fields"] {
            if !has_table(&conn, req) {
                return Err(IngestError::Unsupported(format!(
                    "zotero.sqlite missing table {req}"
                )));
            }
        }

        // Type + field dictionaries.
        let mut types = HashMap::new();
        if has_table(&conn, "itemTypes") {
            for (id, name) in collect_pairs(&conn, "SELECT itemTypeID, typeName FROM itemTypes") {
                let _ = id;
                let _ = name;
            }
            // itemTypeID is numeric while names are strings; re-read raw.
            if let Ok(mut stmt) = conn.prepare("SELECT itemTypeID, typeName FROM itemTypes") {
                for row in stmt
                    .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                    .map(|it| it.filter_map(Result::ok).collect::<Vec<_>>())
                    .unwrap_or_default()
                {
                    types.insert(row.0, row.1);
                }
            }
        }
        let mut fields = HashMap::new();
        for (id, name) in collect_pairs(&conn, "SELECT fieldID, fieldName FROM fields") {
            let _ = (id, name);
        }
        if let Ok(mut stmt) = conn.prepare("SELECT fieldID, fieldName FROM fields") {
            for row in stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map(|it| it.filter_map(Result::ok).collect::<Vec<_>>())
                .unwrap_or_default()
            {
                fields.insert(row.0, row.1);
            }
        }

        // Item rows (skip trash when the table exists).
        let trash: HashSet<i64> = if has_table(&conn, "deletedItems") {
            conn.prepare("SELECT itemID FROM deletedItems")
                .and_then(|mut s| {
                    s.query_map([], |r| r.get(0))?
                        .collect::<Result<HashSet<_>, _>>()
                })
                .unwrap_or_default()
        } else {
            HashSet::new()
        };
        let type_col = if has_column(&conn, "items", "itemTypeID") {
            "itemTypeID"
        } else {
            "itemType"
        };
        let mut stmt = conn
            .prepare(&format!("SELECT itemID, {type_col} FROM items"))
            .map_err(|e| IngestError::Unsupported(e.to_string()))?;
        let item_rows: Vec<(i64, String)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, String>(1)
                        .or_else(|_| r.get::<_, i64>(1).map(|v| v.to_string()))?,
                ))
            })
            .map_err(|e| IngestError::Unsupported(e.to_string()))?
            .filter_map(Result::ok)
            .filter(|(id, _)| !trash.contains(id))
            .collect();

        // Field values per item: (itemID, fieldName) -> value.
        let mut values: HashMap<(i64, String), String> = HashMap::new();
        {
            let mut stmt = conn
                .prepare("SELECT d.itemID, d.fieldID, v.value FROM itemData d JOIN itemDataValues v ON v.valueID = d.valueID")
                .map_err(|e| IngestError::Unsupported(e.to_string()))?;
            let rows: Vec<(i64, i64, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(|e| IngestError::Unsupported(e.to_string()))?
                .filter_map(Result::ok)
                .collect();
            for (item, fid, val) in rows {
                if let Some(name) = fields.get(&fid) {
                    values.insert((item, name.clone()), val);
                }
            }
        }
        let field = |id: i64, name: &str| values.get(&(id, name.to_owned())).cloned();

        // Creators in stated order.
        let mut creators: HashMap<i64, Vec<Creator>> = HashMap::new();
        if has_table(&conn, "itemCreators") && has_table(&conn, "creators") {
            let order_col = if has_column(&conn, "itemCreators", "orderIndex") {
                "orderIndex"
            } else {
                "creatorID"
            };
            let q = format!(
                "SELECT ic.itemID, c.firstName, c.lastName FROM itemCreators ic
                 JOIN creators c ON c.creatorID = ic.creatorID ORDER BY ic.itemID, ic.{order_col}"
            );
            if let Ok(mut stmt) = conn.prepare(&q) {
                let rows: Vec<(i64, String, String)> = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .map(|it| it.filter_map(Result::ok).collect())
                    .unwrap_or_default();
                for (item, first, last) in rows {
                    creators.entry(item).or_default().push(Creator {
                        id: ulid::Ulid::new().to_string(),
                        given_name: first,
                        family_name: last,
                        role: "author".into(),
                    });
                }
            }
        }

        // Tags.
        let mut tags: HashMap<i64, Vec<String>> = HashMap::new();
        if has_table(&conn, "tags")
            && let Some(link) = table_first_present(&conn, &["itemTags", "item_tags"])
        {
            let q =
                format!("SELECT l.itemID, t.name FROM {link} l JOIN tags t ON t.tagID = l.tagID");
            for (item, tag) in collect_pairs(&conn, &q) {
                tags.entry(item).or_default().push(tag);
            }
        }

        // Collections (+ item links resolved through generated ULIDs).
        let mut item_cols: HashMap<i64, Vec<String>> = HashMap::new();
        if has_table(&conn, "collections") {
            let mut col_ids: HashMap<i64, String> = HashMap::new();
            let col_q = "SELECT collectionID, collectionName FROM collections";
            if let Ok(mut stmt) = conn.prepare(col_q) {
                let rows: Vec<(i64, String)> = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map(|it| it.filter_map(Result::ok).collect())
                    .unwrap_or_default();
                for (cid, name) in rows {
                    let col = scholara_models::Collection {
                        id: ulid::Ulid::new().to_string(),
                        name,
                        parent_id: None, // v0: tree flattening is out of scope
                    };
                    let entry = target_db
                        .upsert_collection(&col, now_ms())
                        .map_err(IngestError::Db)?;
                    let _ = entry;
                    col_ids.insert(cid, col.id.clone());
                }
            }
            if let Some(link) = table_first_present(
                &conn,
                &["collectionsToItems", "collectionItems", "itemCollections"],
            ) {
                let q = format!("SELECT collectionID, itemID FROM {link}");
                if let Ok(mut stmt) = conn.prepare(&q) {
                    let rows: Vec<(i64, i64)> = stmt
                        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                        .map(|it| it.filter_map(Result::ok).collect())
                        .unwrap_or_default();
                    for (cid, item) in rows {
                        if let Some(uid) = col_ids.get(&cid) {
                            item_cols.entry(item).or_default().push(uid.clone());
                        }
                    }
                }
            }
        }

        // Attachments: itemID -> (parentItemID, path).
        let mut attachments: HashMap<i64, Vec<(Option<i64>, String)>> = HashMap::new();
        if has_table(&conn, "itemAttachments") {
            let parent_col = if has_column(&conn, "itemAttachments", "parentItemID") {
                "parentItemID"
            } else {
                "NULL"
            };
            let q = format!("SELECT itemID, {parent_col}, path FROM itemAttachments");
            if let Ok(mut stmt) = conn.prepare(&q) {
                let rows: Vec<(i64, Option<i64>, Option<String>)> = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .map(|it| it.filter_map(Result::ok).collect())
                    .unwrap_or_default();
                for (item, parent, path) in rows {
                    if let Some(p) = path {
                        attachments.entry(item).or_default().push((parent, p));
                    }
                }
            }
        }
        // Parent-item keys for storage/<KEY>/ resolution.
        let mut keys: HashMap<i64, String> = HashMap::new();
        if has_column(&conn, "items", "key")
            && let Ok(mut stmt) = conn.prepare("SELECT itemID, key FROM items")
        {
            let rows: Vec<(i64, String)> = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default();
            for (id, k) in rows {
                keys.insert(id, k);
            }
        }

        // Build + commit one atomic batch.
        let mut items = Vec::new();
        for (zid, tname) in &item_rows {
            let tname = types
                .get(&tname.parse::<i64>().unwrap_or(-1))
                .cloned()
                .unwrap_or_else(|| tname.clone());
            if tname == "attachment" || tname == "note" {
                report.skipped += 1;
                continue;
            }
            let title = field(*zid, "title").unwrap_or_default();
            if title.trim().is_empty() {
                report.skipped += 1;
                continue;
            }
            let mut item = match Item::new(zotero_type(&tname), title, now_ms()) {
                Ok(i) => i,
                Err(_) => {
                    report.skipped += 1;
                    continue;
                }
            };
            item.date = field(*zid, "date");
            item.year = year_of(item.date.as_deref());
            item.doi = field(*zid, "DOI");
            item.url = field(*zid, "url");
            item.abstract_text = field(*zid, "abstractNote")
                .map(|raw| html_to_text(&raw))
                .filter(|text| !text.is_empty());
            // Rich bibliographic fields, by their field names in the
            // user's own library database (interoperability mapping).
            item.container_title = field(*zid, "publicationTitle")
                .or_else(|| field(*zid, "bookTitle"))
                .or_else(|| field(*zid, "proceedingsTitle"))
                .or_else(|| field(*zid, "seriesTitle"))
                .or_else(|| field(*zid, "series"));
            item.volume = field(*zid, "volume");
            item.issue = field(*zid, "issue");
            item.pages = field(*zid, "pages");
            item.publisher = field(*zid, "publisher");
            item.isbn = field(*zid, "ISBN");
            item.issn = field(*zid, "ISSN");
            item.edition = field(*zid, "edition");
            if let Some(cs) = creators.remove(zid) {
                item.creators = cs;
            }
            if let Some(ts) = tags.remove(zid) {
                item.tags = ts;
            }
            if let Some(cs) = item_cols.remove(zid) {
                item.collections = cs;
            }
            items.push((*zid, item));
        }
        let entries = target_db
            .insert_items_batch(&items.iter().map(|(_, i)| i.clone()).collect::<Vec<_>>())
            .map_err(IngestError::Db)?;
        report.items_imported = entries.len();

        // Blobs: storage/<parentKey>/<file> for "storage:file" attachment paths.
        let id_of: HashMap<i64, String> = items
            .iter()
            .map(|(zid, it)| (*zid, it.id.clone()))
            .collect();
        for (att_id, files) in &attachments {
            for (parent, path) in files {
                let rel = path.strip_prefix("storage:").unwrap_or(path);
                let host_item = parent
                    .and_then(|p| id_of.get(&p))
                    .or_else(|| id_of.get(att_id));
                let Some(item_id) = host_item else { continue };
                let mut cand = Vec::new();
                if let Some(p) = parent.and_then(|p| keys.get(&p)) {
                    cand.push(zotero_storage_dir.join(p).join(rel));
                }
                if cand.is_empty()
                    && let Ok(rd) = std::fs::read_dir(zotero_storage_dir)
                {
                    for e in rd.filter_map(Result::ok) {
                        let f = e.path().join(rel);
                        if f.is_file() {
                            cand.push(f);
                        }
                    }
                }
                let Some(src) = cand.into_iter().find(|f| f.is_file()) else {
                    report.skipped += 1;
                    continue;
                };
                match target_db.ingest_blob(&src, storage_root) {
                    Ok((hash, is_new)) => {
                        if !is_new {
                            report.blobs_deduped += 1;
                        }
                        if target_db.link_blob(item_id, &hash).is_err() {
                            report.errors.push(format!("link blob for {item_id}"));
                        }
                    }
                    Err(e) => report.errors.push(format!("blob {rel}: {e}")),
                }
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(path: &Path, storage: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE itemTypes(itemTypeID INTEGER PRIMARY KEY, typeName TEXT);
             CREATE TABLE fields(fieldID INTEGER PRIMARY KEY, fieldName TEXT);
             CREATE TABLE items(itemID INTEGER PRIMARY KEY, itemTypeID INTEGER, key TEXT);
             CREATE TABLE itemData(itemID INTEGER, fieldID INTEGER, valueID INTEGER);
             CREATE TABLE itemDataValues(valueID INTEGER PRIMARY KEY, value TEXT);
             CREATE TABLE creators(creatorID INTEGER PRIMARY KEY, firstName TEXT, lastName TEXT);
             CREATE TABLE itemCreators(itemID INTEGER, creatorID INTEGER, orderIndex INTEGER);
             CREATE TABLE tags(tagID INTEGER PRIMARY KEY, name TEXT);
             CREATE TABLE itemTags(itemID INTEGER, tagID INTEGER);
             CREATE TABLE collections(collectionID INTEGER PRIMARY KEY, collectionName TEXT);
             CREATE TABLE collectionsToItems(collectionID INTEGER, itemID INTEGER);
             CREATE TABLE itemAttachments(itemID INTEGER PRIMARY KEY, parentItemID INTEGER, path TEXT);",
        )
        .unwrap();
        conn.execute("INSERT INTO itemTypes VALUES (1, 'journalArticle')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO fields VALUES (1, 'title'), (2, 'date'), (3, 'DOI'), (4, 'abstractNote'), (5, 'publicationTitle'), (6, 'volume'), (7, 'pages'), (8, 'ISSN')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO items VALUES (10, 1, 'ABC123'), (11, 1, 'DEF456'), (12, 1, 'NOP555')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO itemDataValues VALUES (100, 'Deep Learning'), (101, '2016'), (102, '10.1000/xyz'), (103, 'Cooking Basics'), (104, '<p>Hello &amp; <b>world</b></p>'), (105, 'Nature'), (106, '521'), (107, '436-444'), (108, '0028-0836')", []).unwrap();
        conn.execute(
            "INSERT INTO itemData VALUES (10, 1, 100), (10, 2, 101), (10, 3, 102), (10, 4, 104), (10, 5, 105), (10, 6, 106), (10, 7, 107), (10, 8, 108), (11, 1, 103)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO creators VALUES (1, 'Ian', 'Goodfellow')", [])
            .unwrap();
        conn.execute("INSERT INTO itemCreators VALUES (10, 1, 0)", [])
            .unwrap();
        conn.execute("INSERT INTO tags VALUES (1, 'ai')", [])
            .unwrap();
        conn.execute("INSERT INTO itemTags VALUES (10, 1)", [])
            .unwrap();
        conn.execute("INSERT INTO collections VALUES (1, 'Thesis')", [])
            .unwrap();
        conn.execute("INSERT INTO collectionsToItems VALUES (1, 10)", [])
            .unwrap();
        // Item 11's PDF is byte-identical to item 10's -> dedup hit.
        conn.execute(
            "INSERT INTO itemAttachments VALUES (20, 10, 'storage:paper.pdf'), (21, 11, 'storage:paper.pdf')",
            [],
        )
        .unwrap();
        std::fs::create_dir_all(storage.join("ABC123")).unwrap();
        std::fs::create_dir_all(storage.join("DEF456")).unwrap();
        std::fs::write(storage.join("ABC123").join("paper.pdf"), b"%PDF-same-bytes").unwrap();
        std::fs::write(storage.join("DEF456").join("paper.pdf"), b"%PDF-same-bytes").unwrap();
        // Item 12 has no title row -> skipped.
    }

    #[test]
    fn imports_fixture_with_dedup() {
        let dir = std::env::temp_dir().join(format!("scholara-zotero-{}", ulid::Ulid::new()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zdb = dir.join("zotero.sqlite");
        let storage = dir.join("storage");
        fixture(&zdb, &storage);

        let target = dir.join("library.sqlite");
        let blobs = dir.join("blobs");
        let mut db = scholara_db::LibraryDb::open_rw(&target).unwrap();
        let report = ZoteroSqliteImporter::import(&zdb, &storage, &mut db, &blobs).unwrap();

        // 2 items imported (12 title-less skipped), 1 blob stored + 1 dedup hit.
        assert_eq!(report.items_imported, 2);
        assert_eq!(report.blobs_deduped, 1);
        assert!(report.errors.is_empty());

        let f = scholara_models::ItemFilter::default();
        let page = db.list_items_keyset(None, 10, &f).unwrap();
        assert_eq!(page.items.len(), 2);

        let dl = page
            .items
            .iter()
            .find(|s| s.title == "Deep Learning")
            .expect("Deep Learning imported");
        assert_eq!(dl.year, Some(2016));
        assert!(dl.creators.contains("Goodfellow"));
        let full = db.get_item(&dl.id).unwrap().unwrap();
        assert_eq!(full.tags, vec!["ai".to_owned()]);
        assert_eq!(full.creators[0].family_name, "Goodfellow");
        assert_eq!(full.doi.as_deref(), Some("10.1000/xyz"));
        assert_eq!(full.container_title.as_deref(), Some("Nature"));
        assert_eq!(full.volume.as_deref(), Some("521"));
        assert_eq!(full.pages.as_deref(), Some("436-444"));
        assert_eq!(full.issn.as_deref(), Some("0028-0836"));
        assert_eq!(full.collections.len(), 1, "collection link preserved");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn maps_abstract_note_to_plain_text() {
        let dir = std::env::temp_dir().join(format!("scholara-zotero-{}", ulid::Ulid::new()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zdb = dir.join("zotero.sqlite");
        let storage = dir.join("storage");
        fixture(&zdb, &storage);

        let target = dir.join("library.sqlite");
        let blobs = dir.join("blobs");
        let mut db = scholara_db::LibraryDb::open_rw(&target).unwrap();
        ZoteroSqliteImporter::import(&zdb, &storage, &mut db, &blobs).unwrap();

        let f = scholara_models::ItemFilter::default();
        let page = db.list_items_keyset(None, 10, &f).unwrap();

        // Item 10 carries `<p>Hello &amp; <b>world</b></p>`: tags stripped,
        // entity decoded, whitespace collapsed.
        let dl = page
            .items
            .iter()
            .find(|s| s.title == "Deep Learning")
            .expect("Deep Learning imported");
        let full = db.get_item(&dl.id).unwrap().unwrap();
        assert_eq!(full.abstract_text.as_deref(), Some("Hello & world"));

        // Item 11 has no abstractNote -> None, not Some("").
        let cooking = page
            .items
            .iter()
            .find(|s| s.title == "Cooking Basics")
            .expect("Cooking Basics imported");
        let full = db.get_item(&cooking.id).unwrap().unwrap();
        assert_eq!(full.abstract_text, None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
