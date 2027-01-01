package org.scholara.android;

import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.sqlite.SQLiteDatabase;
import android.database.sqlite.SQLiteException;
import android.database.sqlite.SQLiteOpenHelper;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.UUID;

/**
 * The phone's own writable library: a SQLite file in app storage
 * ({@code library.sqlite}), owned by this app alone.
 *
 * <p>Single-writer rule, mobile edition: the desktop library is written
 * only by the desktop core, and this database is written only by this
 * app process (every mutation goes through this class, on the UI
 * thread, one statement at a time). It is <em>not</em> the desktop
 * {@code scholara-db} schema and never pretends to be synced — when
 * phone sync lands it will replay from here. Until then this file is
 * the library, which is why delete/trash/restore and backup operate on
 * it directly and really mutate it.
 *
 * <p>First launch creates an <em>empty</em> library. Example papers
 * exist only behind the explicitly labelled demo action in Settings
 * (see {@link ExampleLibrary}).
 *
 * <p>Write failures are signalled, never swallowed: {@link #insert}
 * and {@link #update} throw {@link IllegalStateException} when no row
 * was written, so the UI cannot toast "Saved" for a write that did
 * not happen.
 */
public final class LocalDb extends SQLiteOpenHelper {

    public static final String DB_NAME = "library.sqlite";
    /** Schema version; backup restore refuses anything else. */
    public static final int DB_VERSION = 1;

    /** The exact items columns, in schema order (restore validation). */
    public static final String[] ITEM_COLUMNS = {
            "id", "title", "creators", "creator_list", "year", "date",
            "container_title", "doi", "url", "abstract_text", "item_type",
            "tags", "collections", "is_favorite", "reading_status",
            "priority", "deleted", "seq"};

    private static LocalDb instance;
    private static Context appContext;

    private LocalDb(Context context) {
        super(context.getApplicationContext(), DB_NAME, null, DB_VERSION);
        appContext = context.getApplicationContext();
    }

    public static synchronized LocalDb get(Context context) {
        if (instance == null) {
            instance = new LocalDb(context);
        }
        return instance;
    }

    /** Close and forget the helper (backup restore swaps the file). */
    public static synchronized void closeInstance() {
        if (instance != null) {
            instance.close();
            instance = null;
        }
    }

    public static File dbFile(Context context) {
        return context.getDatabasePath(DB_NAME);
    }

    @Override
    public void onCreate(SQLiteDatabase db) {
        db.execSQL("CREATE TABLE items ("
                + "id TEXT PRIMARY KEY,"
                + "title TEXT NOT NULL,"
                + "creators TEXT NOT NULL DEFAULT '',"
                + "creator_list TEXT NOT NULL DEFAULT '[]',"
                + "year INTEGER,"
                + "date TEXT NOT NULL DEFAULT '',"
                + "container_title TEXT NOT NULL DEFAULT '',"
                + "doi TEXT NOT NULL DEFAULT '',"
                + "url TEXT NOT NULL DEFAULT '',"
                + "abstract_text TEXT NOT NULL DEFAULT '',"
                + "item_type TEXT NOT NULL DEFAULT 'journal_article',"
                + "tags TEXT NOT NULL DEFAULT '[]',"
                + "collections TEXT NOT NULL DEFAULT '[]',"
                + "is_favorite INTEGER NOT NULL DEFAULT 0,"
                + "reading_status TEXT NOT NULL DEFAULT 'unread',"
                + "priority INTEGER NOT NULL DEFAULT 0,"
                + "deleted INTEGER NOT NULL DEFAULT 0,"
                + "seq INTEGER NOT NULL DEFAULT 0)");
        db.execSQL("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)");
    }

    @Override
    public void onUpgrade(SQLiteDatabase db, int oldVersion, int newVersion) {
        // Version 1 is the first writable schema; future migrations add
        // columns here instead of dropping the user's library.
    }

    @Override
    public void onDowngrade(SQLiteDatabase db, int oldVersion, int newVersion) {
        // A newer library file must never be silently recreated empty
        // by Android's corruption handling; refuse loudly instead.
        throw new SQLiteException("Library database version " + oldVersion
                + " is newer than this app supports (" + newVersion + ").");
    }

    /**
     * Flush the WAL into the main file so a copied library.sqlite is
     * complete on its own. The cursor is actually stepped — merely
     * opening and closing the raw query does not run the pragma.
     */
    public void checkpointWal() {
        try (Cursor cursor = getWritableDatabase()
                .rawQuery("PRAGMA wal_checkpoint(FULL)", null)) {
            if (cursor.moveToFirst()) {
                cursor.getInt(0);
            }
        }
    }

    // ------------------------------------------------------------ read

    /** Every paper, trashed included, oldest first (seq order). */
    public List<JSONObject> allItems() {
        List<JSONObject> items = new ArrayList<>();
        try (Cursor cursor = getReadableDatabase().query("items", null, null,
                null, null, null, "seq ASC")) {
            while (cursor.moveToNext()) {
                items.add(rowToJson(cursor));
            }
        }
        return items;
    }

    public JSONObject item(String id) {
        try (Cursor cursor = getReadableDatabase().query("items", null,
                "id = ?", new String[]{id}, null, null, null)) {
            return cursor.moveToFirst() ? rowToJson(cursor) : null;
        }
    }

    public int count() {
        try (Cursor cursor = getReadableDatabase()
                .rawQuery("SELECT COUNT(*) FROM items", null)) {
            return cursor.moveToFirst() ? cursor.getInt(0) : 0;
        }
    }

    /** Read by column name, never positionally. */
    private JSONObject rowToJson(Cursor cursor) {
        JSONObject item = new JSONObject();
        try {
            item.put("id", text(cursor, "id"));
            item.put("title", text(cursor, "title"));
            item.put("creators", text(cursor, "creators"));
            item.put("creator_list", parseArray(text(cursor, "creator_list")));
            int yearColumn = cursor.getColumnIndexOrThrow("year");
            if (cursor.isNull(yearColumn)) {
                item.put("year", JSONObject.NULL);
            } else {
                int year = cursor.getInt(yearColumn);
                item.put("year", year > 0 ? year : JSONObject.NULL);
            }
            item.put("date", text(cursor, "date"));
            item.put("container_title", text(cursor, "container_title"));
            item.put("doi", text(cursor, "doi"));
            item.put("url", text(cursor, "url"));
            item.put("abstract_text", text(cursor, "abstract_text"));
            item.put("item_type", text(cursor, "item_type"));
            item.put("tags", parseArray(text(cursor, "tags")));
            item.put("collections", parseArray(text(cursor, "collections")));
            item.put("is_favorite", integer(cursor, "is_favorite") != 0);
            item.put("reading_status", text(cursor, "reading_status"));
            item.put("priority", integer(cursor, "priority"));
            item.put("deleted", integer(cursor, "deleted") != 0);
            item.put("_seq", integer(cursor, "seq"));
        } catch (JSONException ignored) {
            // Column values are plain strings/ints/arrays.
        }
        return item;
    }

    private static String text(Cursor cursor, String column) {
        String value = cursor.getString(cursor.getColumnIndexOrThrow(column));
        return value == null ? "" : value;
    }

    private static int integer(Cursor cursor, String column) {
        return cursor.getInt(cursor.getColumnIndexOrThrow(column));
    }

    private static JSONArray parseArray(String raw) {
        try {
            return raw == null ? new JSONArray() : new JSONArray(raw);
        } catch (JSONException e) {
            return new JSONArray();
        }
    }

    // ----------------------------------------------------------- write

    private int nextSeq(SQLiteDatabase db) {
        try (Cursor cursor = db.rawQuery(
                "SELECT COALESCE(MAX(seq), 0) FROM items", null)) {
            return (cursor.moveToFirst() ? cursor.getInt(0) : 0) + 1;
        }
    }

    private ContentValues values(JSONObject item, boolean includeId) {
        ContentValues values = new ContentValues();
        if (includeId) {
            values.put("id", item.optString("id"));
        }
        values.put("title", Ui.str(item, "title"));
        String creators = Ui.str(item, "creators");
        values.put("creators", creators);
        JSONArray creatorList = Ui.array(item, "creator_list");
        if (creatorList.length() == 0 && !creators.trim().isEmpty()) {
            // Regenerate from the creators string rather than storing
            // an empty list that citations would read as no authors.
            creatorList = Store.creatorList(creators);
        }
        values.put("creator_list", creatorList.toString());
        int year = item.isNull("year") ? 0 : item.optInt("year");
        if (year <= 0 || year >= 10000) {
            values.putNull("year");
        } else {
            values.put("year", year);
        }
        values.put("date", Ui.str(item, "date"));
        values.put("container_title", Ui.str(item, "container_title"));
        // A pasted doi.org URL / doi: prefix is stored as the bare DOI.
        String doi = Ui.str(item, "doi");
        String normalisedDoi = MobileLogic.normaliseDoi(doi);
        values.put("doi", normalisedDoi.isEmpty() ? doi.trim() : normalisedDoi);
        values.put("url", Ui.str(item, "url"));
        values.put("abstract_text", Ui.str(item, "abstract_text"));
        String type = Ui.str(item, "item_type");
        if (type.isEmpty()) {
            type = Ui.str(item, "type");
        }
        values.put("item_type", type.isEmpty() ? "journal_article"
                : type.replace('-', '_'));
        values.put("tags", Ui.array(item, "tags").toString());
        values.put("collections", Ui.array(item, "collections").toString());
        values.put("is_favorite", item.optBoolean("is_favorite", false) ? 1 : 0);
        String status = item.optString("reading_status", "unread");
        values.put("reading_status",
                ("reading".equals(status) || "read".equals(status))
                        ? status : "unread");
        values.put("priority",
                Math.max(0, Math.min(3, item.optInt("priority", 0))));
        values.put("deleted", item.optBoolean("deleted", false) ? 1 : 0);
        return values;
    }

    /**
     * Insert one paper (id assigned when absent) and return its id.
     * The record shape matches the list/detail JSON the UI renders.
     *
     * @throws IllegalStateException when the row was not written.
     */
    public String insert(JSONObject item) {
        SQLiteDatabase db = getWritableDatabase();
        String id = item.optString("id");
        if (id.isEmpty()) {
            id = "local:" + UUID.randomUUID();
            try {
                item.put("id", id);
            } catch (JSONException ignored) {
                // A string id cannot fail to serialise.
            }
        }
        ContentValues values = values(item, true);
        // Preserve an explicit order (restore/migration) when present.
        int seq = item.optInt("_seq", 0);
        values.put("seq", seq > 0 ? seq : nextSeq(db));
        long row = db.insertWithOnConflict("items", null, values,
                SQLiteDatabase.CONFLICT_REPLACE);
        if (row < 0) {
            throw new IllegalStateException(
                    "Could not save the paper to the library.");
        }
        return id;
    }

    /**
     * Replace the stored fields of one paper (edit/star/reading/tags).
     *
     * @throws IllegalStateException when no such paper exists, so a
     *         stale screen cannot silently "save" into the void.
     */
    public void update(String id, JSONObject item) {
        if (updateChecked(id, item) == 0) {
            throw new IllegalStateException(
                    "That paper is no longer in the library.");
        }
    }

    /** As {@link #update}, returning rows changed instead of throwing. */
    public int updateChecked(String id, JSONObject item) {
        return getWritableDatabase().update("items", values(item, false),
                "id = ?", new String[]{id});
    }

    /** Move papers to Trash ({@code deleted=true}) or restore them. */
    public void setDeleted(List<String> ids, boolean deleted) {
        if (ids.isEmpty()) {
            return;
        }
        SQLiteDatabase db = getWritableDatabase();
        ContentValues values = new ContentValues();
        values.put("deleted", deleted ? 1 : 0);
        db.beginTransaction();
        try {
            for (String id : ids) {
                db.update("items", values, "id = ?", new String[]{id});
            }
            db.setTransactionSuccessful();
        } finally {
            db.endTransaction();
        }
    }

    /**
     * Permanently delete rows. There is no undo past this call.
     * Device-local data for each deleted id (note, attachment names,
     * overlay) is purged too, so it cannot resurrect if a paper with
     * the same id is added again.
     */
    public void deletePermanently(List<String> ids) {
        if (ids.isEmpty()) {
            return;
        }
        SQLiteDatabase db = getWritableDatabase();
        List<String> deleted = new ArrayList<>();
        db.beginTransaction();
        try {
            for (String id : ids) {
                if (db.delete("items", "id = ?", new String[]{id}) > 0) {
                    deleted.add(id);
                }
            }
            db.setTransactionSuccessful();
        } finally {
            db.endTransaction();
        }
        purgeLocalData(deleted);
    }

    /** Permanently delete everything currently in Trash. */
    public int emptyTrash() {
        List<String> ids = new ArrayList<>();
        try (Cursor cursor = getReadableDatabase().query("items",
                new String[]{"id"}, "deleted != 0", null, null, null, null)) {
            while (cursor.moveToNext()) {
                ids.add(cursor.getString(0));
            }
        }
        int removed = getWritableDatabase()
                .delete("items", "deleted != 0", null);
        if (removed > 0) {
            purgeLocalData(ids);
        }
        return removed;
    }

    private void purgeLocalData(List<String> ids) {
        if (appContext == null) {
            return;
        }
        for (String id : ids) {
            Store.purgePaperData(appContext, id);
        }
    }

    /**
     * Replace the whole library (cross-platform backup restore).
     * Transactional: any failure rolls back to the previous library.
     * List order becomes seq order, so callers sort by addedOrder.
     *
     * @throws IllegalArgumentException on duplicate paper ids.
     */
    public void replaceAll(List<JSONObject> items) {
        Set<String> seen = new HashSet<>();
        for (JSONObject item : items) {
            String id = item.optString("id");
            if (!id.isEmpty() && !seen.add(id)) {
                throw new IllegalArgumentException(
                        "Backup contains duplicate paper id " + id + ".");
            }
        }
        SQLiteDatabase db = getWritableDatabase();
        db.beginTransaction();
        try {
            db.delete("items", null, null);
            int seq = 1;
            for (JSONObject item : items) {
                if (item.optString("id").isEmpty()) {
                    try {
                        item.put("id", "local:" + UUID.randomUUID());
                    } catch (JSONException ignored) {
                        // A string id cannot fail to serialise.
                    }
                }
                ContentValues values = values(item, true);
                values.put("seq", seq++);
                long row = db.insertWithOnConflict("items", null, values,
                        SQLiteDatabase.CONFLICT_REPLACE);
                if (row < 0) {
                    throw new IllegalStateException(
                            "Could not restore paper "
                                    + item.optString("id") + ".");
                }
            }
            db.setTransactionSuccessful();
        } finally {
            db.endTransaction();
        }
    }

    // ----------------------------------------------------- collections

    /** Rename a collection in every paper's membership list. */
    public int renameCollectionInItems(String oldName, String newName) {
        return rewriteCollections(oldName, newName);
    }

    /** Remove a collection from every paper's membership list. */
    public int removeCollectionFromItems(String name) {
        return rewriteCollections(name, null);
    }

    private int rewriteCollections(String from, String to) {
        int changed = 0;
        SQLiteDatabase db = getWritableDatabase();
        db.beginTransaction();
        try {
            for (JSONObject item : allItems()) {
                JSONArray collections = Ui.array(item, "collections");
                JSONArray next = new JSONArray();
                boolean touched = false;
                for (int i = 0; i < collections.length(); i++) {
                    String entry = collections.optString(i);
                    if (entry.equals(from)) {
                        touched = true;
                        if (to != null) {
                            next.put(to);
                        }
                    } else if (!entry.isEmpty()) {
                        next.put(entry);
                    }
                }
                if (touched) {
                    ContentValues values = new ContentValues();
                    values.put("collections", next.toString());
                    changed += db.update("items", values, "id = ?",
                            new String[]{item.optString("id")});
                }
            }
            db.setTransactionSuccessful();
        } finally {
            db.endTransaction();
        }
        return changed;
    }

    // ------------------------------------------------------------ meta

    public String meta(String key) {
        try (Cursor cursor = getReadableDatabase().query("meta",
                new String[]{"value"}, "key = ?", new String[]{key},
                null, null, null)) {
            return cursor.moveToFirst() ? cursor.getString(0) : null;
        }
    }

    public void setMeta(String key, String value) {
        ContentValues values = new ContentValues();
        values.put("key", key);
        values.put("value", value);
        long row = getWritableDatabase().insertWithOnConflict("meta", null,
                values, SQLiteDatabase.CONFLICT_REPLACE);
        if (row < 0) {
            throw new IllegalStateException("Could not save library metadata.");
        }
    }
}
