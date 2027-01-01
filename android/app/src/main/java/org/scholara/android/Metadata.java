package org.scholara.android;

import android.app.Activity;
import android.os.Handler;
import android.os.Looper;

import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Real metadata fetching for Add-by-identifier: Crossref / OpenAlex
 * for DOIs, the arXiv API for arXiv ids (and arXiv DOIs), Open
 * Library / Google Books for ISBNs, PubMed for PMIDs. No API key;
 * a polite User-Agent identifies the app. Parsing lives in
 * {@link MobileLogic} (unit-tested); this class is only the HTTP,
 * on a background thread with callbacks on the main thread.
 */
public final class Metadata {

    private Metadata() {
    }

    public interface Callback {
        void onFetched(MobileLogic.FetchedPaper paper);

        /** Every source failed; message is fit to show the user. */
        void onError(String message);
    }

    private static final ExecutorService EXECUTOR =
            Executors.newSingleThreadExecutor();
    private static final Handler MAIN = new Handler(Looper.getMainLooper());

    static String userAgent() {
        return "Scholara/" + Theme.VERSION
                + " (Android; +https://github.com/Zul-Qarnain/scholara)";
    }

    /** Fetch metadata for a recognised identifier, sources in order. */
    public static void fetch(String kind, String value, Callback callback) {
        List<String[]> sources = MobileLogic.metadataSources(kind, value);
        EXECUTOR.execute(() -> {
            String lastError = "No metadata source for this identifier.";
            for (String[] source : sources) {
                try {
                    String body = httpGet(source[1]);
                    MobileLogic.FetchedPaper paper = MobileLogic.parseMetadata(
                            source[0], body, kind, value);
                    if (paper != null) {
                        MAIN.post(() -> callback.onFetched(paper));
                        return;
                    }
                    lastError = source[0] + " has no record for this "
                            + kind + ".";
                } catch (HttpStatusException e) {
                    lastError = e.status == 404
                            ? source[0] + " has no record for this " + kind + "."
                            : source[0] + " answered HTTP " + e.status + ".";
                } catch (Exception e) {
                    lastError = "Could not reach " + source[0]
                            + " — check the connection and try again.";
                }
            }
            String message = lastError;
            MAIN.post(() -> callback.onError(message));
        });
    }

    static final class HttpStatusException extends Exception {
        final int status;

        HttpStatusException(int status) {
            super("HTTP " + status);
            this.status = status;
        }
    }

    /** GET with the app User-Agent; throws on non-2xx. */
    static String httpGet(String url) throws Exception {
        HttpURLConnection connection =
                (HttpURLConnection) new URL(url).openConnection();
        connection.setRequestProperty("User-Agent", userAgent());
        connection.setRequestProperty("Accept",
                "application/json, application/atom+xml, text/xml");
        connection.setConnectTimeout(12000);
        connection.setReadTimeout(20000);
        connection.setInstanceFollowRedirects(true);
        int status = connection.getResponseCode();
        if (status < 200 || status >= 300) {
            connection.disconnect();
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
        } finally {
            connection.disconnect();
        }
    }

    /**
     * The live (non-trashed) paper already carrying this identifier,
     * or null. Comparison is by normalised identifier key, so a
     * pasted doi.org URL, different DOI case, or the arXiv DOI vs
     * the bare arXiv id all collide with the stored copy.
     */
    public static JSONObject findDuplicate(Activity activity, String kind,
                                           String value) {
        String key = MobileLogic.identifierKey(kind, value);
        if (key == null) {
            return null;
        }
        for (JSONObject item : LocalDb.get(activity).allItems()) {
            if (item.optBoolean("deleted", false)) {
                continue;
            }
            String stored = MobileLogic.storedIdentifierKey(
                    Ui.str(item, "doi"), Ui.str(item, "url"));
            if (key.equals(stored)) {
                return item;
            }
        }
        return null;
    }
}
