//! Zotero interchange import (Spec 01 AT1): reads a `zotero.sqlite` EAV
//! schema + `storage/` dir into normalized `Item`s — with the
//! collection tree, child notes and PDF annotations — ingests PDF
//! blobs content-addressed with BLAKE3 dedup behind real attachment
//! rows (so they sync), and commits one atomic batch.
//!
//! Defensive by design: table/column presence is probed via `sqlite_master`
//! and `PRAGMA table_info`, so variant Zotero schemas import what they can
//! and report the rest in [`ImportReport`] instead of failing.

use super::{ImportReport, IngestError, ZoteroImporter};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use scholara_models::{Annotation, Creator, Item, ItemType, Note};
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
    html_to_text_inner(raw, false)
}

/// Note bodies keep their paragraph breaks: block markup becomes a
/// blank line instead of collapsing into running prose.
fn note_to_text(raw: &str) -> String {
    html_to_text_inner(raw, true)
}

fn html_to_text_inner(raw: &str, preserve_breaks: bool) -> String {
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
            out.push(if preserve_breaks { '\n' } else { ' ' });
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

    if preserve_breaks {
        decoded
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    } else {
        decoded.split_whitespace().collect::<Vec<_>>().join(" ")
    }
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
        let mut report = ImportReport::default();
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

        // Collections, tree preserved: `parentCollectionID` (when the
        // schema carries it) becomes `parent_id`. ULIDs are assigned
        // up front, then collections upsert parents-first because the
        // store refuses a parent that does not exist yet. A missing
        // or cyclic parent degrades that collection to a root and is
        // reported, never fatal.
        let mut item_cols: HashMap<i64, Vec<String>> = HashMap::new();
        if has_table(&conn, "collections") {
            let parent_expr = if has_column(&conn, "collections", "parentCollectionID") {
                "parentCollectionID"
            } else {
                "NULL"
            };
            let col_q =
                format!("SELECT collectionID, collectionName, {parent_expr} FROM collections");
            let mut rows: Vec<(i64, String, Option<i64>)> = Vec::new();
            if let Ok(mut stmt) = conn.prepare(&col_q) {
                rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .map(|it| it.filter_map(Result::ok).collect())
                    .unwrap_or_default();
            }
            let col_ids: HashMap<i64, String> = rows
                .iter()
                .map(|(cid, _, _)| (*cid, ulid::Ulid::new().to_string()))
                .collect();
            let parent_of: HashMap<i64, Option<i64>> = rows
                .iter()
                .map(|(cid, _, parent)| (*cid, *parent))
                .collect();
            // Depth by walking parents, bounded so a cycle terminates.
            let depth = |cid: i64| -> usize {
                let mut depth = 0;
                let mut cur = cid;
                let mut seen = HashSet::new();
                while let Some(Some(parent)) = parent_of.get(&cur) {
                    if !seen.insert(cur) || !parent_of.contains_key(parent) {
                        break;
                    }
                    depth += 1;
                    cur = *parent;
                }
                depth
            };
            let mut ordered = rows.clone();
            ordered.sort_by_key(|(cid, _, _)| depth(*cid));
            let mut stored: HashSet<i64> = HashSet::new();
            for (cid, name, parent) in &ordered {
                let parent_id = match parent {
                    Some(parent) if stored.contains(parent) => col_ids.get(parent).cloned(),
                    Some(parent) => {
                        report.errors.push(format!(
                            "collection {name}: parent {parent} missing or cyclic, imported as top-level"
                        ));
                        None
                    }
                    None => None,
                };
                let col = scholara_models::Collection {
                    id: col_ids[cid].clone(),
                    name: name.clone(),
                    parent_id,
                };
                target_db
                    .upsert_collection(&col, now_ms())
                    .map_err(IngestError::Db)?;
                stored.insert(*cid);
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

        // Child notes: (note itemID, parent itemID, HTML body).
        // Standalone notes (no parent) have no home in the model yet
        // and are reported as skipped below.
        let mut zotero_notes: Vec<(i64, Option<i64>, String)> = Vec::new();
        if has_table(&conn, "itemNotes") {
            let parent_expr = if has_column(&conn, "itemNotes", "parentItemID") {
                "parentItemID"
            } else {
                "NULL"
            };
            let q = format!("SELECT itemID, {parent_expr}, note FROM itemNotes");
            if let Ok(mut stmt) = conn.prepare(&q) {
                zotero_notes = stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, Option<i64>>(1)?,
                            r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                        ))
                    })
                    .map(|it| it.filter_map(Result::ok).collect())
                    .unwrap_or_default();
            }
        }

        // PDF annotations: (itemID, parent itemID, text, comment,
        // colour, page label, position JSON). The parent is normally
        // the attachment item; it resolves to the attachment's own
        // parent below. Columns are probed so older schemas import
        // what they carry.
        type RawAnnotation = (
            i64,
            Option<i64>,
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let mut zotero_annotations: Vec<RawAnnotation> = Vec::new();
        if has_table(&conn, "itemAnnotations") {
            let expr = |col: &str| {
                if has_column(&conn, "itemAnnotations", col) {
                    col.to_string()
                } else {
                    "NULL".to_string()
                }
            };
            let q = format!(
                "SELECT itemID, {}, {}, {}, {}, {}, {} FROM itemAnnotations",
                expr("parentItemID"),
                expr("text"),
                expr("comment"),
                expr("color"),
                expr("pageLabel"),
                expr("position"),
            );
            if let Ok(mut stmt) = conn.prepare(&q) {
                zotero_annotations = stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, Option<i64>>(1)?,
                            r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                            r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                            r.get::<_, Option<String>>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, Option<String>>(6)?,
                        ))
                    })
                    .map(|it| it.filter_map(Result::ok).collect())
                    .unwrap_or_default();
            }
        }

        // Note/annotation/attachment item rows are handled by their
        // own tables below, so the item loop must not also count
        // them as skipped records.
        let handled: HashSet<i64> = zotero_notes
            .iter()
            .map(|(id, _, _)| *id)
            .chain(zotero_annotations.iter().map(|(id, _, _, _, _, _, _)| *id))
            .chain(attachments.keys().copied())
            .collect();

        // Build + commit one atomic batch.
        let mut items = Vec::new();
        for (zid, tname) in &item_rows {
            let tname = types
                .get(&tname.parse::<i64>().unwrap_or(-1))
                .cloned()
                .unwrap_or_else(|| tname.clone());
            if tname == "attachment" || tname == "note" || tname == "annotation" {
                if !handled.contains(zid) {
                    report.skipped += 1;
                }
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

        let id_of: HashMap<i64, String> = items
            .iter()
            .map(|(zid, it)| (*zid, it.id.clone()))
            .collect();

        // Attachments: the file lives under storage/<attachmentKey>/
        // (older layouts used the parent item's key; both are tried,
        // then a scan). Each file becomes a real attachment row —
        // filename, blob hash, size, mime in the op log, so it syncs
        // — plus the item_blobs link the reader/indexer use, exactly
        // like a manual attach. A bare item_blobs link alone would
        // never reach a peer.
        for (att_id, files) in &attachments {
            for (parent, path) in files {
                let rel = path.strip_prefix("storage:").unwrap_or(path);
                let host_item = parent
                    .and_then(|p| id_of.get(&p))
                    .or_else(|| id_of.get(att_id));
                let Some(item_id) = host_item else {
                    // Standalone attachment: no parent item to hold it.
                    report.skipped += 1;
                    continue;
                };
                let mut cand = Vec::new();
                for key_owner in [Some(*att_id), *parent].into_iter().flatten() {
                    if let Some(k) = keys.get(&key_owner) {
                        cand.push(zotero_storage_dir.join(k).join(rel));
                    }
                }
                if !cand.iter().any(|f| f.is_file())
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
                let filename = Path::new(rel)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| rel.to_string());
                match target_db.ingest_blob(&src, storage_root) {
                    Ok((hash, is_new)) => {
                        if !is_new {
                            report.blobs_deduped += 1;
                        }
                        let already = target_db
                            .list_attachments(item_id)
                            .map(|rows| {
                                rows.iter().any(|row| {
                                    row.blob_hash.as_deref() == Some(hash.as_str())
                                        && row.filename == filename
                                })
                            })
                            .unwrap_or(false);
                        if !already {
                            match target_db.insert_attachment(item_id, &hash, &filename) {
                                Ok(_) => report.attachments_imported += 1,
                                Err(e) => report.errors.push(format!("attachment {filename}: {e}")),
                            }
                        }
                        if target_db.link_blob(item_id, &hash).is_err() {
                            report.errors.push(format!("link blob for {item_id}"));
                        }
                    }
                    Err(e) => report.errors.push(format!("blob {rel}: {e}")),
                }
            }
        }

        // Notes onto their parent items. A note whose parent did not
        // import (standalone, trashed, title-less) is skipped and
        // counted, with the reason in the report.
        for (_note_id, parent, body) in &zotero_notes {
            let Some(item_id) = parent.and_then(|p| id_of.get(&p)) else {
                report.skipped += 1;
                report
                    .errors
                    .push("note skipped: no imported parent item".to_string());
                continue;
            };
            let text = note_to_text(body);
            if text.is_empty() {
                report.skipped += 1;
                continue;
            }
            let now = now_ms();
            let note = Note {
                id: ulid::Ulid::new().to_string(),
                item_id: item_id.clone(),
                body: text,
                created_at: now,
                updated_at: now,
            };
            match target_db.upsert_note(&note) {
                Ok(_) => report.notes_imported += 1,
                Err(e) => report.errors.push(format!("note: {e}")),
            }
        }

        // Annotations onto the item that owns the PDF: the stated
        // parent is the attachment item, whose own parent is the
        // paper. Page/rects come from the position JSON when present
        // (`pageIndex` is already 0-based, rects are PDF points);
        // a numeric page label is the fallback (label 1 = page 0).
        let attachment_parent: HashMap<i64, Option<i64>> = attachments
            .iter()
            .map(|(att_id, files)| (*att_id, files.first().and_then(|(parent, _)| *parent)))
            .collect();
        for (_ann_id, parent, text, comment, color, page_label, position) in &zotero_annotations {
            let host = parent.and_then(|p| {
                id_of.get(&p).cloned().or_else(|| {
                    attachment_parent
                        .get(&p)
                        .copied()
                        .flatten()
                        .and_then(|grand| id_of.get(&grand).cloned())
                })
            });
            let Some(item_id) = host else {
                report.skipped += 1;
                report
                    .errors
                    .push("annotation skipped: no imported parent item".to_string());
                continue;
            };
            let (mut page, mut bbox) = (None, "[]".to_string());
            if let Some(position) = position
                && let Ok(value) = serde_json::from_str::<serde_json::Value>(position)
            {
                page = value
                    .get("pageIndex")
                    .and_then(serde_json::Value::as_i64)
                    .and_then(|p| i32::try_from(p).ok());
                if let Some(rects) = value.get("rects").and_then(serde_json::Value::as_array)
                    && !rects.is_empty()
                {
                    bbox = serde_json::Value::Array(rects.clone()).to_string();
                }
            }
            if page.is_none() {
                page = page_label
                    .as_deref()
                    .and_then(|label| label.trim().parse::<i32>().ok())
                    .and_then(|label| label.checked_sub(1))
                    .filter(|p| *p >= 0);
            }
            let now = now_ms();
            let annotation = Annotation {
                id: ulid::Ulid::new().to_string(),
                item_id,
                chunk_id: None,
                page,
                bbox,
                text: text.clone(),
                note: comment.clone(),
                color: color.clone().filter(|c| !c.trim().is_empty()),
                created_at: now,
                updated_at: now,
            };
            match target_db.upsert_annotation(&annotation) {
                Ok(_) => report.annotations_imported += 1,
                Err(e) => report.errors.push(format!("annotation: {e}")),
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
             CREATE TABLE collections(collectionID INTEGER PRIMARY KEY, collectionName TEXT, parentCollectionID INTEGER);
             CREATE TABLE collectionsToItems(collectionID INTEGER, itemID INTEGER);
             CREATE TABLE itemAttachments(itemID INTEGER PRIMARY KEY, parentItemID INTEGER, path TEXT);
             CREATE TABLE itemNotes(itemID INTEGER PRIMARY KEY, parentItemID INTEGER, note TEXT, title TEXT);
             CREATE TABLE itemAnnotations(itemID INTEGER PRIMARY KEY, parentItemID INTEGER, type TEXT, text TEXT, comment TEXT, color TEXT, pageLabel TEXT, position TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO itemTypes VALUES (1, 'journalArticle'), (2, 'note'), (3, 'attachment'), (4, 'annotation')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO fields VALUES (1, 'title'), (2, 'date'), (3, 'DOI'), (4, 'abstractNote'), (5, 'publicationTitle'), (6, 'volume'), (7, 'pages'), (8, 'ISSN')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO items VALUES (10, 1, 'ABC123'), (11, 1, 'DEF456'), (12, 1, 'NOP555'), (20, 3, 'ATTKEY1'), (21, 3, 'ATTKEY2'), (30, 2, 'NOTEKEY'), (31, 2, 'ORPHANKEY'), (40, 4, 'ANNKEY')",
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
        conn.execute(
            "INSERT INTO collections VALUES (1, 'Thesis', NULL), (2, 'Chapter 1', 1)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO collectionsToItems VALUES (1, 10), (2, 11)", [])
            .unwrap();
        conn.execute(
            "INSERT INTO itemNotes VALUES (30, 10, '<p>First para</p><p>Second &amp; more</p>', NULL), (31, NULL, '<p>Standalone</p>', NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO itemAnnotations VALUES (40, 20, 'highlight', 'highlighted text', 'my comment', '#ffd400', '3', '{\"pageIndex\":2,\"rects\":[[10,20,110,32]]}')",
            [],
        )
        .unwrap();
        // Item 11's PDF is byte-identical to item 10's -> dedup hit.
        conn.execute(
            "INSERT INTO itemAttachments VALUES (20, 10, 'storage:paper.pdf'), (21, 11, 'storage:paper.pdf')",
            [],
        )
        .unwrap();
        // Item 10's file sits under the attachment's own key (the
        // real layout); item 11's under the parent item's key.
        std::fs::create_dir_all(storage.join("ATTKEY1")).unwrap();
        std::fs::create_dir_all(storage.join("DEF456")).unwrap();
        std::fs::write(
            storage.join("ATTKEY1").join("paper.pdf"),
            b"%PDF-same-bytes",
        )
        .unwrap();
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
        // The standalone note is the only thing that cannot come across.
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(report.errors[0].contains("note skipped"));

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

    #[test]
    fn imports_tree_notes_annotations_and_attachment_rows() {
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
        assert_eq!(report.notes_imported, 1);
        assert_eq!(report.annotations_imported, 1);
        assert_eq!(report.attachments_imported, 2);

        // Collection tree: "Chapter 1" sits under "Thesis".
        let collections = db.list_collections().unwrap();
        assert_eq!(collections.len(), 2);
        let thesis = collections.iter().find(|c| c.name == "Thesis").unwrap();
        let chapter = collections.iter().find(|c| c.name == "Chapter 1").unwrap();
        assert_eq!(thesis.parent_id, None);
        assert_eq!(chapter.parent_id.as_deref(), Some(thesis.id.as_str()));

        let f = scholara_models::ItemFilter::default();
        let page = db.list_items_keyset(None, 10, &f).unwrap();
        let dl = page
            .items
            .iter()
            .find(|s| s.title == "Deep Learning")
            .expect("Deep Learning imported");
        let cooking = page
            .items
            .iter()
            .find(|s| s.title == "Cooking Basics")
            .expect("Cooking Basics imported");
        // Item membership follows the tree links.
        assert_eq!(
            db.get_item(&dl.id).unwrap().unwrap().collections,
            vec![thesis.id.clone()]
        );
        assert_eq!(
            db.get_item(&cooking.id).unwrap().unwrap().collections,
            vec![chapter.id.clone()]
        );

        // Child note: HTML stripped, paragraph break kept.
        let notes = db.list_notes(&dl.id).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].body, "First para\n\nSecond & more");

        // Annotation resolved through its attachment to the paper,
        // with page (0-based), text, comment, colour and rects.
        let annotations = db.list_annotations(&dl.id).unwrap();
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0].page, Some(2));
        assert_eq!(annotations[0].text, "highlighted text");
        assert_eq!(annotations[0].note, "my comment");
        assert_eq!(annotations[0].color.as_deref(), Some("#ffd400"));
        assert_eq!(annotations[0].bbox, "[[10,20,110,32]]");

        // Attachment rows (syncable), not just blob links.
        for item in [dl, cooking] {
            let rows = db.list_attachments(&item.id).unwrap();
            assert_eq!(rows.len(), 1, "attachment row for {}", item.title);
            assert_eq!(rows[0].filename, "paper.pdf");
            assert!(rows[0].blob_hash.is_some());
            assert_eq!(rows[0].blob_size, Some(15));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
