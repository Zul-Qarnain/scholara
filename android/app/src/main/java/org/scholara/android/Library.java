package org.scholara.android;

/**
 * Thin Java wrapper over `libscholara_android.so` (the `scholara-android`
 * Rust crate). Both functions are read-only queries over a SQLite library
 * file and answer with JSON strings; `{"error": "..."}` on failure.
 */
public class Library {
    static {
        System.loadLibrary("scholara_android");
    }

    /** One keyset page of item summaries. {@code cursor} "" = first page. */
    public native String nativeListItems(String dbPath, String cursor, int limit, String query);

    /** One full item by ULID id. */
    public native String nativeGetItem(String dbPath, String id);
}
