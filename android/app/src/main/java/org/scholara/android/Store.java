package org.scholara.android;

import android.content.Context;
import android.content.SharedPreferences;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.HashSet;
import java.util.Set;
import java.util.UUID;

/**
 * Device-local state that is not library rows: notes, PDF names
 * attached, collection/saved-search names, and the alpha.8 overlay
 * (stars/reading/edits/hidden/manual papers) kept for migration.
 * Since mobile v3 the library itself is the writable SQLite file in
 * {@link LocalDb}; new edits write there directly and clear any stale
 * overlay entry for that paper. Nothing here pretends to have synced.
 */
public final class Store {

    private static final String PREFS = "scholara-local";

    private Store() {
    }

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    // ------------------------------------------------------- JSON maps

    private static JSONObject loadMap(Context context, String key) {
        String raw = prefs(context).getString(key, "");
        if (raw == null || raw.isEmpty()) {
            return new JSONObject();
        }
        try {
            return new JSONObject(raw);
        } catch (JSONException e) {
            return new JSONObject();
        }
    }

    private static void saveMap(Context context, String key, JSONObject map) {
        prefs(context).edit().putString(key, map.toString()).apply();
    }

    // ---------------------------------------------------------- stars

    public static boolean favorite(Context context, String id, boolean fallback) {
        JSONObject map = loadMap(context, "favorites");
        return map.has(id) ? map.optBoolean(id, fallback) : fallback;
    }

    public static void setFavorite(Context context, String id, boolean favorite) {
        JSONObject map = loadMap(context, "favorites");
        try {
            map.put(id, favorite);
        } catch (JSONException ignored) {
            // A boolean value cannot fail to serialise.
        }
        saveMap(context, "favorites", map);
    }

    // -------------------------------------------------- reading state

    /** @return {@code [status, priority]} merged over the library values. */
    public static String readingStatus(Context context, String id, String fallback) {
        JSONObject entry = loadMap(context, "reading").optJSONObject(id);
        return entry == null ? fallback : entry.optString("status", fallback);
    }

    public static int priority(Context context, String id, int fallback) {
        JSONObject entry = loadMap(context, "reading").optJSONObject(id);
        return entry == null ? fallback : entry.optInt("priority", fallback);
    }

    public static void setReading(Context context, String id, String status, int priority) {
        JSONObject map = loadMap(context, "reading");
        try {
            JSONObject entry = new JSONObject();
            entry.put("status", status);
            entry.put("priority", priority);
            map.put(id, entry);
        } catch (JSONException ignored) {
            // Plain strings/ints cannot fail to serialise.
        }
        saveMap(context, "reading", map);
    }

    // ---------------------------------------------------------- notes

    /** The device-local note, or {@code null} when none was saved here. */
    public static String note(Context context, String id) {
        JSONObject map = loadMap(context, "notes");
        return map.has(id) ? map.optString(id, "") : null;
    }

    public static void setNote(Context context, String id, String body) {
        JSONObject map = loadMap(context, "notes");
        try {
            map.put(id, body);
        } catch (JSONException ignored) {
            // A string value cannot fail to serialise.
        }
        saveMap(context, "notes", map);
    }

    // ----------------------------------------------------------- tags

    public static JSONArray addedTags(Context context, String id) {
        JSONArray tags = loadMap(context, "added_tags").optJSONArray(id);
        return tags == null ? new JSONArray() : tags;
    }

    public static void addTag(Context context, String id, String tag) {
        JSONObject map = loadMap(context, "added_tags");
        JSONArray tags = map.optJSONArray(id);
        if (tags == null) {
            tags = new JSONArray();
        }
        for (int i = 0; i < tags.length(); i++) {
            if (tag.equalsIgnoreCase(tags.optString(i))) {
                return;
            }
        }
        tags.put(tag);
        try {
            map.put(id, tags);
        } catch (JSONException ignored) {
            // A string array cannot fail to serialise.
        }
        saveMap(context, "added_tags", map);
    }

    // ----------------------------------------------------- attachments

    /** Display names of PDFs picked on this device for one paper. */
    public static JSONArray attachments(Context context, String id) {
        JSONArray names = loadMap(context, "attachments").optJSONArray(id);
        return names == null ? new JSONArray() : names;
    }

    public static void addAttachment(Context context, String id, String displayName) {
        JSONObject map = loadMap(context, "attachments");
        JSONArray names = map.optJSONArray(id);
        if (names == null) {
            names = new JSONArray();
        }
        names.put(displayName);
        try {
            map.put(id, names);
        } catch (JSONException ignored) {
            // A string array cannot fail to serialise.
        }
        saveMap(context, "attachments", map);
    }

    // ---------------------------------------------------------- edits

    /** Metadata edits made on this device, or {@code null}. */
    public static JSONObject edits(Context context, String id) {
        return loadMap(context, "edits").optJSONObject(id);
    }

    public static void setEdits(Context context, String id, JSONObject edits) {
        JSONObject map = loadMap(context, "edits");
        try {
            map.put(id, edits);
        } catch (JSONException ignored) {
            // The edit form only holds strings/ints/arrays.
        }
        saveMap(context, "edits", map);
    }

    // --------------------------------------------------------- hidden

    /** Papers deleted from view on this device. */
    public static Set<String> hidden(Context context) {
        Set<String> stored = prefs(context).getStringSet("hidden_ids", null);
        return stored == null ? new HashSet<>() : new HashSet<>(stored);
    }

    public static void hide(Context context, String id) {
        Set<String> hidden = hidden(context);
        hidden.add(id);
        prefs(context).edit().putStringSet("hidden_ids", hidden).apply();
    }

    // -------------------------------------------------- manual papers

    /**
     * Papers added by hand on this device. Each record carries both
     * the list-summary shape (title/creators/year/…) and the detail
     * fields (abstract/doi/creator list), so both screens can render
     * it exactly like a library paper. Ids are {@code local:<uuid>}.
     */
    public static JSONArray manualItems(Context context) {
        String raw = prefs(context).getString("manual_items", "");
        if (raw == null || raw.isEmpty()) {
            return new JSONArray();
        }
        try {
            return new JSONArray(raw);
        } catch (JSONException e) {
            return new JSONArray();
        }
    }

    public static JSONObject manualItem(Context context, String id) {
        JSONArray items = manualItems(context);
        for (int i = 0; i < items.length(); i++) {
            JSONObject item = items.optJSONObject(i);
            if (item != null && id.equals(item.optString("id"))) {
                return item;
            }
        }
        return null;
    }

    public static boolean isManual(String id) {
        return id != null && id.startsWith("local:");
    }

    /** Store a new manual paper and return its id. */
    public static String addManualItem(Context context, JSONObject item) {
        String id = "local:" + UUID.randomUUID();
        int seq = prefs(context).getInt("manual_seq", 0) + 1;
        try {
            item.put("id", id);
            item.put("_seq", 100000 + seq);
        } catch (JSONException ignored) {
            // Plain strings/ints cannot fail to serialise.
        }
        JSONArray items = manualItems(context);
        items.put(item);
        prefs(context).edit()
                .putString("manual_items", items.toString())
                .putInt("manual_seq", seq)
                .apply();
        return id;
    }

    /** Replace a manual paper's fields after an edit. */
    public static void updateManualItem(Context context, String id, JSONObject fields) {
        JSONArray items = manualItems(context);
        for (int i = 0; i < items.length(); i++) {
            JSONObject item = items.optJSONObject(i);
            if (item != null && id.equals(item.optString("id"))) {
                JSONArray names = fields.names();
                for (int n = 0; names != null && n < names.length(); n++) {
                    String name = names.optString(n);
                    try {
                        item.put(name, fields.opt(name));
                    } catch (JSONException ignored) {
                        // Copied JSON values always serialise.
                    }
                }
            }
        }
        prefs(context).edit().putString("manual_items", items.toString()).apply();
    }

    // -------------------------------------------------------- selection

    public static String selectedId(Context context) {
        return prefs(context).getString("selected_id", "");
    }

    public static void setSelectedId(Context context, String id) {
        prefs(context).edit().putString("selected_id", id).apply();
    }


    // ------------------------------------------------- v3 collections

    /** Collection names (empty collections persist here). */
    public static java.util.List<String> collections(Context context) {
        java.util.List<String> names = new java.util.ArrayList<>();
        String raw = prefs(context).getString("collections", "");
        try {
            JSONArray array = raw == null || raw.isEmpty()
                    ? new JSONArray() : new JSONArray(raw);
            for (int i = 0; i < array.length(); i++) {
                names.add(array.optString(i));
            }
        } catch (JSONException ignored) {
            // Corrupt preference reads as no collections.
        }
        return names;
    }

    public static void addCollection(Context context, String name) {
        java.util.List<String> names = collections(context);
        if (!name.trim().isEmpty() && !names.contains(name.trim())) {
            names.add(name.trim());
            prefs(context).edit()
                    .putString("collections", new JSONArray(names).toString())
                    .apply();
        }
    }

    /** Saved searches as [{name, query}]. */
    public static JSONArray savedSearches(Context context) {
        String raw = prefs(context).getString("saved_searches", "");
        try {
            return raw == null || raw.isEmpty() ? new JSONArray() : new JSONArray(raw);
        } catch (JSONException e) {
            return new JSONArray();
        }
    }

    public static void addSavedSearch(Context context, String name, String query) {
        JSONArray searches = savedSearches(context);
        for (int i = 0; i < searches.length(); i++) {
            JSONObject existing = searches.optJSONObject(i);
            if (existing != null && name.equals(existing.optString("name"))) {
                return;
            }
        }
        JSONObject entry = new JSONObject();
        try {
            entry.put("name", name);
            entry.put("query", query);
        } catch (JSONException ignored) {
            // Plain strings cannot fail to serialise.
        }
        searches.put(entry);
        prefs(context).edit().putString("saved_searches", searches.toString()).apply();
    }

    // ------------------------------------------------------- undo etc

    /** Ids trashed from Details, so Library can offer Undo on return. */
    public static void setPendingUndo(Context context, java.util.List<String> ids) {
        prefs(context).edit()
                .putString("pending_undo", new JSONArray(ids).toString()).apply();
    }

    public static java.util.List<String> takePendingUndo(Context context) {
        java.util.List<String> ids = new java.util.ArrayList<>();
        String raw = prefs(context).getString("pending_undo", "");
        prefs(context).edit().remove("pending_undo").apply();
        try {
            JSONArray array = raw == null || raw.isEmpty()
                    ? new JSONArray() : new JSONArray(raw);
            for (int i = 0; i < array.length(); i++) {
                ids.add(array.optString(i));
            }
        } catch (JSONException ignored) {
            // Nothing to undo.
        }
        return ids;
    }

    /**
     * Drop alpha.8 overlay entries for one paper after its fields were
     * written to {@link LocalDb}, so the stale overlay cannot win.
     */
    public static void clearOverlay(Context context, String id) {
        String[] maps = {"favorites", "reading", "edits", "added_tags"};
        for (String key : maps) {
            JSONObject map = loadMap(context, key);
            if (map.has(id)) {
                map.remove(id);
                saveMap(context, key, map);
            }
        }
    }

    /**
     * One-time migration from alpha.8: papers added by hand move into
     * the writable database (with their overlay applied); the bundled
     * example library does not — v3 starts empty. Returns true when a
     * migration ran.
     */
    public static boolean migrateManualItems(Context context) {
        if (prefs(context).getBoolean("migrated_v3", false)) {
            return false;
        }
        prefs(context).edit().putBoolean("migrated_v3", true).apply();
        JSONArray manual = manualItems(context);
        Set<String> hidden = hidden(context);
        LocalDb db = LocalDb.get(context);
        for (int i = 0; i < manual.length(); i++) {
            JSONObject item = manual.optJSONObject(i);
            if (item == null || hidden.contains(item.optString("id"))) {
                continue;
            }
            db.insert(applyLocal(context, item));
        }
        return manual.length() > 0;
    }

    // ------------------------------------------- backup settings blob

    /** Everything in both preference files, for settings.json in a backup. */
    public static JSONObject exportSettings(Context context) {
        JSONObject out = new JSONObject();
        try {
            out.put("scholara", prefsToJson(
                    context.getSharedPreferences("scholara", Context.MODE_PRIVATE)));
            out.put("scholara-local", prefsToJson(prefs(context)));
        } catch (JSONException ignored) {
            // Preference values are JSON-safe by construction below.
        }
        return out;
    }

    private static JSONObject prefsToJson(SharedPreferences preferences)
            throws JSONException {
        JSONObject out = new JSONObject();
        for (java.util.Map.Entry<String, ?> entry : preferences.getAll().entrySet()) {
            Object value = entry.getValue();
            if (value instanceof Set) {
                out.put(entry.getKey(), new JSONArray((Set<?>) value));
            } else if (value != null) {
                out.put(entry.getKey(), value);
            }
        }
        return out;
    }

    /** Restore both preference files from a backup's settings.json. */
    public static void importSettings(Context context, JSONObject settings) {
        importPrefs(context.getSharedPreferences("scholara", Context.MODE_PRIVATE),
                settings.optJSONObject("scholara"));
        importPrefs(prefs(context), settings.optJSONObject("scholara-local"));
    }

    private static void importPrefs(SharedPreferences preferences, JSONObject values) {
        if (values == null) {
            return;
        }
        SharedPreferences.Editor editor = preferences.edit().clear();
        JSONArray names = values.names();
        for (int i = 0; names != null && i < names.length(); i++) {
            String key = names.optString(i);
            Object value = values.opt(key);
            if (value instanceof String) {
                editor.putString(key, (String) value);
            } else if (value instanceof Boolean) {
                editor.putBoolean(key, (Boolean) value);
            } else if (value instanceof Integer) {
                editor.putInt(key, (Integer) value);
            } else if (value instanceof Long) {
                editor.putLong(key, (Long) value);
            } else if (value instanceof JSONArray) {
                Set<String> set = new HashSet<>();
                JSONArray array = (JSONArray) value;
                for (int j = 0; j < array.length(); j++) {
                    set.add(array.optString(j));
                }
                editor.putStringSet(key, set);
            }
        }
        editor.apply();
    }

    /**
     * Merge the device-local overlay into one list-summary-shaped
     * paper (library or manual): metadata edits, star, reading
     * state and added tags. Mutates and returns {@code item}.
     */
    public static JSONObject applyLocal(Context context, JSONObject item) {
        String id = item.optString("id");
        JSONObject edits = edits(context, id);
        if (edits != null) {
            String[] fields = {"title", "creators", "container_title", "doi"};
            for (String field : fields) {
                if (edits.has(field)) {
                    try {
                        item.put(field, edits.optString(field));
                    } catch (JSONException ignored) {
                        // Plain strings cannot fail to serialise.
                    }
                }
            }
            if (edits.has("year")) {
                try {
                    if (edits.isNull("year")) {
                        item.put("year", JSONObject.NULL);
                    } else {
                        item.put("year", edits.optInt("year"));
                    }
                } catch (JSONException ignored) {
                    // Plain ints cannot fail to serialise.
                }
            }
            if (edits.has("tags")) {
                try {
                    item.put("tags", edits.optJSONArray("tags"));
                } catch (JSONException ignored) {
                    // A string array cannot fail to serialise.
                }
            }
        }
        try {
            item.put("is_favorite",
                    favorite(context, id, item.optBoolean("is_favorite", false)));
            item.put("reading_status", readingStatus(context, id,
                    item.optString("reading_status", "unread")));
            item.put("priority", priority(context, id, item.optInt("priority", 0)));
            JSONArray tags = Ui.array(item, "tags");
            JSONArray added = addedTags(context, id);
            for (int i = 0; i < added.length(); i++) {
                String tag = added.optString(i);
                boolean present = false;
                for (int t = 0; t < tags.length(); t++) {
                    if (tag.equalsIgnoreCase(tags.optString(t))) {
                        present = true;
                    }
                }
                if (!present && !tag.isEmpty()) {
                    tags.put(tag);
                }
            }
            item.put("tags", tags);
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        return item;
    }
}
