package org.scholara.android;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * Single-file backup: one zip holding
 * <ul>
 *   <li>{@code manifest.json} — {@code {"format":"scholara-backup","version":1,...}}</li>
 *   <li>{@code library.sqlite} — this platform's library file (Android)</li>
 *   <li>{@code library.json} — the same papers as JSON, so an iOS
 *       backup (whose native payload is library.json) restores here
 *       and this backup restores on iOS</li>
 *   <li>{@code settings.json} — theme choice, custom themes, notes,
 *       collections and saved searches</li>
 * </ul>
 * Export goes through the system file picker (create document);
 * restore reads a picked file, validates the manifest, writes a
 * safety copy of the current state first, and only then replaces
 * anything.
 */
public final class Backup {

    public static final int REQUEST_EXPORT = 61;
    public static final int REQUEST_RESTORE = 62;

    private Backup() {
    }

    public static String suggestedName() {
        String stamp = new SimpleDateFormat("yyyyMMdd-HHmm", Locale.ROOT)
                .format(new Date());
        return "scholara-backup-" + stamp + ".zip";
    }

    /** Open the system picker to choose where the backup file goes. */
    public static void launchExport(Activity activity) {
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("application/zip");
        intent.putExtra(Intent.EXTRA_TITLE, suggestedName());
        try {
            activity.startActivityForResult(intent, REQUEST_EXPORT);
        } catch (Exception e) {
            Ui.toast(activity, "No file picker found on this device.");
        }
    }

    /** Open the system picker to choose a backup to restore. */
    public static void launchRestore(Activity activity) {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("*/*");
        try {
            activity.startActivityForResult(intent, REQUEST_RESTORE);
        } catch (Exception e) {
            Ui.toast(activity, "No file picker found on this device.");
        }
    }

    /** The complete backup zip as bytes (also the safety-copy writer). */
    public static byte[] buildBackup(Context context) throws IOException {
        Map<String, byte[]> entries = new LinkedHashMap<>();
        // Flush WAL so the copied sqlite file is complete on its own.
        LocalDb.get(context).getWritableDatabase()
                .rawQuery("PRAGMA wal_checkpoint(FULL)", null).close();
        entries.put("library.sqlite", readFile(LocalDb.dbFile(context)));
        entries.put("library.json", libraryJson(context)
                .getBytes(StandardCharsets.UTF_8));
        entries.put("settings.json", Store.exportSettings(context).toString()
                .getBytes(StandardCharsets.UTF_8));
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        MobileLogic.writeBackup(out,
                MobileLogic.backupManifest("android", Theme.VERSION,
                        System.currentTimeMillis()),
                entries);
        return out.toByteArray();
    }

    /** Papers as JSON — the cross-platform payload. */
    public static String libraryJson(Context context) {
        JSONObject root = new JSONObject();
        JSONArray papers = new JSONArray();
        for (JSONObject item : LocalDb.get(context).allItems()) {
            papers.put(Store.applyLocal(context, item));
        }
        try {
            root.put("papers", papers);
            root.put("collections", new JSONArray(Store.collections(context)));
            root.put("saved_searches", Store.savedSearches(context));
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        return root.toString();
    }

    public static void writeToUri(Context context, Uri uri) throws IOException {
        byte[] backup = buildBackup(context);
        try (OutputStream out = context.getContentResolver().openOutputStream(uri)) {
            if (out == null) {
                throw new IOException("Could not open the chosen file.");
            }
            out.write(backup);
        }
    }

    /**
     * A picked backup, validated but not yet applied — the caller
     * confirms with the user first, then calls {@link #applyRestore}.
     */
    public static final class PendingRestore {
        public final Map<String, byte[]> entries;
        public final String summary;

        PendingRestore(Map<String, byte[]> entries, String summary) {
            this.entries = entries;
            this.summary = summary;
        }
    }

    public static PendingRestore readPending(Context context, Uri uri)
            throws IOException {
        Map<String, byte[]> entries;
        try (InputStream in = context.getContentResolver().openInputStream(uri)) {
            if (in == null) {
                throw new IOException("Could not open the chosen file.");
            }
            entries = MobileLogic.readBackup(in);
        }
        byte[] manifest = entries.get("manifest.json");
        if (manifest == null || !MobileLogic.isSupportedManifest(
                new String(manifest, StandardCharsets.UTF_8))) {
            throw new IOException(
                    "That file is not a Scholara backup (manifest missing or unsupported).");
        }
        if (!entries.containsKey("library.sqlite")
                && !entries.containsKey("library.json")) {
            throw new IOException("That backup contains no library.");
        }
        String summary = "Backup from "
                + (entries.containsKey("library.sqlite") ? "Android" : "iOS")
                + " · " + paperCount(entries) + " papers. Restoring replaces "
                + "the library and settings on this device. A safety copy of "
                + "the current state is saved first.";
        return new PendingRestore(entries, summary);
    }

    private static int paperCount(Map<String, byte[]> entries) {
        byte[] json = entries.get("library.json");
        if (json == null) {
            return 0;
        }
        try {
            JSONObject root = new JSONObject(new String(json, StandardCharsets.UTF_8));
            return Ui.array(root, "papers").length();
        } catch (JSONException e) {
            return 0;
        }
    }

    /**
     * Apply a confirmed restore. A safety copy of the current library
     * is written to app storage before anything is replaced; its path
     * is returned so the UI can tell the user where it is.
     */
    public static String applyRestore(Context context, PendingRestore pending)
            throws IOException {
        File safety = new File(context.getFilesDir(),
                "backup-safety-" + System.currentTimeMillis() + ".zip");
        try (FileOutputStream out = new FileOutputStream(safety)) {
            out.write(buildBackup(context));
        }

        byte[] sqlite = pending.entries.get("library.sqlite");
        if (sqlite != null) {
            LocalDb.closeInstance();
            File db = LocalDb.dbFile(context);
            File parent = db.getParentFile();
            if (parent != null) {
                parent.mkdirs();
            }
            try (FileOutputStream out = new FileOutputStream(db)) {
                out.write(sqlite);
            }
            // A stale WAL/journal beside the swapped file would corrupt it.
            new File(db.getPath() + "-wal").delete();
            new File(db.getPath() + "-shm").delete();
            new File(db.getPath() + "-journal").delete();
        } else {
            restoreFromJson(context, pending.entries.get("library.json"));
        }

        byte[] settings = pending.entries.get("settings.json");
        if (settings != null) {
            try {
                Store.importSettings(context, new JSONObject(
                        new String(settings, StandardCharsets.UTF_8)));
            } catch (JSONException ignored) {
                // Library restored; a broken settings blob is not fatal.
            }
        }
        return safety.getAbsolutePath();
    }

    /** iOS payload: papers/collections/saved searches from library.json. */
    private static void restoreFromJson(Context context, byte[] json)
            throws IOException {
        if (json == null) {
            throw new IOException("That backup contains no library.");
        }
        try {
            JSONObject root = new JSONObject(new String(json, StandardCharsets.UTF_8));
            JSONArray papers = Ui.array(root, "papers");
            List<JSONObject> items = new ArrayList<>();
            for (int i = 0; i < papers.length(); i++) {
                JSONObject paper = papers.optJSONObject(i);
                if (paper != null) {
                    items.add(normalisePaper(paper));
                }
            }
            LocalDb.get(context).replaceAll(items);
            // iOS library.json also carries collections, saved
            // searches, custom themes and the theme choice.
            JSONArray collections = Ui.array(root, "collections");
            for (int i = 0; i < collections.length(); i++) {
                Store.addCollection(context, collections.optString(i));
            }
            JSONArray searches = Ui.array(root, "saved_searches");
            if (searches.length() == 0) {
                searches = Ui.array(root, "savedSearches");
            }
            for (int i = 0; i < searches.length(); i++) {
                JSONObject search = searches.optJSONObject(i);
                if (search != null) {
                    Store.addSavedSearch(context, search.optString("name"),
                            search.optString("query"));
                }
            }
            JSONArray themes = Ui.array(root, "customThemes");
            for (int i = 0; i < themes.length(); i++) {
                JSONObject theme = themes.optJSONObject(i);
                if (theme != null) {
                    MobileLogic.ThemeData parsed =
                            MobileLogic.themeFromJson(theme.toString());
                    if (parsed != null) {
                        Theme.saveCustomTheme(context, parsed);
                    }
                }
            }
            String selected = root.optString("selectedTheme", "");
            if (!selected.isEmpty()) {
                Theme.save(context, selected);
            }
        } catch (JSONException e) {
            throw new IOException("The backup's library.json is not readable.");
        }
    }

    /**
     * iOS paper shape -> Android row shape (authors/year/venue/abstract
     * naming differs; everything else already matches).
     */
    static JSONObject normalisePaper(JSONObject paper) {
        JSONObject item = new JSONObject();
        try {
            item.put("id", paper.optString("id"));
            item.put("title", Ui.str(paper, "title"));
            JSONArray authors = Ui.array(paper, "authors");
            if (authors.length() > 0) {
                StringBuilder joined = new StringBuilder();
                JSONArray creatorList = new JSONArray();
                for (int i = 0; i < authors.length(); i++) {
                    String author = authors.optString(i);
                    if (joined.length() > 0) {
                        joined.append("; ");
                    }
                    joined.append(author);
                    JSONObject creator = new JSONObject();
                    int comma = author.indexOf(',');
                    creator.put("family_name",
                            comma >= 0 ? author.substring(0, comma).trim() : author);
                    creator.put("given_name",
                            comma >= 0 ? author.substring(comma + 1).trim() : "");
                    creator.put("role", "author");
                    creatorList.put(creator);
                }
                item.put("creators", joined.toString());
                item.put("creator_list", creatorList);
            } else {
                item.put("creators", Ui.str(paper, "creators"));
                item.put("creator_list", Ui.array(paper, "creator_list"));
            }
            if (paper.has("year") && !paper.isNull("year")
                    && paper.optInt("year") > 0) {
                item.put("year", paper.optInt("year"));
            } else {
                item.put("year", JSONObject.NULL);
            }
            item.put("container_title", paper.has("venue")
                    ? Ui.str(paper, "venue") : Ui.str(paper, "container_title"));
            item.put("doi", Ui.str(paper, "doi"));
            item.put("url", Ui.str(paper, "url"));
            item.put("abstract_text", paper.has("abstractText")
                    ? Ui.str(paper, "abstractText") : Ui.str(paper, "abstract_text"));
            String type = Ui.str(paper, "type");
            if (type.isEmpty()) {
                type = Ui.str(paper, "item_type");
            }
            item.put("item_type", type.replace('-', '_'));
            item.put("tags", Ui.array(paper, "tags"));
            item.put("collections", Ui.array(paper, "collections"));
            item.put("is_favorite", paper.optBoolean("isFavorite",
                    paper.optBoolean("is_favorite", false)));
            JSONObject status = paper.optJSONObject("readingStatus");
            item.put("reading_status", status != null
                    ? "unread" : paper.optString("readingStatus",
                    paper.optString("reading_status", "unread")));
            item.put("priority", paper.optInt("priority", 0));
            item.put("deleted", paper.optBoolean("isTrashed",
                    paper.optBoolean("deleted", false)));
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        return item;
    }

    private static byte[] readFile(File file) throws IOException {
        try (InputStream in = new FileInputStream(file);
             ByteArrayOutputStream out = new ByteArrayOutputStream()) {
            byte[] buffer = new byte[8192];
            int read;
            while ((read = in.read(buffer)) > 0) {
                out.write(buffer, 0, read);
            }
            return out.toByteArray();
        }
    }
}
