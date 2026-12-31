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
 * Device-local state. The Rust core is read-only on the phone (the
 * single-writer rule: only {@code scholara-d} writes a library), so
 * everything the user changes here — stars, reading state, notes,
 * tags added, metadata edits, papers added by hand, papers deleted
 * from view, PDF names attached — is kept in SharedPreferences and
 * merged over the library when it is shown. Nothing here pretends to
 * have synced; when phone sync lands, this is the overlay it will
 * replay into the core.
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
