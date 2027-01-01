package org.scholara.android;

import android.content.Context;
import android.content.SharedPreferences;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import java.util.UUID;

/**
 * Device-local state that is not library rows: notes, PDF names
 * attached, collection/saved-search names, and the alpha.8 overlay
 * (stars/reading/edits/hidden/manual papers) kept for migration.
 * Since mobile v3 the library itself is the writable SQLite file in
 * {@link LocalDb}; new edits write there directly and clear any stale
 * overlay entry for that paper. Nothing here pretends to have synced.
 *
 * <p>Robustness rules: a corrupt JSON preference is copied aside to
 * {@code <key>_corrupt_backup} (and recorded in
 * {@code store_corrupt_keys}) before any setter can overwrite it, so
 * one bad blob never silently wipes every note/favorite; user-data
 * writes use {@code commit()} rather than {@code apply()} so a kill
 * or reboot right after saving cannot lose them.
 */
public final class Store {

    private static final String PREFS = "scholara-local";
    private static final String APP_PREFS = "scholara";

    private Store() {
    }

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    private static SharedPreferences appPrefs(Context context) {
        return context.getSharedPreferences(APP_PREFS, Context.MODE_PRIVATE);
    }

    // ------------------------------------------------------- JSON maps

    /**
     * Preserve a corrupt raw value aside (once per distinct value) and
     * record the key as corrupt, instead of reading it as empty and
     * letting the next setter wipe the original data for good.
     */
    private static void preserveCorrupt(Context context, String key, String raw) {
        SharedPreferences preferences = prefs(context);
        String backupKey = key + "_corrupt_backup";
        Set<String> corrupt = new HashSet<>(
                preferences.getStringSet("store_corrupt_keys", new HashSet<>()));
        boolean changed = corrupt.add(key);
        if (!raw.equals(preferences.getString(backupKey, null))) {
            preferences.edit().putString(backupKey, raw)
                    .putStringSet("store_corrupt_keys", corrupt).commit();
        } else if (changed) {
            preferences.edit()
                    .putStringSet("store_corrupt_keys", corrupt).commit();
        }
    }

    /** True when a stored JSON blob was corrupt and preserved aside. */
    public static boolean hasCorruptData(Context context) {
        return !prefs(context)
                .getStringSet("store_corrupt_keys", new HashSet<>()).isEmpty();
    }

    /** Names of the preference keys found corrupt (preserved aside). */
    public static Set<String> corruptDataKeys(Context context) {
        return new HashSet<>(prefs(context)
                .getStringSet("store_corrupt_keys", new HashSet<>()));
    }

    private static JSONObject loadMap(Context context, String key) {
        String raw = prefs(context).getString(key, "");
        if (raw == null || raw.isEmpty()) {
            return new JSONObject();
        }
        try {
            return new JSONObject(raw);
        } catch (JSONException e) {
            preserveCorrupt(context, key, raw);
            return new JSONObject();
        }
    }

    private static JSONArray loadArray(Context context, String key) {
        String raw = prefs(context).getString(key, "");
        if (raw == null || raw.isEmpty()) {
            return new JSONArray();
        }
        try {
            return new JSONArray(raw);
        } catch (JSONException e) {
            preserveCorrupt(context, key, raw);
            return new JSONArray();
        }
    }

    /** commit(), not apply(): notes/settings must survive a kill. */
    private static void saveMap(Context context, String key, JSONObject map) {
        prefs(context).edit().putString(key, map.toString()).commit();
    }

    private static void saveArray(Context context, String key, JSONArray array) {
        prefs(context).edit().putString(key, array.toString()).commit();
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

    public static String readingStatus(Context context, String id, String fallback) {
        JSONObject entry = loadMap(context, "reading").optJSONObject(id);
        return entry == null ? fallback : entry.optString("status", fallback);
    }

    public static int priority(Context context, String id, int fallback) {
        JSONObject entry = loadMap(context, "reading").optJSONObject(id);
        return entry == null ? fallback : entry.optInt("priority", fallback);
    }

    public static void setReading(Context context, String id, String status,
                                  int priority) {
        JSONObject map = loadMap(context, "reading");
        try {
            JSONObject entry = new JSONObject();
            entry.put("status", status);
            entry.put("priority", Math.max(0, Math.min(3, priority)));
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
            if (body == null || body.isEmpty()) {
                map.remove(id);
            } else {
                map.put(id, body);
            }
        } catch (JSONException ignored) {
            // A string value cannot fail to serialise.
        }
        saveMap(context, "notes", map);
    }

    /** Replace every note (backup restore replace-semantics). */
    public static void replaceNotes(Context context, JSONObject notes) {
        saveMap(context, "notes", notes == null ? new JSONObject() : notes);
    }

    /** All notes as an id -> text map (backup export). */
    public static JSONObject allNotes(Context context) {
        return loadMap(context, "notes");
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

    public static void addAttachment(Context context, String id,
                                     String displayName) {
        JSONObject map = loadMap(context, "attachments");
        JSONArray names = map.optJSONArray(id);
        if (names == null) {
            names = new JSONArray();
        }
        for (int i = 0; i < names.length(); i++) {
            if (displayName.equals(names.optString(i))) {
                return;
            }
        }
        names.put(displayName);
        try {
            map.put(id, names);
        } catch (JSONException ignored) {
            // A string array cannot fail to serialise.
        }
        saveMap(context, "attachments", map);
    }

    /** Replace every attachment-name list (backup restore). */
    public static void replaceAttachments(Context context, JSONObject all) {
        saveMap(context, "attachments", all == null ? new JSONObject() : all);
    }

    /** All attachment names as an id -> [names] map (backup export). */
    public static JSONObject allAttachments(Context context) {
        return loadMap(context, "attachments");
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
        prefs(context).edit().putStringSet("hidden_ids", hidden).commit();
    }

    // -------------------------------------------------- manual papers

    /**
     * Papers added by hand on this device. Each record carries both
     * the list-summary shape (title/creators/year/…) and the detail
     * fields (abstract/doi/creator list), so both screens can render
     * it exactly like a library paper. Ids are {@code local:<uuid>}.
     */
    public static JSONArray manualItems(Context context) {
        return loadArray(context, "manual_items");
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
                .commit();
        return id;
    }

    /** Replace a manual paper's fields after an edit. */
    public static void updateManualItem(Context context, String id,
                                        JSONObject fields) {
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
        prefs(context).edit()
                .putString("manual_items", items.toString()).commit();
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
    public static List<String> collections(Context context) {
        List<String> names = new ArrayList<>();
        JSONArray array = loadArray(context, "collections");
        for (int i = 0; i < array.length(); i++) {
            String name = array.optString(i).trim();
            if (!name.isEmpty() && !names.contains(name)) {
                names.add(name);
            }
        }
        return names;
    }

    private static void saveCollections(Context context, List<String> names) {
        saveArray(context, "collections", new JSONArray(names));
    }

    public static void addCollection(Context context, String name) {
        if (name == null || name.trim().isEmpty()) {
            return;
        }
        List<String> names = collections(context);
        for (String existing : names) {
            if (existing.equalsIgnoreCase(name.trim())) {
                return;
            }
        }
        names.add(name.trim());
        saveCollections(context, names);
    }

    /** Replace the whole collection list (backup restore). */
    public static void replaceCollections(Context context, List<String> names) {
        List<String> cleaned = new ArrayList<>();
        if (names != null) {
            for (String name : names) {
                if (name != null && !name.trim().isEmpty()
                        && !cleaned.contains(name.trim())) {
                    cleaned.add(name.trim());
                }
            }
        }
        saveCollections(context, cleaned);
    }

    /**
     * Rename a collection, including every paper's membership.
     *
     * @return false (changing nothing) when the old name does not
     *         exist, the new name is empty, or another collection
     *         already uses the new name (case-insensitive).
     */
    public static boolean renameCollection(Context context, String oldName,
                                           String newName) {
        if (oldName == null || newName == null || newName.trim().isEmpty()) {
            return false;
        }
        String target = newName.trim();
        List<String> names = collections(context);
        int index = -1;
        for (int i = 0; i < names.size(); i++) {
            if (names.get(i).equals(oldName)) {
                index = i;
            } else if (names.get(i).equalsIgnoreCase(target)) {
                return false;
            }
        }
        if (index < 0) {
            return false;
        }
        names.set(index, target);
        saveCollections(context, names);
        LocalDb.get(context).renameCollectionInItems(oldName, target);
        return true;
    }

    /**
     * Delete a collection and remove it from every paper.
     *
     * @return false when no such collection exists.
     */
    public static boolean deleteCollection(Context context, String name) {
        if (name == null) {
            return false;
        }
        List<String> names = collections(context);
        if (!names.remove(name)) {
            return false;
        }
        saveCollections(context, names);
        LocalDb.get(context).removeCollectionFromItems(name);
        return true;
    }

    /**
     * Assign/unassign one paper to a collection (creating the
     * collection when assigning). This is the write path the detail
     * screen's collection picker uses.
     *
     * @return false when the paper does not exist or the name is empty.
     */
    public static boolean setCollectionMembership(Context context, String paperId,
                                                  String collection,
                                                  boolean member) {
        if (paperId == null || collection == null
                || collection.trim().isEmpty()) {
            return false;
        }
        String name = collection.trim();
        JSONObject item = LocalDb.get(context).item(paperId);
        if (item == null) {
            return false;
        }
        JSONArray current = Ui.array(item, "collections");
        JSONArray next = new JSONArray();
        boolean present = false;
        for (int i = 0; i < current.length(); i++) {
            String entry = current.optString(i);
            if (entry.equals(name)) {
                present = true;
                if (!member) {
                    continue;
                }
            }
            if (!entry.isEmpty()) {
                next.put(entry);
            }
        }
        if (member && !present) {
            next.put(name);
            addCollection(context, name);
        }
        try {
            item.put("collections", next);
        } catch (JSONException ignored) {
            // A string array cannot fail to serialise.
        }
        LocalDb.get(context).update(paperId, item);
        return true;
    }

    /** Saved searches as [{name, query}]. */
    public static JSONArray savedSearches(Context context) {
        return loadArray(context, "saved_searches");
    }

    private static void saveSearches(Context context, JSONArray searches) {
        saveArray(context, "saved_searches", searches);
    }

    /**
     * Add a saved search; a search with the same name has its query
     * replaced (restore/import semantics), never kept stale.
     */
    public static void addSavedSearch(Context context, String name, String query) {
        if (name == null || name.trim().isEmpty()) {
            return;
        }
        JSONArray searches = savedSearches(context);
        for (int i = 0; i < searches.length(); i++) {
            JSONObject existing = searches.optJSONObject(i);
            if (existing != null && name.trim().equals(existing.optString("name"))) {
                try {
                    existing.put("query", query == null ? "" : query);
                } catch (JSONException ignored) {
                    // Plain strings cannot fail to serialise.
                }
                saveSearches(context, searches);
                return;
            }
        }
        JSONObject entry = new JSONObject();
        try {
            entry.put("name", name.trim());
            entry.put("query", query == null ? "" : query);
        } catch (JSONException ignored) {
            // Plain strings cannot fail to serialise.
        }
        searches.put(entry);
        saveSearches(context, searches);
    }

    /** Replace every saved search (backup restore). */
    public static void replaceSavedSearches(Context context, JSONArray searches) {
        JSONArray cleaned = new JSONArray();
        Set<String> seen = new HashSet<>();
        if (searches != null) {
            for (int i = 0; i < searches.length(); i++) {
                JSONObject entry = searches.optJSONObject(i);
                if (entry == null) {
                    continue;
                }
                String name = entry.optString("name").trim();
                if (name.isEmpty() || !seen.add(name)) {
                    continue;
                }
                JSONObject copy = new JSONObject();
                try {
                    copy.put("name", name);
                    copy.put("query", entry.optString("query", ""));
                } catch (JSONException ignored) {
                    // Plain strings cannot fail to serialise.
                }
                cleaned.put(copy);
            }
        }
        saveSearches(context, cleaned);
    }

    /**
     * Rename a saved search.
     *
     * @return false (changing nothing) when the old name does not
     *         exist, the new name is empty, or another search already
     *         uses the new name (case-insensitive).
     */
    public static boolean renameSavedSearch(Context context, String oldName,
                                            String newName) {
        if (oldName == null || newName == null || newName.trim().isEmpty()) {
            return false;
        }
        String target = newName.trim();
        JSONArray searches = savedSearches(context);
        JSONObject found = null;
        for (int i = 0; i < searches.length(); i++) {
            JSONObject entry = searches.optJSONObject(i);
            if (entry == null) {
                continue;
            }
            if (oldName.equals(entry.optString("name"))) {
                found = entry;
            } else if (target.equalsIgnoreCase(entry.optString("name"))) {
                return false;
            }
        }
        if (found == null) {
            return false;
        }
        try {
            found.put("name", target);
        } catch (JSONException ignored) {
            // Plain strings cannot fail to serialise.
        }
        saveSearches(context, searches);
        return true;
    }

    /**
     * Delete a saved search.
     *
     * @return false when no such search exists.
     */
    public static boolean deleteSavedSearch(Context context, String name) {
        if (name == null) {
            return false;
        }
        JSONArray searches = savedSearches(context);
        JSONArray next = new JSONArray();
        boolean removed = false;
        for (int i = 0; i < searches.length(); i++) {
            JSONObject entry = searches.optJSONObject(i);
            if (entry != null && name.equals(entry.optString("name"))) {
                removed = true;
                continue;
            }
            if (entry != null) {
                next.put(entry);
            }
        }
        if (!removed) {
            return false;
        }
        saveSearches(context, next);
        return true;
    }

    // ------------------------------------------------------- undo etc

    /** Ids trashed from Details, so Library can offer Undo on return. */
    public static void setPendingUndo(Context context, List<String> ids) {
        prefs(context).edit()
                .putString("pending_undo", new JSONArray(ids).toString())
                .apply();
    }

    public static List<String> takePendingUndo(Context context) {
        List<String> ids = new ArrayList<>();
        JSONArray array = loadArray(context, "pending_undo");
        prefs(context).edit().remove("pending_undo").apply();
        for (int i = 0; i < array.length(); i++) {
            ids.add(array.optString(i));
        }
        return ids;
    }

    // --------------------------------------------------------- overlay

    /**
     * Drop ALL alpha.8 overlay entries for one paper. Only correct
     * after a full-field write of the overlay-applied record (the
     * detail screen's persist). A single-field write (e.g. toggling
     * the star from the list) must use
     * {@link #clearOverlayFields(Context, String, String...)} instead,
     * or overlay-only title/DOI/reading/tags would be lost.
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
     * Selectively drop overlay entries for the logical fields that
     * were just written to {@link LocalDb}: "is_favorite",
     * "reading_status"/"priority", "tags", or any edited metadata
     * field ("title", "creators", "container_title", "doi", "year").
     * Everything else in the overlay survives and keeps applying.
     */
    public static void clearOverlayFields(Context context, String id,
                                          String... fields) {
        if (fields == null) {
            return;
        }
        for (String field : fields) {
            switch (field == null ? "" : field) {
                case "is_favorite":
                case "favorite":
                    removeFromMap(context, "favorites", id);
                    break;
                case "reading_status":
                case "priority":
                case "reading":
                    removeFromMap(context, "reading", id);
                    break;
                case "tags":
                case "added_tags":
                    removeFromMap(context, "added_tags", id);
                    break;
                default: {
                    JSONObject map = loadMap(context, "edits");
                    JSONObject entry = map.optJSONObject(id);
                    if (entry != null && entry.has(field)) {
                        entry.remove(field);
                        try {
                            if (entry.length() == 0) {
                                map.remove(id);
                            } else {
                                map.put(id, entry);
                            }
                        } catch (JSONException ignored) {
                            // Copied JSON values always serialise.
                        }
                        saveMap(context, "edits", map);
                    }
                    break;
                }
            }
        }
    }

    private static void removeFromMap(Context context, String key, String id) {
        JSONObject map = loadMap(context, key);
        if (map.has(id)) {
            map.remove(id);
            saveMap(context, key, map);
        }
    }

    /**
     * Merge the whole overlay for one paper into its library row,
     * then clear it. Use before a single-field write that starts
     * from the stored row, so overlay-only edits are not lost.
     *
     * @return false when the paper has no library row.
     */
    public static boolean mergeOverlayIntoLibrary(Context context, String id) {
        JSONObject stored = LocalDb.get(context).item(id);
        if (stored == null) {
            return false;
        }
        JSONObject merged = applyLocal(context, stored);
        // applyLocal adds note/attachments display fields; the row
        // writer ignores unknown fields.
        LocalDb.get(context).update(id, merged);
        clearOverlay(context, id);
        return true;
    }

    /**
     * Permanently forget everything device-local about one paper:
     * note, attachment names, overlay, hidden flag, manual record,
     * selection and pending undo. Called by permanent delete so a
     * re-added paper with the same id cannot resurrect its note.
     */
    public static void purgePaperData(Context context, String id) {
        if (id == null) {
            return;
        }
        for (String key : new String[]{"notes", "attachments", "favorites",
                "reading", "edits", "added_tags"}) {
            removeFromMap(context, key, id);
        }
        Set<String> hidden = hidden(context);
        if (hidden.remove(id)) {
            prefs(context).edit().putStringSet("hidden_ids", hidden).commit();
        }
        JSONArray manual = manualItems(context);
        JSONArray kept = new JSONArray();
        boolean changed = false;
        for (int i = 0; i < manual.length(); i++) {
            JSONObject item = manual.optJSONObject(i);
            if (item != null && id.equals(item.optString("id"))) {
                changed = true;
                continue;
            }
            if (item != null) {
                kept.put(item);
            }
        }
        if (changed) {
            prefs(context).edit()
                    .putString("manual_items", kept.toString()).commit();
        }
        if (id.equals(selectedId(context))) {
            setSelectedId(context, "");
        }
        JSONArray undo = loadArray(context, "pending_undo");
        JSONArray keptUndo = new JSONArray();
        boolean undoChanged = false;
        for (int i = 0; i < undo.length(); i++) {
            if (id.equals(undo.optString(i))) {
                undoChanged = true;
            } else {
                keptUndo.put(undo.optString(i));
            }
        }
        if (undoChanged) {
            prefs(context).edit()
                    .putString("pending_undo", keptUndo.toString()).commit();
        }
    }

    /**
     * One-time migration from alpha.8: papers added by hand move into
     * the writable database (with their overlay applied); the bundled
     * example library does not — v3 starts empty. Returns true when a
     * migration ran. The done flag is written only AFTER the inserts
     * succeed (inserts are idempotent by id), so a crash mid-loop
     * simply re-runs instead of losing the remaining papers.
     */
    public static boolean migrateManualItems(Context context) {
        if (prefs(context).getBoolean("migrated_v3", false)) {
            return false;
        }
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
        prefs(context).edit().putBoolean("migrated_v3", true).commit();
        return manual.length() > 0;
    }

    // ------------------------------------------- backup settings blob

    /**
     * Everything in both preference files, for settings.json in a
     * backup — nested (Android shape) plus flat cross-platform keys
     * (selected_theme / auto_check_updates / customThemes) so iOS can
     * honour the theme choice, custom themes and update preference.
     */
    public static JSONObject exportSettings(Context context) {
        JSONObject out = new JSONObject();
        try {
            JSONObject app = prefsToJson(appPrefs(context));
            out.put(APP_PREFS, app);
            out.put(PREFS, prefsToJson(prefs(context)));
            out.put("selected_theme", app.optString("theme", "midnight"));
            out.put("selectedTheme", app.optString("theme", "midnight"));
            out.put("auto_check_updates",
                    app.optBoolean("auto_check_updates", true));
            out.put("autoCheckUpdates",
                    app.optBoolean("auto_check_updates", true));
            JSONArray themes = new JSONArray();
            String rawThemes = app.optString("custom_themes", "");
            if (!rawThemes.isEmpty()) {
                try {
                    JSONArray stored = new JSONArray(rawThemes);
                    for (int i = 0; i < stored.length(); i++) {
                        MobileLogic.ThemeData theme =
                                MobileLogic.themeFromJson(stored.optString(i));
                        if (theme != null) {
                            themes.put(new JSONObject(
                                    MobileLogic.themeToJson(theme)));
                        }
                    }
                } catch (JSONException ignored) {
                    // A corrupt theme list exports as no custom themes;
                    // the raw nested value still travels above.
                }
            }
            out.put("customThemes", themes);
        } catch (JSONException ignored) {
            // Preference values are JSON-safe by construction below.
        }
        return out;
    }

    private static JSONObject prefsToJson(SharedPreferences preferences)
            throws JSONException {
        JSONObject out = new JSONObject();
        for (java.util.Map.Entry<String, ?> entry
                : preferences.getAll().entrySet()) {
            Object value = entry.getValue();
            if (value instanceof Set) {
                out.put(entry.getKey(), new JSONArray((Set<?>) value));
            } else if (value != null) {
                out.put(entry.getKey(), value);
            }
        }
        return out;
    }

    /**
     * Validate a backup settings.json before anything is applied:
     * it must be an object, nested preference blobs must be objects,
     * and known keys must carry the right type (a crafted backup
     * storing e.g. a string where a boolean is read would otherwise
     * crash-loop every launch). Unknown keys are tolerated for
     * forward compatibility but never stored with a wrong type.
     */
    public static boolean isValidSettings(JSONObject settings) {
        if (settings == null) {
            return false;
        }
        for (String blob : new String[]{APP_PREFS, PREFS}) {
            if (settings.has(blob) && !settings.isNull(blob)
                    && settings.optJSONObject(blob) == null) {
                return false;
            }
        }
        if (!validPrefBlob(settings.optJSONObject(APP_PREFS), true)
                || !validPrefBlob(settings.optJSONObject(PREFS), false)) {
            return false;
        }
        // Flat cross-platform keys (iOS shape).
        for (String key : new String[]{"selected_theme", "selectedTheme"}) {
            if (settings.has(key) && !(settings.opt(key) instanceof String)) {
                return false;
            }
        }
        for (String key : new String[]{"auto_check_updates",
                "autoCheckUpdates", "auto_check"}) {
            if (settings.has(key)
                    && !(settings.opt(key) instanceof Boolean)) {
                return false;
            }
        }
        if (settings.has("customThemes")
                && settings.optJSONArray("customThemes") == null) {
            return false;
        }
        return true;
    }

    private static boolean validPrefBlob(JSONObject values, boolean appBlob) {
        if (values == null) {
            return true;
        }
        JSONArray names = values.names();
        for (int i = 0; names != null && i < names.length(); i++) {
            String key = names.optString(i);
            Object value = values.opt(key);
            if (value == null || JSONObject.NULL.equals(value)) {
                continue;
            }
            String expected = expectedType(appBlob, key);
            if (expected == null) {
                // Unknown key: only storable scalar/string-array types.
                if (!(value instanceof String || value instanceof Boolean
                        || value instanceof Integer || value instanceof Long
                        || isStringArray(value))) {
                    return false;
                }
                continue;
            }
            switch (expected) {
                case "string":
                    if (!(value instanceof String)) {
                        return false;
                    }
                    break;
                case "boolean":
                    if (!(value instanceof Boolean)) {
                        return false;
                    }
                    break;
                case "int":
                    if (!(value instanceof Integer)) {
                        return false;
                    }
                    break;
                case "long":
                    if (!(value instanceof Long || value instanceof Integer)) {
                        return false;
                    }
                    break;
                case "stringset":
                    if (!isStringArray(value)) {
                        return false;
                    }
                    break;
                case "jsonobject":
                    if (!(value instanceof String)
                            || !parsesAsObject((String) value)) {
                        return false;
                    }
                    break;
                case "jsonarray":
                    if (!(value instanceof String)
                            || !parsesAsArray((String) value)) {
                        return false;
                    }
                    break;
                default:
                    break;
            }
        }
        return true;
    }

    private static boolean isStringArray(Object value) {
        if (!(value instanceof JSONArray)) {
            return false;
        }
        JSONArray array = (JSONArray) value;
        for (int i = 0; i < array.length(); i++) {
            if (!(array.opt(i) instanceof String)) {
                return false;
            }
        }
        return true;
    }

    private static boolean parsesAsObject(String raw) {
        if (raw.isEmpty()) {
            return true;
        }
        try {
            new JSONObject(raw);
            return true;
        } catch (JSONException e) {
            return false;
        }
    }

    private static boolean parsesAsArray(String raw) {
        if (raw.isEmpty()) {
            return true;
        }
        try {
            new JSONArray(raw);
            return true;
        } catch (JSONException e) {
            return false;
        }
    }

    /** Expected stored type for a known preference key, or null. */
    private static String expectedType(boolean appBlob, String key) {
        if (appBlob) {
            switch (key) {
                case "theme":
                case "custom_themes":
                    return "string";
                case "auto_check_updates":
                    return "boolean";
                case "last_update_check_ms":
                    return "long";
                default:
                    return null;
            }
        }
        switch (key) {
            case "notes":
            case "favorites":
            case "reading":
            case "added_tags":
            case "attachments":
            case "edits":
                return "jsonobject";
            case "manual_items":
            case "collections":
            case "saved_searches":
            case "pending_undo":
                return "jsonarray";
            case "selected_id":
                return "string";
            case "migrated_v3":
                return "boolean";
            case "manual_seq":
                return "int";
            case "hidden_ids":
            case "store_corrupt_keys":
                return "stringset";
            default:
                return key.endsWith("_corrupt_backup") ? "string" : null;
        }
    }

    /**
     * Restore both preference files from a backup's settings.json,
     * with replace semantics: a missing nested blob means "defaults",
     * not "keep whatever is here", so an iOS backup (flat
     * selected_theme / auto_check_updates only) clears Android
     * collections/searches/notes/overlay before the library.json
     * extras are applied. Wrong-typed values are rejected by
     * {@link #isValidSettings} up front and skipped here as a second
     * line of defence. Writes commit() so the restore is durable.
     */
    public static void importSettings(Context context, JSONObject settings) {
        if (settings == null) {
            settings = new JSONObject();
        }
        JSONObject app = settings.optJSONObject(APP_PREFS);
        JSONObject local = settings.optJSONObject(PREFS);
        // Flat iOS keys fill the app blob when there is no nested one,
        // and override it when both are present (same backup).
        JSONObject mergedApp = new JSONObject();
        if (app != null) {
            JSONArray names = app.names();
            for (int i = 0; names != null && i < names.length(); i++) {
                String key = names.optString(i);
                try {
                    mergedApp.put(key, app.opt(key));
                } catch (JSONException ignored) {
                    // Copied JSON values always serialise.
                }
            }
        }
        try {
            String selected = settings.optString("selected_theme", "");
            if (selected.isEmpty()) {
                selected = settings.optString("selectedTheme", "");
            }
            if (!selected.isEmpty()) {
                mergedApp.put("theme", selected);
            }
            for (String key : new String[]{"auto_check_updates",
                    "autoCheckUpdates", "auto_check"}) {
                if (settings.opt(key) instanceof Boolean) {
                    mergedApp.put("auto_check_updates", settings.optBoolean(key));
                    break;
                }
            }
            JSONArray themes = settings.optJSONArray("customThemes");
            if (themes != null && app == null) {
                JSONArray stored = new JSONArray();
                for (int i = 0; i < themes.length(); i++) {
                    JSONObject theme = themes.optJSONObject(i);
                    if (theme != null) {
                        MobileLogic.ThemeData parsed =
                                MobileLogic.themeFromJson(theme.toString());
                        if (parsed != null) {
                            stored.put(MobileLogic.themeToJson(parsed));
                        }
                    }
                }
                mergedApp.put("custom_themes", stored.toString());
            }
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        importPrefs(appPrefs(context), mergedApp, true);
        importPrefs(prefs(context), local, false);
    }

    /** Clear all settings to defaults (restore with no settings.json). */
    public static void clearSettingsForRestore(Context context) {
        importSettings(context, new JSONObject());
    }

    private static void importPrefs(SharedPreferences preferences,
                                    JSONObject values, boolean appBlob) {
        SharedPreferences.Editor editor = preferences.edit().clear();
        if (values != null) {
            JSONArray names = values.names();
            for (int i = 0; names != null && i < names.length(); i++) {
                String key = names.optString(i);
                Object value = values.opt(key);
                if (value == null || JSONObject.NULL.equals(value)) {
                    continue;
                }
                String expected = expectedType(appBlob, key);
                if (expected != null && !typeMatches(expected, value)) {
                    // Never store a wrong-typed value: reading it back
                    // with the typed getter would crash every launch.
                    continue;
                }
                if (value instanceof String) {
                    editor.putString(key, (String) value);
                } else if (value instanceof Boolean) {
                    editor.putBoolean(key, (Boolean) value);
                } else if (value instanceof Integer) {
                    if ("long".equals(expected)) {
                        editor.putLong(key, ((Integer) value).longValue());
                    } else {
                        editor.putInt(key, (Integer) value);
                    }
                } else if (value instanceof Long) {
                    editor.putLong(key, (Long) value);
                } else if (value instanceof JSONArray && isStringArray(value)) {
                    Set<String> set = new LinkedHashSet<>();
                    JSONArray array = (JSONArray) value;
                    for (int j = 0; j < array.length(); j++) {
                        set.add(array.optString(j));
                    }
                    editor.putStringSet(key, set);
                }
                // JSONObject/Double/other arrays: not storable, skipped.
            }
        }
        editor.commit();
    }

    private static boolean typeMatches(String expected, Object value) {
        switch (expected) {
            case "string":
                return value instanceof String;
            case "boolean":
                return value instanceof Boolean;
            case "int":
                return value instanceof Integer;
            case "long":
                return value instanceof Long || value instanceof Integer;
            case "stringset":
                return isStringArray(value);
            case "jsonobject":
                return value instanceof String
                        && parsesAsObject((String) value);
            case "jsonarray":
                return value instanceof String
                        && parsesAsArray((String) value);
            default:
                return false;
        }
    }

    // ---------------------------------------------------- apply overlay

    /** The five overlay maps, parsed once for a whole batch. */
    private static final class Overlay {
        final JSONObject favorites;
        final JSONObject reading;
        final JSONObject edits;
        final JSONObject addedTags;
        final JSONObject notes;
        final JSONObject attachments;

        Overlay(Context context) {
            favorites = loadMap(context, "favorites");
            reading = loadMap(context, "reading");
            edits = loadMap(context, "edits");
            addedTags = loadMap(context, "added_tags");
            notes = loadMap(context, "notes");
            attachments = loadMap(context, "attachments");
        }
    }

    /** "Family, Given; Family, Given" -> creator objects. */
    public static JSONArray creatorList(String creators) {
        JSONArray list = new JSONArray();
        if (creators == null || creators.trim().isEmpty()) {
            return list;
        }
        for (String part : creators.split(";")) {
            String name = part.trim();
            if (name.isEmpty()) {
                continue;
            }
            String family = name;
            String given = "";
            int comma = name.indexOf(',');
            if (comma >= 0) {
                family = name.substring(0, comma).trim();
                given = name.substring(comma + 1).trim();
            } else {
                int space = name.lastIndexOf(' ');
                if (space > 0) {
                    given = name.substring(0, space).trim();
                    family = name.substring(space + 1).trim();
                }
            }
            JSONObject creator = new JSONObject();
            try {
                creator.put("given_name", given);
                creator.put("family_name", family);
                creator.put("role", "author");
            } catch (JSONException ignored) {
                // Plain strings cannot fail to serialise.
            }
            list.put(creator);
        }
        return list;
    }

    /**
     * Merge the device-local overlay into one list-summary-shaped
     * paper (library or manual): metadata edits, star, reading
     * state, added tags, note and attachment names. Mutates and
     * returns {@code item}. For a whole library use
     * {@link #applyLocalAll(Context, List)}, which parses the overlay
     * maps once instead of once per paper.
     */
    public static JSONObject applyLocal(Context context, JSONObject item) {
        return applyLocal(new Overlay(context), item);
    }

    /** Batch form of {@link #applyLocal(Context, JSONObject)}. */
    public static List<JSONObject> applyLocalAll(Context context,
                                                 List<JSONObject> items) {
        Overlay overlay = new Overlay(context);
        for (JSONObject item : items) {
            applyLocal(overlay, item);
        }
        return items;
    }

    private static JSONObject applyLocal(Overlay overlay, JSONObject item) {
        String id = item.optString("id");
        JSONObject edits = overlay.edits.optJSONObject(id);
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
            if (edits.has("creators")) {
                // Edited creators must regenerate creator_list, or
                // citations keep showing the stale authors.
                try {
                    item.put("creator_list",
                            creatorList(edits.optString("creators")));
                } catch (JSONException ignored) {
                    // A JSON array cannot fail to serialise.
                }
            }
            if (edits.has("year")) {
                try {
                    if (edits.isNull("year") || edits.optInt("year") <= 0) {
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
            if (overlay.favorites.has(id)) {
                item.put("is_favorite", overlay.favorites.optBoolean(id,
                        item.optBoolean("is_favorite", false)));
            }
            JSONObject reading = overlay.reading.optJSONObject(id);
            if (reading != null) {
                item.put("reading_status", reading.optString("status",
                        item.optString("reading_status", "unread")));
                item.put("priority", Math.max(0, Math.min(3,
                        reading.optInt("priority",
                                item.optInt("priority", 0)))));
            }
            JSONArray tags = Ui.array(item, "tags");
            JSONArray added = overlay.addedTags.optJSONArray(id);
            if (added != null) {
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
            }
            item.put("tags", tags);
            if (overlay.notes.has(id)) {
                item.put("note", overlay.notes.optString(id, ""));
            }
            JSONArray names = overlay.attachments.optJSONArray(id);
            if (names != null) {
                item.put("attachments", names);
            }
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        return item;
    }
}
