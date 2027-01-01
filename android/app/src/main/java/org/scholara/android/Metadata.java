package org.scholara.android;

import android.app.Activity;
import android.content.Context;
import android.os.Handler;
import android.os.Looper;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Real metadata fetching for Add-by-identifier: Crossref / OpenAlex
 * for DOIs, the arXiv API for arXiv ids (and arXiv DOIs), Open
 * Library / Google Books for ISBNs, PubMed for PMIDs. No API key;
 * a polite User-Agent identifies the app. Parsing lives in
 * {@link MobileLogic} (unit-tested); this class is only the HTTP,
 * on a background thread with callbacks on the main thread.
 *
 * <p>Fetches are cancellable: {@link #fetchCancellable} returns a
 * {@link FetchHandle}; cancelling it (dialog dismissed, "add manually
 * instead", a newer fetch superseding it) guarantees neither callback
 * fires afterwards, even if the HTTP response lands later. Callbacks
 * also never fire into a finishing/destroyed activity when the
 * activity overload is used.
 */
public final class Metadata {

    private Metadata() {
    }

    public interface Callback {
        void onFetched(MobileLogic.FetchedPaper paper);

        /** Every source failed; message is fit to show the user. */
        void onError(String message);
    }

    /**
     * Handle for one in-flight fetch. {@link #cancel()} is idempotent
     * and disconnects the live HTTP connection when there is one.
     */
    public static final class FetchHandle {
        private final long generation;
        private final AtomicBoolean cancelled = new AtomicBoolean(false);
        private volatile HttpURLConnection connection;

        private FetchHandle(long generation) {
            this.generation = generation;
        }

        public void cancel() {
            cancelled.set(true);
            HttpURLConnection live = connection;
            if (live != null) {
                live.disconnect();
            }
        }

        public boolean isCancelled() {
            return cancelled.get();
        }

        public long generation() {
            return generation;
        }
    }

    private static final ExecutorService EXECUTOR =
            Executors.newSingleThreadExecutor();
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final AtomicLong GENERATION = new AtomicLong(0);
    private static volatile FetchHandle latest;

    static String userAgent() {
        return "Scholara/" + Theme.VERSION
                + " (Android; +https://github.com/Zul-Qarnain/scholara)";
    }

    /** Fetch metadata for a recognised identifier, sources in order. */
    public static void fetch(String kind, String value, Callback callback) {
        fetchCancellable(null, kind, value, callback);
    }

    /**
     * Cancellable fetch. Starting a new fetch cancels the previous
     * unfinished one, so a superseded request can never insert a
     * paper after the user has moved on.
     */
    public static FetchHandle fetchCancellable(String kind, String value,
                                               Callback callback) {
        return fetchCancellable(null, kind, value, callback);
    }

    /** As above; callbacks are dropped if the activity is gone. */
    public static FetchHandle fetchCancellable(Activity activity, String kind,
                                               String value,
                                               Callback callback) {
        FetchHandle handle = new FetchHandle(GENERATION.incrementAndGet());
        FetchHandle previous = latest;
        latest = handle;
        if (previous != null) {
            previous.cancel();
        }
        List<String[]> sources = MobileLogic.metadataSources(kind, value);
        EXECUTOR.execute(() -> {
            List<String> failures = new ArrayList<>();
            boolean anyNotFound = false;
            boolean anyUnreachable = false;
            for (String[] source : sources) {
                if (handle.isCancelled()) {
                    return;
                }
                try {
                    String body = httpGet(source[1], handle);
                    if (handle.isCancelled()) {
                        return;
                    }
                    MobileLogic.FetchedPaper paper = MobileLogic.parseMetadata(
                            source[0], body, kind, value);
                    if (paper != null) {
                        postFetched(activity, handle, callback, paper);
                        return;
                    }
                    anyNotFound = true;
                    failures.add(source[0] + " has no record for this "
                            + kind);
                } catch (HttpStatusException e) {
                    if (e.status == 404) {
                        anyNotFound = true;
                        failures.add(source[0] + " has no record for this "
                                + kind);
                    } else {
                        anyUnreachable = true;
                        failures.add(source[0] + " answered HTTP " + e.status);
                    }
                } catch (Exception e) {
                    if (handle.isCancelled()) {
                        return;
                    }
                    anyUnreachable = true;
                    failures.add(source[0] + " could not be reached");
                }
            }
            if (handle.isCancelled()) {
                return;
            }
            String message = combinedError(kind, failures,
                    anyNotFound, anyUnreachable);
            postError(activity, handle, callback, message);
        });
        return handle;
    }

    /** Cancel the most recent fetch, if any (dialog dismissed). */
    public static void cancelLatestFetch() {
        FetchHandle handle = latest;
        if (handle != null) {
            handle.cancel();
        }
    }

    private static boolean activityGone(Activity activity) {
        return activity != null
                && (activity.isFinishing() || activity.isDestroyed());
    }

    private static void postFetched(Activity activity, FetchHandle handle,
                                    Callback callback,
                                    MobileLogic.FetchedPaper paper) {
        MAIN.post(() -> {
            if (!handle.isCancelled() && !activityGone(activity)) {
                callback.onFetched(paper);
            }
        });
    }

    private static void postError(Activity activity, FetchHandle handle,
                                  Callback callback, String message) {
        MAIN.post(() -> {
            if (!handle.isCancelled() && !activityGone(activity)) {
                callback.onError(message);
            }
        });
    }

    /**
     * One honest error naming every source tried, so "identifier not
     * found" is distinguishable from "offline": a Crossref 404 plus
     * an unreachable OpenAlex says both, not just the last failure.
     */
    private static String combinedError(String kind, List<String> failures,
                                        boolean anyNotFound,
                                        boolean anyUnreachable) {
        if (failures.isEmpty()) {
            return "No metadata source for this identifier.";
        }
        String joined = String.join("; ", failures) + ".";
        if (anyNotFound && !anyUnreachable) {
            return joined + " Check the " + kind
                    + " and try again, or save the identifier only.";
        }
        if (anyUnreachable && !anyNotFound) {
            return joined + " Check the connection and try again, "
                    + "or save the identifier only.";
        }
        return joined + " The " + kind + " may not exist, or the "
                + "connection may be down; check both and try again.";
    }

    static final class HttpStatusException extends Exception {
        final int status;

        HttpStatusException(int status) {
            super("HTTP " + status);
            this.status = status;
        }
    }

    /** GET with the app User-Agent; throws on non-2xx. 4 MB cap. */
    static String httpGet(String url) throws Exception {
        return httpGet(url, null);
    }

    private static String httpGet(String url, FetchHandle handle)
            throws Exception {
        HttpURLConnection connection =
                (HttpURLConnection) new URL(url).openConnection();
        if (handle != null) {
            handle.connection = connection;
            if (handle.isCancelled()) {
                connection.disconnect();
                throw new IllegalStateException("Fetch cancelled");
            }
        }
        try {
            connection.setRequestProperty("User-Agent", userAgent());
            connection.setRequestProperty("Accept",
                    "application/json, application/atom+xml, text/xml");
            connection.setConnectTimeout(12000);
            connection.setReadTimeout(20000);
            connection.setInstanceFollowRedirects(true);
            int status = connection.getResponseCode();
            if (status < 200 || status >= 300) {
                throw new HttpStatusException(status);
            }
            try (InputStream in = connection.getInputStream()) {
                ByteArrayOutputStream out = new ByteArrayOutputStream();
                byte[] buffer = new byte[8192];
                int read;
                while ((read = in.read(buffer)) > 0) {
                    out.write(buffer, 0, read);
                    if (out.size() > 4 * 1024 * 1024) {
                        throw new IllegalStateException("Response too large");
                    }
                }
                return out.toString(StandardCharsets.UTF_8.name());
            }
        } finally {
            connection.disconnect();
            if (handle != null && handle.connection == connection) {
                handle.connection = null;
            }
        }
    }

    // ---------------------------------------------------- duplicates

    /**
     * ALL duplicate keys one stored paper yields: DOI (plus arXiv id
     * inside an arXiv DOI), URL-derived arXiv/ISBN (10 and 13)/
     * PMID/DOI, and any explicit isbn/pmid/arxiv_id fields. This is
     * the helper the Duplicates scope should group by, instead of
     * exact lowercased DOI only.
     */
    public static Set<String> duplicateKeys(JSONObject item) {
        if (item == null) {
            return new LinkedHashSet<>();
        }
        return MobileLogic.storedIdentifierKeys(
                Ui.str(item, "doi"), Ui.str(item, "url"),
                firstField(item, "isbn"),
                firstField(item, "pmid"),
                firstField(item, "arxiv_id", "arxiv", "eprint"));
    }

    private static String firstField(JSONObject item, String... names) {
        for (String name : names) {
            String value = Ui.str(item, name);
            if (!value.isEmpty()) {
                return value;
            }
        }
        return "";
    }

    /** Every duplicate key in the library, trashed papers included. */
    public static Set<String> existingDuplicateKeys(Context context) {
        Set<String> keys = new LinkedHashSet<>();
        for (JSONObject item : LocalDb.get(context).allItems()) {
            keys.addAll(duplicateKeys(item));
        }
        return keys;
    }

    /**
     * Keys for import de-duplication: duplicate keys plus the
     * title+year fallback for identifier-less papers, matching
     * {@link MobileLogic#importKeys}.
     */
    public static Set<String> existingImportKeys(Context context) {
        Set<String> keys = new LinkedHashSet<>();
        for (JSONObject item : LocalDb.get(context).allItems()) {
            Map<String, String> asImport = new HashMap<>();
            asImport.put("doi", Ui.str(item, "doi"));
            asImport.put("url", Ui.str(item, "url"));
            asImport.put("isbn", firstField(item, "isbn"));
            asImport.put("pmid", firstField(item, "pmid"));
            asImport.put("arxiv", firstField(item, "arxiv_id", "arxiv"));
            asImport.put("title", Ui.str(item, "title"));
            asImport.put("year", item.isNull("year")
                    ? "" : String.valueOf(item.optInt("year")));
            keys.addAll(MobileLogic.importKeys(asImport));
        }
        return keys;
    }

    /**
     * The paper already carrying this identifier, or null. Trashed
     * papers DO block re-adding (the returned item's {@code deleted}
     * flag tells the caller to say "in Trash" instead of "already in
     * your library"); otherwise trash -> re-add -> restore would
     * create two live copies. Comparison is multi-key, so a PubMed
     * paper stored with a DOI still blocks its PMID, ISBN-10 blocks
     * ISBN-13, and the arXiv DOI blocks the bare arXiv id.
     */
    public static JSONObject findDuplicate(Activity activity, String kind,
                                           String value) {
        return findDuplicateForKeys(activity,
                MobileLogic.identifierKeys(kind, value));
    }

    /** As above, for an arbitrary key set (post-fetch re-check). */
    public static JSONObject findDuplicateForKeys(Context context,
                                                  Set<String> keys) {
        if (keys == null || keys.isEmpty()) {
            return null;
        }
        for (JSONObject item : LocalDb.get(context).allItems()) {
            for (String stored : duplicateKeys(item)) {
                if (keys.contains(stored)) {
                    return item;
                }
            }
        }
        return null;
    }

    /** Duplicate check for a fetched record, on every identifier it has. */
    public static JSONObject findDuplicateForFetched(
            Context context, MobileLogic.FetchedPaper paper) {
        if (paper == null) {
            return null;
        }
        return findDuplicateForKeys(context, MobileLogic.storedIdentifierKeys(
                paper.doi, paper.url, paper.isbn, paper.pmid, paper.arxivId));
    }

    /**
     * Insert a fetched record after re-checking duplicates against
     * everything the fetch returned (the entered identifier may have
     * resolved to a DOI/PMID already in the library).
     *
     * @return the new paper id, or null when a duplicate (live or
     *         trashed) already exists and nothing was inserted.
     */
    public static String addFetched(Activity activity,
                                    MobileLogic.FetchedPaper paper) {
        if (paper == null || findDuplicateForFetched(activity, paper) != null) {
            return null;
        }
        JSONObject item = fetchedRecord(paper);
        return LocalDb.get(activity).insert(item);
    }

    /** The stored record shape for a fetched paper. */
    public static JSONObject fetchedRecord(MobileLogic.FetchedPaper paper) {
        JSONObject item = new JSONObject();
        try {
            item.put("title", paper.title);
            item.put("creators", paper.authors);
            item.put("creator_list", Store.creatorList(paper.authors));
            Integer year = parseYear(paper.year);
            item.put("year", year == null ? JSONObject.NULL : year);
            item.put("date", year == null ? "" : String.valueOf(year));
            item.put("container_title", paper.venue);
            item.put("doi", MobileLogic.normaliseDoi(paper.doi));
            item.put("url", paper.url);
            item.put("abstract_text", paper.abstractText);
            item.put("item_type", paper.type.replace('-', '_'));
            item.put("tags", new JSONArray());
            item.put("collections", new JSONArray());
            item.put("is_favorite", false);
            item.put("reading_status", "unread");
            item.put("priority", 0);
            item.put("deleted", false);
            if (!paper.isbn.isEmpty()) {
                item.put("isbn", paper.isbn);
            }
            if (!paper.pmid.isEmpty()) {
                item.put("pmid", paper.pmid);
            }
            if (!paper.arxivId.isEmpty()) {
                item.put("arxiv_id", paper.arxivId);
            }
        } catch (JSONException ignored) {
            // Plain strings/ints cannot fail to serialise.
        }
        return item;
    }

    /**
     * "Save identifier only" path: re-validates the identifier and
     * re-checks duplicates at save time (the field may have been
     * edited after the failed fetch).
     *
     * @return the new paper id, or null when the identifier is not
     *         recognised or a duplicate already exists.
     */
    public static String addByIdentifierOnly(Activity activity, String raw) {
        String value = MobileLogic.normaliseIdentifier(raw);
        String kind = MobileLogic.identifierKind(value);
        if (kind == null || findDuplicate(activity, kind, value) != null) {
            return null;
        }
        String[] doiAndUrl = MobileLogic.storedDoiAndUrl(kind, value);
        JSONObject item = new JSONObject();
        try {
            item.put("title", kind + ": " + value);
            item.put("creators", "");
            item.put("creator_list", new JSONArray());
            item.put("year", JSONObject.NULL);
            item.put("date", "");
            item.put("container_title", "");
            item.put("doi", doiAndUrl[0]);
            item.put("url", doiAndUrl[1]);
            item.put("abstract_text", "");
            item.put("item_type", "ISBN".equals(kind) ? "book"
                    : "arXiv ID".equals(kind) ? "preprint" : "journal_article");
            item.put("tags", new JSONArray());
            item.put("collections", new JSONArray());
            item.put("is_favorite", false);
            item.put("reading_status", "unread");
            item.put("priority", 0);
            item.put("deleted", false);
        } catch (JSONException ignored) {
            // Plain strings/ints cannot fail to serialise.
        }
        return LocalDb.get(activity).insert(item);
    }

    /**
     * Import de-duplication for the import dialog: returns the
     * entries to insert and appends skipped duplicates (against the
     * library, trashed included, and within the batch) to
     * {@code skippedOut} so the toast can report both counts.
     */
    public static List<Map<String, String>> filterImportDuplicates(
            Context context, List<Map<String, String>> papers,
            List<Map<String, String>> skippedOut) {
        return MobileLogic.filterDuplicateImports(
                papers, existingImportKeys(context), skippedOut);
    }

    private static Integer parseYear(String yearText) {
        if (yearText == null || yearText.trim().isEmpty()) {
            return null;
        }
        try {
            int year = Integer.parseInt(yearText.trim());
            return (year > 0 && year < 10000) ? year : null;
        } catch (NumberFormatException e) {
            return null;
        }
    }
}
