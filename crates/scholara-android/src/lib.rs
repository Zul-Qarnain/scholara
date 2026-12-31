//! Android JNI bridge for Scholara.
//!
//! GPUI has no Android backend (gpui-pre-platform 0.3.14 ships
//! linux/macos/windows/ios/wasm only), so the Android app is a small
//! native shell whose data comes from here: two read-only queries over a
//! `library.sqlite` file, answered as JSON strings.
//!
//! Everything is read-only (`LibraryDb::open_ro`): the phone app never
//! writes the library DB, so the single-writer rule (only `scholara-d`
//! opens read-write) is untouched — there is no daemon on a phone, and
//! no second writer either. Syncing a library onto the phone (folder/
//! S3/Git transport export → copy in) is future work; see
//! `docs/FEATURE_GAP.md`.
//!
//! The helpers below are plain Rust (host-testable); the JNI layer is a
//! thin `bind_java_type!` wrapper that converts Java strings in/out.

use jni::bind_java_type;
use jni::objects::JString;
use jni::sys::jint;
use scholara_db::LibraryDb;
use scholara_models::{ItemFilter, Page};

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
        Ok(JString::from_str(env, &json)?)
    }

    fn native_get_item<'local>(
        env: &mut jni::Env<'local>,
        _this: Library<'local>,
        db_path: JString<'local>,
        id: JString<'local>,
    ) -> Result<JString<'local>, Self::Error> {
        let json = get_item_json(&jstring(env, &db_path), &jstring(env, &id));
        Ok(JString::from_str(env, &json)?)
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

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::{Item, ItemType};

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
}
