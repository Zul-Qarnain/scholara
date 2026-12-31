//! Android JNI bridge for Scholara.
//!
//! GPUI has no Android backend (gpui-pre-platform 0.3.14 ships
//! linux/macos/windows/ios/wasm only), so the Android app is a small
//! native shell whose data comes from here: read-only queries over a
//! `library.sqlite` file, answered as JSON strings.
//!
//! Everything is read-only (`LibraryDb::open_ro`): the phone app never
//! writes the library DB, so the single-writer rule (only `scholara-d`
//! opens read-write) is untouched — there is no daemon on a phone, and
//! no second writer either. Syncing a library onto the phone (folder/
//! S3/Git transport export → copy in) is future work; see
//! `docs/FEATURE_GAP.md`. Device-local state the UI keeps (stars,
//! reading state, notes, manually added papers) lives in Android
//! SharedPreferences on the Java side, never in this database.
//!
//! The helpers below are plain Rust (host-testable); the JNI layer is a
//! thin `bind_java_type!` wrapper that converts Java strings in/out.

use jni::bind_java_type;
use jni::objects::JString;
use jni::sys::jint;
use scholara_db::LibraryDb;
use scholara_models::{ItemFilter, ItemSort, ItemSummary, Page};

bind_java_type! {
    pub Library => org.scholara.android.Library,
    native_methods {
        extern fn native_list_items(
            db_path: JString,
            cursor: JString,
            limit: jint,
            query: JString,
        ) -> JString,
        extern fn native_get_item(db_path: JString, id: JString) -> JString,
        extern fn native_query_items(db_path: JString, filter_json: JString) -> JString,
        extern fn native_sidebar(db_path: JString) -> JString,
        extern fn native_get_item_details(db_path: JString, id: JString) -> JString,
        extern fn native_palette_search(db_path: JString, query: JString) -> JString,
    }
}

impl LibraryNativeInterface for LibraryAPI {
    type Error = jni::errors::Error;

    fn native_list_items<'local>(
        env: &mut jni::Env<'local>,
        _this: Library<'local>,
        db_path: JString<'local>,
        cursor: JString<'local>,
        limit: jint,
        query: JString<'local>,
    ) -> Result<JString<'local>, Self::Error> {
        let path = jstring(env, &db_path);
        let cursor = jstring(env, &cursor);
        let query = jstring(env, &query);
        let json = list_items_json(
            &path,
            non_empty(&cursor),
            usize::try_from(limit.max(1)).unwrap_or(50),
            non_empty(&query),
        );
        JString::from_str(env, &json)
    }

    fn native_get_item<'local>(
        env: &mut jni::Env<'local>,
        _this: Library<'local>,
        db_path: JString<'local>,
        id: JString<'local>,
    ) -> Result<JString<'local>, Self::Error> {
        let json = get_item_json(&jstring(env, &db_path), &jstring(env, &id));
        JString::from_str(env, &json)
    }

    fn native_query_items<'local>(
        env: &mut jni::Env<'local>,
        _this: Library<'local>,
        db_path: JString<'local>,
        filter_json: JString<'local>,
    ) -> Result<JString<'local>, Self::Error> {
        let json = query_items_json(&jstring(env, &db_path), &jstring(env, &filter_json));
        JString::from_str(env, &json)
    }

    fn native_sidebar<'local>(
        env: &mut jni::Env<'local>,
        _this: Library<'local>,
        db_path: JString<'local>,
    ) -> Result<JString<'local>, Self::Error> {
        let json = sidebar_json(&jstring(env, &db_path));
        JString::from_str(env, &json)
    }

    fn native_get_item_details<'local>(
        env: &mut jni::Env<'local>,
        _this: Library<'local>,
        db_path: JString<'local>,
        id: JString<'local>,
    ) -> Result<JString<'local>, Self::Error> {
        let json = item_details_json(&jstring(env, &db_path), &jstring(env, &id));
        JString::from_str(env, &json)
    }

    fn native_palette_search<'local>(
        env: &mut jni::Env<'local>,
        _this: Library<'local>,
        db_path: JString<'local>,
        query: JString<'local>,
    ) -> Result<JString<'local>, Self::Error> {
        let json = palette_search_json(&jstring(env, &db_path), &jstring(env, &query));
        JString::from_str(env, &json)
    }
}

fn jstring(env: &mut jni::Env<'_>, value: &JString<'_>) -> String {
    value.try_to_string(env).unwrap_or_default()
}

fn non_empty(value: &str) -> Option<&str> {
    (!value.is_empty()).then_some(value)
}

fn error_json(message: &str) -> String {
    serde_json::json!({ "error": message }).to_string()
}

/// One keyset page of item summaries as JSON (`Page<ItemSummary>`), or
/// `{"error": "..."}` when the library cannot be read.
pub fn list_items_json(
    db_path: &str,
    cursor: Option<&str>,
    limit: usize,
    query: Option<&str>,
) -> String {
    let run = || -> Result<String, String> {
        let db = LibraryDb::open_ro(db_path).map_err(|e| e.to_string())?;
        let filter = ItemFilter {
            query: query.map(str::to_owned),
            ..ItemFilter::default()
        };
        let page = db
            .list_items_keyset(cursor, limit, &filter)
            .map_err(|e| e.to_string())?;
        let page = Page {
            items: page.items,
            next_cursor: page.next_cursor,
        };
        serde_json::to_string(&page).map_err(|e| e.to_string())
    };
    run().unwrap_or_else(|e| error_json(&e))
}

/// One full item as JSON (`Item`), or `{"error": "..."}`.
pub fn get_item_json(db_path: &str, id: &str) -> String {
    let run = || -> Result<String, String> {
        let db = LibraryDb::open_ro(db_path).map_err(|e| e.to_string())?;
        let item = db
            .get_item(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "item not found".to_string())?;
        serde_json::to_string(&item).map_err(|e| e.to_string())
    };
    run().unwrap_or_else(|e| error_json(&e))
}

fn parse_sort(name: &str) -> ItemSort {
    match name {
        "newest" => ItemSort::AddedNewest,
        "year" => ItemSort::YearNewest,
        "az" => ItemSort::TitleAz,
        "queue" => ItemSort::PriorityQueue,
        _ => ItemSort::AddedOldest,
    }
}

/// Order summaries the way the sort buttons promise. Used for the
/// scopes the database returns in a fixed order (trash, duplicates);
/// ULIDs sort by creation time, so id order is added order.
fn sort_summaries(items: &mut [ItemSummary], sort: ItemSort) {
    match sort {
        ItemSort::AddedNewest => items.sort_by(|a, b| b.id.cmp(&a.id)),
        ItemSort::AddedOldest => items.sort_by(|a, b| a.id.cmp(&b.id)),
        ItemSort::YearNewest => items.sort_by(|a, b| {
            b.year
                .unwrap_or(0)
                .cmp(&a.year.unwrap_or(0))
                .then_with(|| b.id.cmp(&a.id))
        }),
        ItemSort::TitleAz => items.sort_by(|a, b| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        }),
        ItemSort::PriorityQueue => {
            items.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)))
        }
    }
}

fn matches_query(item: &ItemSummary, query: &str) -> bool {
    let needle = query.to_lowercase();
    item.title.to_lowercase().contains(&needle)
        || item.creators.to_lowercase().contains(&needle)
        || item
            .container_title
            .as_deref()
            .unwrap_or_default()
            .to_lowercase()
            .contains(&needle)
        || item.tags.iter().any(|t| t.to_lowercase().contains(&needle))
}

/// One summary as JSON, enriched with the collection ULIDs it is filed
/// in (the list row itself does not carry them, and the sidebar counts
/// need them once device-local state is merged in on the Java side).
fn summary_json(
    db: &LibraryDb,
    item: &ItemSummary,
    deleted: bool,
) -> Result<serde_json::Value, String> {
    let mut value = serde_json::to_value(item).map_err(|e| e.to_string())?;
    let collections = db
        .get_item(&item.id)
        .map_err(|e| e.to_string())?
        .map(|full| full.collections)
        .unwrap_or_default();
    if let Some(obj) = value.as_object_mut() {
        obj.insert("collections".to_string(), serde_json::json!(collections));
        obj.insert("deleted".to_string(), serde_json::json!(deleted));
    }
    Ok(value)
}

fn summaries_json(
    db: &LibraryDb,
    items: &[ItemSummary],
    deleted: bool,
) -> Result<Vec<serde_json::Value>, String> {
    items
        .iter()
        .map(|item| summary_json(db, item, deleted))
        .collect()
}

/// Scoped library query for the sidebar scopes. `filter_json` fields:
/// `scope` (`all`/`favorites`/`unfiled`/`trash`/`queue`/`duplicates`/
/// `collection`/`tag`/`saved_search`/`feed`), `query`, `collection_id`,
/// `tag`, `saved_search_id`, `sort`
/// (`newest`/`oldest`/`year`/`az`/`queue`) and `limit`.
/// Answers `{"items": [...], "next_cursor": ..., "total": N}`.
pub fn query_items_json(db_path: &str, filter_json: &str) -> String {
    let run = || -> Result<String, String> {
        let filter: serde_json::Value =
            serde_json::from_str(filter_json).map_err(|e| e.to_string())?;
        let text = |name: &str| {
            filter
                .get(name)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let scope = text("scope");
        let query = text("query");
        let sort = parse_sort(&text("sort"));
        let limit = filter
            .get("limit")
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(200)
            .clamp(1, 200);
        let db = LibraryDb::open_ro(db_path).map_err(|e| e.to_string())?;

        let (mut items, next_cursor, deleted) = match scope.as_str() {
            "trash" => {
                let page = db
                    .list_trashed_items(None, limit)
                    .map_err(|e| e.to_string())?;
                (page.items, page.next_cursor, true)
            }
            "duplicates" => {
                let mut seen: Vec<String> = Vec::new();
                let mut items: Vec<ItemSummary> = Vec::new();
                for group in db.find_duplicates().map_err(|e| e.to_string())? {
                    for item in group.items {
                        if !seen.contains(&item.id) {
                            seen.push(item.id.clone());
                            items.push(item);
                        }
                    }
                }
                (items, None, false)
            }
            "saved_search" => {
                let search = db
                    .get_saved_search(&text("saved_search_id"))
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "saved search not found".to_string())?;
                let page = db
                    .list_saved_search_items(&search, None, limit, sort)
                    .map_err(|e| e.to_string())?;
                (page.items, page.next_cursor, false)
            }
            _ => {
                let item_filter = ItemFilter {
                    query: non_empty(&query).map(str::to_owned),
                    collection_id: matches!(scope.as_str(), "collection" | "feed")
                        .then(|| text("collection_id"))
                        .filter(|id| !id.is_empty()),
                    tags: if scope == "tag" && !text("tag").is_empty() {
                        vec![text("tag")]
                    } else {
                        Vec::new()
                    },
                    favorites: (scope == "favorites").then_some(true),
                    unfiled: (scope == "unfiled").then_some(true),
                    reading_statuses: if scope == "queue" {
                        vec!["unread".to_string(), "reading".to_string()]
                    } else {
                        Vec::new()
                    },
                    sort,
                    ..ItemFilter::default()
                };
                let page = db
                    .list_items_keyset(None, limit, &item_filter)
                    .map_err(|e| e.to_string())?;
                (page.items, page.next_cursor, false)
            }
        };

        // The database applied the search text for the plain scopes;
        // trash/duplicates/saved searches are filtered here so the
        // search box behaves the same in every scope.
        if !query.is_empty() && matches!(scope.as_str(), "trash" | "duplicates" | "saved_search") {
            items.retain(|item| matches_query(item, &query));
        }
        if matches!(scope.as_str(), "trash" | "duplicates") {
            sort_summaries(&mut items, sort);
        }
        items.truncate(limit);
        let total = items.len();
        let items = summaries_json(&db, &items, deleted)?;
        Ok(serde_json::json!({
            "items": items,
            "next_cursor": next_cursor,
            "total": total,
        })
        .to_string())
    };
    run().unwrap_or_else(|e| error_json(&e))
}

/// Everything the sidebar drawer shows, in one read: counts,
/// collections, saved searches (with member ids so the Java side can
/// merge device-local state into the counts), feeds and tags.
pub fn sidebar_json(db_path: &str) -> String {
    let run = || -> Result<String, String> {
        let db = LibraryDb::open_ro(db_path).map_err(|e| e.to_string())?;
        let counts = db.sidebar_counts().map_err(|e| e.to_string())?;
        let collections: Vec<serde_json::Value> = db
            .list_collections()
            .map_err(|e| e.to_string())?
            .iter()
            .map(|col| {
                let count = counts
                    .collections
                    .iter()
                    .find(|c| c.collection_id == col.id);
                serde_json::json!({
                    "id": col.id,
                    "name": col.name,
                    "parent_id": col.parent_id,
                    "count": count.map_or(0, |c| c.count),
                    "rollup_count": count.map_or(0, |c| c.rollup_count),
                })
            })
            .collect();
        let mut saved_searches: Vec<serde_json::Value> = Vec::new();
        for summary in db.saved_search_summaries().map_err(|e| e.to_string())? {
            let ids: Vec<String> = db
                .list_saved_search_items(&summary.saved_search, None, 200, ItemSort::AddedOldest)
                .map_err(|e| e.to_string())?
                .items
                .into_iter()
                .map(|item| item.id)
                .collect();
            saved_searches.push(serde_json::json!({
                "id": summary.saved_search.id,
                "name": summary.saved_search.name,
                "count": summary.count,
                "item_ids": ids,
            }));
        }
        let feeds: Vec<serde_json::Value> = db
            .list_feeds()
            .map_err(|e| e.to_string())?
            .iter()
            .map(|feed| {
                serde_json::json!({
                    "id": feed.id,
                    "name": feed.name,
                    "url": feed.url,
                    "collection_id": feed.collection_id,
                })
            })
            .collect();
        let duplicate_groups = db.find_duplicates().map_err(|e| e.to_string())?;
        let mut duplicate_ids: Vec<String> = Vec::new();
        for group in &duplicate_groups {
            for item in &group.items {
                if !duplicate_ids.contains(&item.id) {
                    duplicate_ids.push(item.id.clone());
                }
            }
        }
        Ok(serde_json::json!({
            "counts": counts,
            "collections": collections,
            "saved_searches": saved_searches,
            "feeds": feeds,
            "duplicates": {
                "groups": duplicate_groups.len(),
                "items": duplicate_ids.len(),
                "item_ids": duplicate_ids,
            },
        })
        .to_string())
    };
    run().unwrap_or_else(|e| error_json(&e))
}

/// The full Details screen payload for one paper: the item, its star
/// and reading state, related papers, notes and attachments.
pub fn item_details_json(db_path: &str, id: &str) -> String {
    let run = || -> Result<String, String> {
        let db = LibraryDb::open_ro(db_path).map_err(|e| e.to_string())?;
        let item = db
            .get_item(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "item not found".to_string())?;
        let (reading_status, priority) = db
            .reading_state(id)
            .map_err(|e| e.to_string())?
            .map_or(("unread".to_string(), 0), |(status, priority, _)| {
                (status, priority)
            });
        let collection_names: Vec<String> = db
            .list_collections()
            .map_err(|e| e.to_string())?
            .iter()
            .filter(|col| item.collections.contains(&col.id))
            .map(|col| col.name.clone())
            .collect();
        let related = summaries_json(&db, &db.list_related(id).map_err(|e| e.to_string())?, false)?;
        Ok(serde_json::json!({
            "item": item,
            "is_favorite": db.is_favorite(id).map_err(|e| e.to_string())?,
            "reading_status": reading_status,
            "priority": priority,
            "related": related,
            "notes": db.list_notes(id).map_err(|e| e.to_string())?,
            "attachments": db.list_attachments(id).map_err(|e| e.to_string())?,
            "collection_names": collection_names,
        })
        .to_string())
    };
    run().unwrap_or_else(|e| error_json(&e))
}

/// A short passage around the first case-insensitive match of
/// `query` in `text`, or `None` when there is no match. Character
/// based, so multi-byte text cannot split a code point.
fn passage(text: &str, query: &str) -> Option<String> {
    let haystack: Vec<char> = text.chars().collect();
    let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    let lowered: Vec<char> = haystack.iter().flat_map(|c| c.to_lowercase()).collect();
    // Lowercasing can change the character count (rare); only trust
    // the index mapping when it did not.
    if lowered.len() != haystack.len() {
        return None;
    }
    let start =
        (0..=lowered.len() - needle.len()).find(|&i| lowered[i..i + needle.len()] == needle[..])?;
    let from = start.saturating_sub(45);
    let to = (start + needle.len() + 55).min(haystack.len());
    let mut snippet = String::new();
    if from > 0 {
        snippet.push('…');
    }
    snippet.extend(&haystack[from..to]);
    if to < haystack.len() {
        snippet.push('…');
    }
    Some(snippet.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Command-palette search: matching papers plus the passages the
/// query hits in their abstracts (the "IN PDFs" section — on the
/// phone there are no PDF chunks yet, so abstracts are the honest
/// passage source, and each hit says so).
pub fn palette_search_json(db_path: &str, query: &str) -> String {
    let run = || -> Result<String, String> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(serde_json::json!({ "items": [], "passages": [] }).to_string());
        }
        let db = LibraryDb::open_ro(db_path).map_err(|e| e.to_string())?;
        let items = db.palette_search(query, 20).map_err(|e| e.to_string())?;
        let mut passages: Vec<serde_json::Value> = Vec::new();
        for item in &items {
            let full = db.get_item(&item.id).map_err(|e| e.to_string())?;
            let abstract_text = full
                .as_ref()
                .and_then(|f| f.abstract_text.as_deref())
                .unwrap_or_default();
            if let Some(snippet) = passage(abstract_text, query) {
                passages.push(serde_json::json!({
                    "id": item.id,
                    "title": item.title,
                    "snippet": snippet,
                    "source": "Abstract",
                }));
            } else if let Some(snippet) = passage(&item.title, query) {
                passages.push(serde_json::json!({
                    "id": item.id,
                    "title": item.title,
                    "snippet": snippet,
                    "source": "Title",
                }));
            }
            if passages.len() >= 8 {
                break;
            }
        }
        Ok(serde_json::json!({
            "items": summaries_json(&db, &items, false)?,
            "passages": passages,
        })
        .to_string())
    };
    run().unwrap_or_else(|e| error_json(&e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::{
        Collection, Feed, Item, ItemType, Note, SavedSearch, SearchCondition, SearchField,
        SearchMatchMode, SearchOperator,
    };

    fn seeded_db() -> (String, String) {
        let dir =
            std::env::temp_dir().join(format!("scholara-android-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.sqlite");
        let id = {
            let mut db = LibraryDb::open_rw(&path).unwrap();
            let item = Item::new(
                ItemType::JournalArticle,
                "An Example Paper for Testing",
                1_700_000_000_000,
            )
            .unwrap();
            let id = item.id.clone();
            db.insert_item(&item).unwrap();
            id
        };
        (path.to_string_lossy().into_owned(), id)
    }

    /// A small library exercising every sidebar scope: a favourite in
    /// a collection, an unfiled paper, a trashed paper, a saved
    /// search, a feed, a note and a related link.
    fn rich_db(name: &str) -> (String, String, String) {
        let dir = std::env::temp_dir().join(format!(
            "scholara-android-rich-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.sqlite");
        let (alpha, beta) = {
            let mut db = LibraryDb::open_rw(&path).unwrap();
            let now = 1_700_000_000_000;
            let collection = Collection {
                id: ulid::Ulid::new().to_string(),
                name: "Thesis".to_string(),
                parent_id: None,
            };
            db.upsert_collection(&collection, now).unwrap();

            let mut alpha =
                Item::new(ItemType::JournalArticle, "Example Paper Alpha", now).unwrap();
            alpha.year = Some(2024);
            alpha.abstract_text =
                Some("A local-first library keeps papers on your own devices.".to_string());
            alpha.tags = vec!["methods".to_string()];
            alpha.collections = vec![collection.id.clone()];
            let alpha_id = alpha.id.clone();
            db.insert_item(&alpha).unwrap();
            db.set_favorite(&alpha_id, true).unwrap();
            db.set_reading_state(&alpha_id, Some("reading"), Some(2))
                .unwrap();

            let mut beta = Item::new(ItemType::ConferencePaper, "Example Paper Beta", now).unwrap();
            beta.year = Some(2025);
            beta.tags = vec!["sync".to_string()];
            let beta_id = beta.id.clone();
            db.insert_item(&beta).unwrap();

            let gamma = Item::new(ItemType::Book, "Example Book Gamma", now).unwrap();
            let gamma_id = gamma.id.clone();
            db.insert_item(&gamma).unwrap();
            db.delete_item(&gamma_id, now + 1).unwrap();

            db.link_items(&alpha_id, &beta_id, now).unwrap();
            db.upsert_note(&Note {
                id: ulid::Ulid::new().to_string(),
                item_id: alpha_id.clone(),
                body: "An example note.".to_string(),
                created_at: now,
                updated_at: now,
            })
            .unwrap();
            let search = SavedSearch::new(
                "Recent papers",
                SearchMatchMode::All,
                vec![SearchCondition {
                    field: SearchField::Year,
                    operator: SearchOperator::GreaterThan,
                    value: "2023".to_string(),
                }],
                now,
            )
            .unwrap();
            db.upsert_saved_search(&search, now).unwrap();
            db.upsert_feed(&Feed {
                id: ulid::Ulid::new().to_string(),
                name: "Example Journal Feed".to_string(),
                url: "https://example.invalid/feed.xml".to_string(),
                collection_id: collection.id.clone(),
                created_at: now,
                last_refreshed_at: None,
                last_error: None,
            })
            .unwrap();
            (alpha_id, beta_id)
        };
        (path.to_string_lossy().into_owned(), alpha, beta)
    }

    #[test]
    fn list_and_get_round_trip() {
        let (path, id) = seeded_db();
        let list = list_items_json(&path, None, 50, None);
        assert!(list.contains("An Example Paper for Testing"), "{list}");
        assert!(list.contains(&id), "{list}");

        let get = get_item_json(&path, &id);
        assert!(get.contains("An Example Paper for Testing"), "{get}");

        let missing = get_item_json(&path, "01ARZ3NDEKTSV4RRFFQ69G5FAV");
        assert!(missing.contains("error"), "{missing}");
    }

    #[test]
    fn scoped_queries_cover_the_sidebar() {
        let (path, alpha, beta) = rich_db("scopes");
        let query = |filter: &str| query_items_json(&path, filter);

        let all = query(r#"{"scope":"all","sort":"az"}"#);
        assert!(all.contains("Example Paper Alpha"), "{all}");
        assert!(all.contains("Example Paper Beta"), "{all}");
        assert!(!all.contains("Example Book Gamma"), "{all}");
        assert!(all.contains("\"collections\""), "{all}");

        let favorites = query(r#"{"scope":"favorites"}"#);
        assert!(favorites.contains(&alpha), "{favorites}");
        assert!(!favorites.contains(&beta), "{favorites}");

        let unfiled = query(r#"{"scope":"unfiled"}"#);
        assert!(unfiled.contains(&beta), "{unfiled}");
        assert!(!unfiled.contains(&alpha), "{unfiled}");

        let trash = query(r#"{"scope":"trash"}"#);
        assert!(trash.contains("Example Book Gamma"), "{trash}");
        assert!(trash.contains("\"deleted\":true"), "{trash}");

        let queue = query(r#"{"scope":"queue","sort":"queue"}"#);
        assert!(queue.contains(&alpha), "{queue}");
        assert!(queue.contains(&beta), "{queue}");

        let tag = query(r#"{"scope":"tag","tag":"methods"}"#);
        assert!(tag.contains(&alpha), "{tag}");
        assert!(!tag.contains(&beta), "{tag}");

        let duplicates = query(r#"{"scope":"duplicates"}"#);
        assert!(duplicates.contains("\"total\":0"), "{duplicates}");
    }

    #[test]
    fn sidebar_details_and_palette() {
        let (path, alpha, beta) = rich_db("sidebar");

        let sidebar = sidebar_json(&path);
        assert!(sidebar.contains("\"all\":2"), "{sidebar}");
        assert!(sidebar.contains("\"favorites\":1"), "{sidebar}");
        assert!(sidebar.contains("\"trash\":1"), "{sidebar}");
        assert!(sidebar.contains("Thesis"), "{sidebar}");
        assert!(sidebar.contains("Recent papers"), "{sidebar}");
        assert!(sidebar.contains("Example Journal Feed"), "{sidebar}");

        let details = item_details_json(&path, &alpha);
        assert!(details.contains("\"is_favorite\":true"), "{details}");
        assert!(
            details.contains("\"reading_status\":\"reading\""),
            "{details}"
        );
        assert!(details.contains("\"priority\":2"), "{details}");
        assert!(details.contains(&beta), "{details}");
        assert!(details.contains("An example note."), "{details}");
        assert!(details.contains("Thesis"), "{details}");

        let palette = palette_search_json(&path, "local-first");
        assert!(palette.contains("Example Paper Alpha"), "{palette}");
        assert!(palette.contains("\"source\":\"Abstract\""), "{palette}");

        let empty = palette_search_json(&path, "  ");
        assert!(empty.contains("\"passages\":[]"), "{empty}");
    }
}
