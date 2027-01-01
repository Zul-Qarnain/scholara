package org.scholara.android;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.database.sqlite.SQLiteDatabase;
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
import java.util.Arrays;
import java.util.Comparator;
import java.util.Date;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.zip.CRC32;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/**
 * Single-file backup: one zip holding
 * <ul>
 *   <li>{@code manifest.json} — {@code {"format":"scholara-backup","version":1,...}}</li>
 *   <li>{@code library.sqlite} — this platform's library file (Android)</li>
 *   <li>{@code library.json} — the same papers as JSON (both field
 *       namings, notes and attachment names included), so an iOS
 *       backup restores here and this backup restores on iOS</li>
 *   <li>{@code settings.json} — theme choice, custom themes, notes,
 *       collections, saved searches and the auto-update preference</li>
 * </ul>
 *
 * <p>Restore is validated before anything is touched: the manifest,
 * the SQLite payload (header, {@code integrity_check}, schema columns
 * and {@code user_version} — foreign or future databases are refused),
 * the JSON payload and settings.json (malformed settings are an
 * error, never a silent partial restore). A safety copy of the
 * current state must be written successfully first or the restore is
 * cancelled; the SQLite swap is temp-file + rename with rollback,
 * and any failure after the safety copy rolls back from it.
 * Restore replaces — collections, saved searches, themes, notes,
 * attachments and overlay from the old state do not survive.
 */
public final class Backup {

    public static final int REQUEST_EXPORT = 61;
    public static final int REQUEST_RESTORE = 62;
    private static final String SAFETY_PREFIX = "backup-safety-";
    private static final int SAFETY_KEEP = 3;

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

    // ---------------------------------------------------------- export

    /** The complete backup zip as bytes. */
    public static byte[] buildBackup(Context context) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        writeBackupTo(context, out);
        return out.toByteArray();
    }

    /**
     * Stream the backup zip to {@code out} without holding the whole
     * SQLite file, JSON and zip in memory at once. Entries are STORED
     * (uncompressed) so the iOS stored-entry reader can read them.
     */
    public static void writeBackupTo(Context context, OutputStream out)
            throws IOException {
        // Flush WAL so the copied sqlite file is complete on its own.
        LocalDb.get(context).checkpointWal();
        ZipOutputStream zip = new ZipOutputStream(out);
        writeStored(zip, "manifest.json", MobileLogic.backupManifest(
                "android", Theme.VERSION, System.currentTimeMillis())
                .getBytes(StandardCharsets.UTF_8));
        writeStoredFile(zip, "library.sqlite", LocalDb.dbFile(context));
        writeStored(zip, "library.json",
                libraryJson(context).getBytes(StandardCharsets.UTF_8));
        writeStored(zip, "settings.json", Store.exportSettings(context)
                .toString().getBytes(StandardCharsets.UTF_8));
        zip.finish();
        zip.flush();
    }

    private static void writeStored(ZipOutputStream zip, String name,
                                    byte[] data) throws IOException {
        ZipEntry entry = new ZipEntry(name);
        entry.setMethod(ZipEntry.STORED);
        entry.setSize(data.length);
        entry.setCompressedSize(data.length);
        CRC32 crc = new CRC32();
        crc.update(data);
        entry.setCrc(crc.getValue());
        zip.putNextEntry(entry);
        zip.write(data);
        zip.closeEntry();
    }

    private static void writeStoredFile(ZipOutputStream zip, String name,
                                        File file) throws IOException {
        CRC32 crc = new CRC32();
        long size = 0;
        byte[] buffer = new byte[8192];
        try (InputStream in = new FileInputStream(file)) {
            int read;
            while ((read = in.read(buffer)) > 0) {
                crc.update(buffer, 0, read);
                size += read;
            }
        }
        ZipEntry entry = new ZipEntry(name);
        entry.setMethod(ZipEntry.STORED);
        entry.setSize(size);
        entry.setCompressedSize(size);
        entry.setCrc(crc.getValue());
        zip.putNextEntry(entry);
        try (InputStream in = new FileInputStream(file)) {
            int read;
            while ((read = in.read(buffer)) > 0) {
                zip.write(buffer, 0, read);
            }
        }
        zip.closeEntry();
    }

    /**
     * Papers as JSON — the cross-platform payload. Each paper carries
     * both field namings (Android creators/container_title/… and iOS
     * authors/venue/abstractText/isFavorite/readingStatus/isTrashed/
     * addedOrder), its note and its attachment names, so nothing is
     * lost in either direction.
     */
    public static String libraryJson(Context context) {
        JSONObject root = new JSONObject();
        JSONArray papers = new JSONArray();
        List<JSONObject> items = Store.applyLocalAll(context,
                LocalDb.get(context).allItems());
        for (JSONObject item : items) {
            papers.put(crossPlatformPaper(item));
        }
        try {
            root.put("papers", papers);
            root.put("collections", new JSONArray(Store.collections(context)));
            JSONArray searches = Store.savedSearches(context);
            root.put("saved_searches", searches);
            JSONArray searchesIos = new JSONArray();
            for (int i = 0; i < searches.length(); i++) {
                JSONObject search = searches.optJSONObject(i);
                if (search != null) {
                    JSONObject copy = new JSONObject();
                    copy.put("name", search.optString("name"));
                    copy.put("query", search.optString("query"));
                    copy.put("isRecent", false);
                    searchesIos.put(copy);
                }
            }
            root.put("savedSearches", searchesIos);
            JSONArray themes = new JSONArray();
            for (MobileLogic.ThemeData theme : Theme.customThemes(context)) {
                themes.put(new JSONObject(MobileLogic.themeToJson(theme)));
            }
            root.put("customThemes", themes);
            root.put("selectedTheme", Theme.selectedId(context));
            root.put("selected_theme", Theme.selectedId(context));
            root.put("auto_check_updates", Updates.autoCheckEnabled(context));
            root.put("autoCheckUpdates", Updates.autoCheckEnabled(context));
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        return root.toString();
    }

    /** One paper with both platforms' field names filled in. */
    private static JSONObject crossPlatformPaper(JSONObject item) {
        try {
            JSONArray authors = new JSONArray();
            for (String author : Ui.str(item, "creators").split(";")) {
                if (!author.trim().isEmpty()) {
                    authors.put(author.trim());
                }
            }
            item.put("authors", authors);
            item.put("venue", Ui.str(item, "container_title"));
            item.put("abstractText", Ui.str(item, "abstract_text"));
            item.put("type", Ui.str(item, "item_type").replace('_', '-'));
            item.put("isFavorite", item.optBoolean("is_favorite", false));
            item.put("readingStatus",
                    item.optString("reading_status", "unread"));
            item.put("isTrashed", item.optBoolean("deleted", false));
            item.put("addedOrder", item.optInt("_seq", 0));
            if (!item.has("note")) {
                item.put("note", "");
            }
            if (!item.has("attachments")) {
                item.put("attachments", new JSONArray());
            }
            // iOS decodes year as a required Int: 0 means unknown.
            item.put("year", item.isNull("year") ? 0 : item.optInt("year"));
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        return item;
    }

    public static void writeToUri(Context context, Uri uri) throws IOException {
        try (OutputStream out = context.getContentResolver()
                .openOutputStream(uri, "wt")) {
            if (out == null) {
                throw new IOException("Could not open the chosen file.");
            }
            writeBackupTo(context, out);
        }
    }

    // ---------------------------------------------------- safety copies

    /** The newest safety copy in app storage, or null when none. */
    public static File latestSafetyCopy(Context context) {
        File[] copies = safetyCopies(context);
        return copies.length == 0 ? null : copies[0];
    }

    private static File[] safetyCopies(Context context) {
        File[] files = context.getFilesDir().listFiles((dir, name) ->
                name.startsWith(SAFETY_PREFIX) && name.endsWith(".zip"));
        if (files == null) {
            return new File[0];
        }
        Arrays.sort(files, Comparator
                .comparingLong(File::lastModified).reversed()
                .thenComparing(Comparator.comparing(File::getName).reversed()));
        return files;
    }

    private static void pruneSafetyCopies(Context context) {
        File[] copies = safetyCopies(context);
        for (int i = SAFETY_KEEP; i < copies.length; i++) {
            copies[i].delete();
        }
    }

    /**
     * Restore the newest safety copy (Settings action). The current
     * state is safety-copied first, so this is itself undoable.
     *
     * @throws Exception when there is no safety copy, or it does not
     *         validate / cannot be applied.
     */
    public static void restoreSafetyCopy(Context context) throws Exception {
        File latest = latestSafetyCopy(context);
        if (latest == null) {
            throw new IOException("No safety copy exists on this device.");
        }
        Map<String, byte[]> entries;
        try (InputStream in = new FileInputStream(latest)) {
            entries = MobileLogic.readBackup(in);
        }
        applyRestore(context, pendingFromEntries(context, entries));
    }

    /**
     * Write a safety copy of the current state. Failure aborts the
     * restore before anything is replaced — a restore without a
     * safety copy is never attempted.
     */
    private static File writeSafetyCopy(Context context) throws IOException {
        File dir = context.getFilesDir();
        String stamp = String.valueOf(System.currentTimeMillis());
        File safety = new File(dir, SAFETY_PREFIX + stamp + ".zip");
        for (int suffix = 1; safety.exists(); suffix++) {
            safety = new File(dir, SAFETY_PREFIX + stamp + "-" + suffix + ".zip");
        }
        File temp = new File(dir, SAFETY_PREFIX + stamp + ".tmp");
        try {
            try (FileOutputStream out = new FileOutputStream(temp)) {
                writeBackupTo(context, out);
                out.getFD().sync();
            }
            if (!temp.renameTo(safety)) {
                throw new IOException("could not move the safety copy "
                        + "into place");
            }
        } catch (IOException e) {
            temp.delete();
            throw new IOException("Could not save a safety copy of the "
                    + "current library, so the restore was cancelled and "
                    + "nothing was changed. (" + e.getMessage() + ")", e);
        }
        pruneSafetyCopies(context);
        return safety;
    }

    // --------------------------------------------------------- restore

    /**
     * A picked backup, validated but not yet applied — the caller
     * confirms with the user first, then calls {@link #applyRestore}.
     */
    public static final class PendingRestore {
        public final Map<String, byte[]> entries;
        public final String summary;
        /** True paper count from the payload that will be restored. */
        public final int paperCount;
        public final String platform;

        PendingRestore(Map<String, byte[]> entries, String summary,
                       int paperCount, String platform) {
            this.entries = entries;
            this.summary = summary;
            this.paperCount = paperCount;
            this.platform = platform;
        }
    }

    /** Everything validation learned about a backup, pre-apply. */
    private static final class Validated {
        int paperCount;
        String platform = "";
        byte[] sqlite;
        JSONObject libraryRoot;
        JSONObject settings;
        boolean hasSettings;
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
        return pendingFromEntries(context, entries);
    }

    private static PendingRestore pendingFromEntries(
            Context context, Map<String, byte[]> entries) throws IOException {
        Validated validated = validate(context, entries);
        String summary = "Backup from " + validated.platform
                + " · " + validated.paperCount + " papers. Restoring "
                + "replaces the library and settings on this device. "
                + "A safety copy of the current state is saved first.";
        return new PendingRestore(entries, summary,
                validated.paperCount, validated.platform);
    }

    /**
     * Validate a backup end to end without touching live state.
     * Refuses: unsupported manifest, no library payload, a SQLite
     * payload that is not a healthy Scholara library of a supported
     * version, an unreadable/duplicate-id JSON library, and malformed
     * settings.json.
     */
    private static Validated validate(Context context,
                                      Map<String, byte[]> entries)
            throws IOException {
        byte[] manifest = entries.get("manifest.json");
        String manifestText = manifest == null ? ""
                : new String(manifest, StandardCharsets.UTF_8);
        if (manifest == null
                || !MobileLogic.isSupportedManifest(manifestText)) {
            throw new IOException("That file is not a Scholara backup "
                    + "(manifest missing or unsupported).");
        }
        Validated validated = new Validated();
        String platform = MobileLogic.jsonStringField(manifestText, "platform");
        validated.sqlite = entries.get("library.sqlite");
        byte[] libraryJson = entries.get("library.json");
        if (validated.sqlite == null && libraryJson == null) {
            throw new IOException("That backup contains no library.");
        }
        validated.platform = platform != null && !platform.isEmpty()
                ? capitalise(platform)
                : (validated.sqlite != null ? "Android" : "iOS");

        byte[] settingsBytes = entries.get("settings.json");
        validated.hasSettings = settingsBytes != null;
        if (validated.hasSettings) {
            try {
                validated.settings = new JSONObject(
                        new String(settingsBytes, StandardCharsets.UTF_8));
            } catch (JSONException e) {
                throw new IOException("That backup's settings.json is "
                        + "malformed, so nothing was restored.");
            }
            if (!Store.isValidSettings(validated.settings)) {
                throw new IOException("That backup's settings.json has "
                        + "invalid values, so nothing was restored.");
            }
        }

        if (validated.sqlite != null) {
            validated.paperCount =
                    validateSqliteBytes(context, validated.sqlite);
        }
        // library.json must be sound whenever it is the restore
        // source, or the fallback for collections/notes/themes.
        boolean jsonNeeded = validated.sqlite == null || !validated.hasSettings;
        if (libraryJson != null && jsonNeeded) {
            validated.libraryRoot = parseLibraryJson(libraryJson);
            if (validated.sqlite == null) {
                validated.paperCount =
                        Ui.array(validated.libraryRoot, "papers").length();
            }
        } else if (validated.sqlite == null) {
            throw new IOException("That backup contains no library.");
        }
        return validated;
    }

    private static String capitalise(String value) {
        return value.isEmpty() ? value
                : Character.toUpperCase(value.charAt(0)) + value.substring(1);
    }

    private static JSONObject parseLibraryJson(byte[] json) throws IOException {
        JSONObject root;
        try {
            root = new JSONObject(new String(json, StandardCharsets.UTF_8));
        } catch (JSONException e) {
            throw new IOException("That backup's library.json is not "
                    + "readable, so nothing was restored.");
        }
        JSONArray papers = root.optJSONArray("papers");
        if (papers == null) {
            throw new IOException("That backup's library.json has no "
                    + "papers list, so nothing was restored.");
        }
        Set<String> ids = new HashSet<>();
        for (int i = 0; i < papers.length(); i++) {
            JSONObject paper = papers.optJSONObject(i);
            if (paper == null) {
                throw new IOException("That backup's library.json has a "
                        + "malformed paper entry, so nothing was restored.");
            }
            String id = paper.optString("id");
            if (!id.isEmpty() && !ids.add(id)) {
                throw new IOException("That backup contains duplicate "
                        + "paper ids, so nothing was restored.");
            }
        }
        JSONArray themes = root.optJSONArray("customThemes");
        if (root.has("customThemes") && themes == null) {
            throw new IOException("That backup's custom themes are "
                    + "malformed, so nothing was restored.");
        }
        if (themes != null) {
            for (int i = 0; i < themes.length(); i++) {
                JSONObject theme = themes.optJSONObject(i);
                if (theme == null || MobileLogic.themeFromJson(
                        theme.toString()) == null) {
                    throw new IOException("That backup contains an "
                            + "invalid custom theme, so nothing was restored.");
                }
            }
        }
        return root;
    }

    /**
     * Open a candidate SQLite payload read-only and prove it is a
     * healthy Scholara library: SQLite header, integrity_check ok,
     * user_version exactly the supported schema version, items table
     * with the exact expected columns, meta table present.
     *
     * @return the true paper count.
     */
    private static int validateSqliteBytes(Context context, byte[] bytes)
            throws IOException {
        File temp = File.createTempFile("restore-check-", ".sqlite",
                context.getCacheDir());
        try {
            try (FileOutputStream out = new FileOutputStream(temp)) {
                out.write(bytes);
            }
            return validateSqliteFile(temp);
        } finally {
            temp.delete();
        }
    }

    private static int validateSqliteFile(File file) throws IOException {
        byte[] header = new byte[16];
        try (InputStream in = new FileInputStream(file)) {
            if (in.read(header) != header.length
                    || !"SQLite format 3\u0000".equals(
                            new String(header, StandardCharsets.UTF_8))) {
                throw new IOException("That backup's library file is not "
                        + "a SQLite database, so nothing was restored.");
            }
        }
        SQLiteDatabase db = null;
        try {
            db = SQLiteDatabase.openDatabase(file.getAbsolutePath(), null,
                    SQLiteDatabase.OPEN_READONLY);
            try (Cursor cursor = db.rawQuery(
                    "PRAGMA integrity_check", null)) {
                if (!cursor.moveToFirst()
                        || !"ok".equalsIgnoreCase(cursor.getString(0))) {
                    throw new IOException("That backup's library failed "
                            + "its integrity check, so nothing was restored.");
                }
            }
            int version;
            try (Cursor cursor = db.rawQuery("PRAGMA user_version", null)) {
                version = cursor.moveToFirst() ? cursor.getInt(0) : -1;
            }
            if (version != LocalDb.DB_VERSION) {
                throw new IOException("That backup's library is database "
                        + "version " + version + ", which this app cannot "
                        + "read (it reads version " + LocalDb.DB_VERSION
                        + "), so nothing was restored.");
            }
            List<String> columns = new ArrayList<>();
            try (Cursor cursor = db.rawQuery(
                    "PRAGMA table_info(items)", null)) {
                while (cursor.moveToNext()) {
                    columns.add(cursor.getString(1));
                }
            }
            if (!columns.equals(Arrays.asList(LocalDb.ITEM_COLUMNS))) {
                throw new IOException("That backup's library has an "
                        + "unexpected schema, so nothing was restored.");
            }
            try (Cursor cursor = db.rawQuery(
                    "SELECT name FROM sqlite_master WHERE type='table' "
                            + "AND name='meta'", null)) {
                if (!cursor.moveToFirst()) {
                    throw new IOException("That backup's library has an "
                            + "unexpected schema, so nothing was restored.");
                }
            }
            try (Cursor cursor = db.rawQuery(
                    "SELECT COUNT(*) FROM items", null)) {
                return cursor.moveToFirst() ? cursor.getInt(0) : 0;
            }
        } catch (IOException e) {
            throw e;
        } catch (RuntimeException e) {
            throw new IOException("That backup's library could not be "
                    + "opened (" + e.getMessage()
                    + "), so nothing was restored.", e);
        } finally {
            if (db != null) {
                db.close();
            }
        }
    }

    /**
     * Apply a confirmed restore. A safety copy of the current library
     * is written first (its path is returned); if anything fails
     * after that, the safety copy is rolled back and the error says
     * so honestly.
     */
    public static String applyRestore(Context context, PendingRestore pending)
            throws IOException {
        Validated validated = validate(context, pending.entries);
        File safety = writeSafetyCopy(context);
        try {
            applyValidated(context, validated);
        } catch (Exception failure) {
            String rollback;
            try {
                Map<String, byte[]> safetyEntries;
                try (InputStream in = new FileInputStream(safety)) {
                    safetyEntries = MobileLogic.readBackup(in);
                }
                applyValidated(context, validate(context, safetyEntries));
                rollback = "Your previous library was restored from the "
                        + "safety copy.";
            } catch (Exception rollbackFailure) {
                rollback = "Rollback from the safety copy also failed ("
                        + rollbackFailure.getMessage() + "); the safety "
                        + "copy is at " + safety.getAbsolutePath() + ".";
            }
            throw new IOException("Restore failed: " + failure.getMessage()
                    + " " + rollback, failure);
        }
        return safety.getAbsolutePath();
    }

    private static void applyValidated(Context context, Validated validated)
            throws IOException {
        if (validated.sqlite != null) {
            swapSqliteAtomically(context, validated.sqlite,
                    validated.paperCount);
        } else {
            restorePapersFromJson(context, validated.libraryRoot);
        }
        if (validated.hasSettings) {
            Store.importSettings(context, validated.settings);
        } else {
            Store.clearSettingsForRestore(context);
        }
        // Cross-platform extras (collections/searches/themes/notes/
        // attachments/selected theme/auto-update) replace, never add.
        // An Android backup with settings.json is authoritative in
        // settings, so its library.json extras are not re-applied.
        if (validated.libraryRoot != null) {
            applyLibraryExtras(context, validated.libraryRoot);
        }
    }

    /**
     * Swap the live database file for the validated payload:
     * write+validate a temp file beside it, rename the current file
     * aside, rename the temp into place, verify the count, and only
     * then drop the old file. Any failure puts the old file back.
     */
    private static void swapSqliteAtomically(Context context, byte[] sqlite,
                                             int expectedCount)
            throws IOException {
        File db = LocalDb.dbFile(context);
        File parent = db.getParentFile();
        if (parent != null) {
            parent.mkdirs();
        }
        String stamp = String.valueOf(System.currentTimeMillis());
        File temp = new File(parent, LocalDb.DB_NAME + ".restore-" + stamp);
        File rollback = new File(parent, LocalDb.DB_NAME + ".rollback-" + stamp);
        try {
            try (FileOutputStream out = new FileOutputStream(temp)) {
                out.write(sqlite);
                out.getFD().sync();
            }
            int count = validateSqliteFile(temp);
            if (count != expectedCount) {
                throw new IOException("Restored library count mismatch.");
            }
            LocalDb.closeInstance();
            deleteSidecars(db);
            boolean hadOld = db.exists();
            if (hadOld && !db.renameTo(rollback)) {
                throw new IOException("Could not move the current library "
                        + "aside; nothing was changed.");
            }
            if (!temp.renameTo(db)) {
                if (hadOld) {
                    rollback.renameTo(db);
                }
                throw new IOException("Could not move the restored library "
                        + "into place; your previous library was kept.");
            }
            deleteSidecars(db);
            try {
                int live = LocalDb.get(context).count();
                if (live != expectedCount) {
                    throw new IOException("Restored library has " + live
                            + " papers, expected " + expectedCount + ".");
                }
            } catch (RuntimeException | IOException verifyFailure) {
                LocalDb.closeInstance();
                db.delete();
                deleteSidecars(db);
                if (hadOld) {
                    rollback.renameTo(db);
                }
                throw new IOException("Restored library did not verify ("
                        + verifyFailure.getMessage()
                        + "); your previous library was kept.",
                        verifyFailure);
            }
            rollback.delete();
        } finally {
            temp.delete();
        }
    }

    private static void deleteSidecars(File db) {
        new File(db.getPath() + "-wal").delete();
        new File(db.getPath() + "-shm").delete();
        new File(db.getPath() + "-journal").delete();
    }

    /** iOS payload: replace the paper rows from library.json. */
    private static void restorePapersFromJson(Context context,
                                              JSONObject root) {
        JSONArray papers = Ui.array(root, "papers");
        List<JSONObject> items = new ArrayList<>();
        for (int i = 0; i < papers.length(); i++) {
            JSONObject paper = papers.optJSONObject(i);
            if (paper != null) {
                items.add(normalisePaper(paper));
            }
        }
        // Honour the source order (addedOrder) as seq order.
        items.sort(Comparator.comparingInt(
                item -> item.optInt("_seq", Integer.MAX_VALUE)));
        LocalDb.get(context).replaceAll(items);
    }

    /**
     * Replace collections, saved searches, custom themes, notes and
     * attachment names from library.json. Runs after settings import,
     * so pre-existing Android state cannot survive a cross-platform
     * restore; a same-named saved search takes the restored query.
     */
    private static void applyLibraryExtras(Context context, JSONObject root)
            throws IOException {
        List<String> collections = new ArrayList<>();
        JSONArray rawCollections = Ui.array(root, "collections");
        for (int i = 0; i < rawCollections.length(); i++) {
            collections.add(rawCollections.optString(i));
        }
        Store.replaceCollections(context, collections);

        JSONArray searches = Ui.array(root, "saved_searches");
        if (searches.length() == 0) {
            searches = Ui.array(root, "savedSearches");
        }
        Store.replaceSavedSearches(context, searches);

        // Notes + attachment names, per paper (plus any root maps).
        JSONObject notes = new JSONObject();
        JSONObject attachments = new JSONObject();
        JSONArray papers = Ui.array(root, "papers");
        try {
            for (int i = 0; i < papers.length(); i++) {
                JSONObject paper = papers.optJSONObject(i);
                if (paper == null) {
                    continue;
                }
                String id = paper.optString("id");
                if (id.isEmpty()) {
                    continue;
                }
                String note = paper.optString("note", "");
                if (!note.isEmpty()) {
                    notes.put(id, note);
                }
                JSONArray names = paper.optJSONArray("attachments");
                if (names != null && names.length() > 0) {
                    JSONArray cleaned = new JSONArray();
                    for (int n = 0; n < names.length(); n++) {
                        Object entry = names.opt(n);
                        if (entry instanceof String
                                && !((String) entry).isEmpty()) {
                            cleaned.put(entry);
                        } else if (entry instanceof JSONObject) {
                            String filename = ((JSONObject) entry)
                                    .optString("filename", "");
                            if (!filename.isEmpty()) {
                                cleaned.put(filename);
                            }
                        }
                    }
                    if (cleaned.length() > 0) {
                        attachments.put(id, cleaned);
                    }
                }
            }
            JSONObject rootNotes = root.optJSONObject("notes");
            if (rootNotes != null) {
                JSONArray names = rootNotes.names();
                for (int i = 0; names != null && i < names.length(); i++) {
                    String id = names.optString(i);
                    if (rootNotes.opt(id) instanceof String) {
                        notes.put(id, rootNotes.optString(id));
                    }
                }
            }
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        Store.replaceNotes(context, notes);
        Store.replaceAttachments(context, attachments);

        if (root.has("customThemes")) {
            // Replace, not add: clear the stored list first.
            context.getSharedPreferences("scholara", Context.MODE_PRIVATE)
                    .edit().remove("custom_themes").commit();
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
        }
        String selected = root.optString("selectedTheme", "");
        if (selected.isEmpty()) {
            selected = root.optString("selected_theme", "");
        }
        if (!selected.isEmpty()) {
            Theme.save(context, selected);
        }
        for (String key : new String[]{"auto_check_updates",
                "autoCheckUpdates"}) {
            if (root.opt(key) instanceof Boolean) {
                Updates.setAutoCheckEnabled(context, root.optBoolean(key));
                break;
            }
        }
    }

    /**
     * iOS paper shape -> Android row shape. Keeps note, attachment
     * names, date and addedOrder (as _seq) instead of dropping them.
     */
    static JSONObject normalisePaper(JSONObject paper) {
        JSONObject item = new JSONObject();
        try {
            item.put("id", paper.optString("id"));
            item.put("title", Ui.str(paper, "title"));
            JSONArray authors = Ui.array(paper, "authors");
            if (authors.length() > 0) {
                StringBuilder joined = new StringBuilder();
                for (int i = 0; i < authors.length(); i++) {
                    String author = authors.optString(i);
                    if (author.isEmpty()) {
                        continue;
                    }
                    if (joined.length() > 0) {
                        joined.append("; ");
                    }
                    joined.append(author);
                }
                item.put("creators", joined.toString());
                item.put("creator_list", Store.creatorList(joined.toString()));
            } else {
                item.put("creators", Ui.str(paper, "creators"));
                JSONArray creatorList = Ui.array(paper, "creator_list");
                item.put("creator_list", creatorList.length() > 0
                        ? creatorList
                        : Store.creatorList(Ui.str(paper, "creators")));
            }
            int year = paper.optInt("year", 0);
            if (year > 0 && year < 10000) {
                item.put("year", year);
            } else {
                item.put("year", JSONObject.NULL);
            }
            String date = Ui.str(paper, "date");
            item.put("date", !date.isEmpty() ? date
                    : (year > 0 ? String.valueOf(year) : ""));
            item.put("container_title", paper.has("venue")
                    ? Ui.str(paper, "venue") : Ui.str(paper, "container_title"));
            item.put("doi", MobileLogic.normaliseDoi(Ui.str(paper, "doi")));
            item.put("url", Ui.str(paper, "url"));
            item.put("abstract_text", paper.has("abstractText")
                    ? Ui.str(paper, "abstractText")
                    : Ui.str(paper, "abstract_text"));
            String type = Ui.str(paper, "type");
            if (type.isEmpty()) {
                type = Ui.str(paper, "item_type");
            }
            item.put("item_type", type.replace('-', '_'));
            item.put("tags", stringArray(Ui.array(paper, "tags")));
            item.put("collections", stringArray(Ui.array(paper, "collections")));
            item.put("is_favorite", paper.optBoolean("isFavorite",
                    paper.optBoolean("is_favorite", false)));
            String status = paper.optString("readingStatus",
                    paper.optString("reading_status", "unread"));
            item.put("reading_status",
                    ("reading".equals(status) || "read".equals(status))
                            ? status : "unread");
            item.put("priority",
                    Math.max(0, Math.min(3, paper.optInt("priority", 0))));
            item.put("deleted", paper.optBoolean("isTrashed",
                    paper.optBoolean("deleted", false)));
            item.put("note", paper.optString("note", ""));
            JSONArray attachments = paper.optJSONArray("attachments");
            item.put("attachments",
                    attachments == null ? new JSONArray() : attachments);
            int addedOrder = paper.optInt("addedOrder",
                    paper.optInt("_seq", 0));
            if (addedOrder > 0) {
                item.put("_seq", addedOrder);
            }
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        return item;
    }

    private static JSONArray stringArray(JSONArray raw) {
        JSONArray cleaned = new JSONArray();
        for (int i = 0; i < raw.length(); i++) {
            if (raw.opt(i) instanceof String
                    && !raw.optString(i).trim().isEmpty()) {
                cleaned.put(raw.optString(i).trim());
            }
        }
        return cleaned;
    }
}
