package org.scholara.android;

import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.sqlite.SQLiteDatabase;
import android.database.sqlite.SQLiteOpenHelper;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.List;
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
 */
public final class LocalDb extends SQLiteOpenHelper {

    public static final String DB_NAME = "library.sqlite";
    private static final int DB_VERSION = 1;

    private static LocalDb instance;

    private LocalDb(Context context) {
        super(context.getApplicationContext(), DB_NAME, null, DB_VERSION);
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

    // ------------------------------------------------------------ read

    /** Every paper, trashed included, oldest first (seq order). */
    public List<JSONObject> allItems() {
        List<JSONObject> items = new ArrayList<>();
        try (Cursor cursor = getReadableDatabase().query("items", null, null, null,
                null, null, "seq ASC")) {
            while (cursor.moveToNext()) {
                items.add(rowToJson(cursor));
            }
        }
        return items;
    }

    public JSONObject item(String id) {
        try (Cursor cursor = getReadableDatabase().query("items", null, "id = ?",
                new String[]{id}, null, null, null)) {
            return cursor.moveToFirst() ? rowToJson(cursor) : null;
        }
    }

    public int count() {
        try (Cursor cursor = getReadableDatabase()
                .rawQuery("SELECT COUNT(*) FROM items", null)) {
            return cursor.moveToFirst() ? cursor.getInt(0) : 0;
        }
    }

    private JSONObject rowToJson(Cursor cursor) {
        JSONObject item = new JSONObject();
        try {
            item.put("id", cursor.getString(0));
            item.put("title", cursor.getString(1));
            item.put("creators", cursor.getString(2));
            item.put("creator_list", parseArray(cursor.getString(3)));
            if (cursor.isNull(4)) {
                item.put("year", JSONObject.NULL);
            } else {
                item.put("year", cursor.getInt(4));
            }
            item.put("date", cursor.getString(5));
            item.put("container_title", cursor.getString(6));
            item.put("doi", cursor.getString(7));
            item.put("url", cursor.getString(8));
            item.put("abstract_text", cursor.getString(9));
            item.put("item_type", cursor.getString(10));
            item.put("tags", parseArray(cursor.getString(11)));
            item.put("collections", parseArray(cursor.getString(12)));
            item.put("is_favorite", cursor.getInt(13) != 0);
            item.put("reading_status", cursor.getString(14));
            item.put("priority", cursor.getInt(15));
            item.put("deleted", cursor.getInt(16) != 0);
            item.put("_seq", cursor.getInt(17));
        } catch (JSONException ignored) {
            // Column values are plain strings/ints/arrays.
        }
        return item;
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
        try (Cursor cursor = db.rawQuery("SELECT COALESCE(MAX(seq), 0) FROM items", null)) {
            return (cursor.moveToFirst() ? cursor.getInt(0) : 0) + 1;
        }
    }

    private ContentValues values(JSONObject item, boolean includeId) {
        ContentValues values = new ContentValues();
        if (includeId) {
            values.put("id", item.optString("id"));
        }
        values.put("title", Ui.str(item, "title"));
        values.put("creators", Ui.str(item, "creators"));
        values.put("creator_list", Ui.array(item, "creator_list").toString());
        if (item.isNull("year")) {
            values.putNull("year");
        } else {
            values.put("year", item.optInt("year"));
        }
        values.put("date", Ui.str(item, "date"));
        values.put("container_title", Ui.str(item, "container_title"));
        values.put("doi", Ui.str(item, "doi"));
        values.put("url", Ui.str(item, "url"));
        values.put("abstract_text", Ui.str(item, "abstract_text"));
        String type = Ui.str(item, "item_type");
        values.put("item_type", type.isEmpty() ? "journal_article" : type);
        values.put("tags", Ui.array(item, "tags").toString());
        values.put("collections", Ui.array(item, "collections").toString());
        values.put("is_favorite", item.optBoolean("is_favorite", false) ? 1 : 0);
        String status = item.optString("reading_status", "unread");
        values.put("reading_status", status.isEmpty() ? "unread" : status);
        values.put("priority", item.optInt("priority", 0));
        values.put("deleted", item.optBoolean("deleted", false) ? 1 : 0);
        return values;
    }

    /**
     * Insert one paper (id assigned when absent) and return its id.
     * The record shape matches the list/detail JSON the UI renders.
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
        values.put("seq", nextSeq(db));
        db.insertWithOnConflict("items", null, values, SQLiteDatabase.CONFLICT_REPLACE);
        return id;
    }

    /** Replace the stored fields of one paper (edit/star/reading/tags). */
    public void update(String id, JSONObject item) {
        getWritableDatabase().update("items", values(item, false), "id = ?",
                new String[]{id});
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

    /** Permanently delete rows. There is no undo past this call. */
    public void deletePermanently(List<String> ids) {
        if (ids.isEmpty()) {
            return;
        }
        SQLiteDatabase db = getWritableDatabase();
        db.beginTransaction();
        try {
            for (String id : ids) {
                db.delete("items", "id = ?", new String[]{id});
            }
            db.setTransactionSuccessful();
        } finally {
            db.endTransaction();
        }
    }

    /** Permanently delete everything currently in Trash. */
    public int emptyTrash() {
        return getWritableDatabase().delete("items", "deleted != 0", null);
    }

    /** Replace the whole library (cross-platform backup restore). */
    public void replaceAll(List<JSONObject> items) {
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
                db.insertWithOnConflict("items", null, values,
                        SQLiteDatabase.CONFLICT_REPLACE);
            }
            db.setTransactionSuccessful();
        } finally {
            db.endTransaction();
        }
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
        getWritableDatabase().insertWithOnConflict("meta", null, values,
                SQLiteDatabase.CONFLICT_REPLACE);
    }
}
