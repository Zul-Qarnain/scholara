package org.scholara.android;

/**
 * Thin Java wrapper over {@code libscholara_android.so} (the
 * {@code scholara-android} Rust crate). Every function is a read-only
 * query over a SQLite library file and answers with a JSON string;
 * {@code {"error": "..."}} on failure. The phone never writes the
 * library database — device-local state lives in SharedPreferences
 * (see {@link Store}).
 */
public class Library {
    static {
        System.loadLibrary("scholara_android");
    }

    /** One keyset page of item summaries. {@code cursor} "" = first page. */
    public native String nativeListItems(String dbPath, String cursor, int limit, String query);

    /** One full item by ULID id. */
    public native String nativeGetItem(String dbPath, String id);

    /**
     * Scoped query for the sidebar: {@code filterJson} carries
     * {@code scope} (all/favorites/unfiled/trash/queue/duplicates/
     * collection/tag/saved_search/feed), {@code query},
     * {@code collection_id}, {@code tag}, {@code saved_search_id},
     * {@code sort} (newest/oldest/year/az/queue) and {@code limit}.
     * Answers {@code {"items": [...], "total": N}}; each item also
     * carries its {@code collections} and {@code deleted} flag.
     */
    public native String nativeQueryItems(String dbPath, String filterJson);

    /** Sidebar counts, collections, saved searches, feeds, tags. */
    public native String nativeSidebar(String dbPath);

    /** Full Details payload: item, star/reading state, related, notes, attachments. */
    public native String nativeGetItemDetails(String dbPath, String id);

    /** Command-palette search: matching papers and abstract passages. */
    public native String nativePaletteSearch(String dbPath, String query);
}
