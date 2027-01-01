package org.scholara.android;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.security.MessageDigest;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Update checking against GitHub Releases
 * (Zul-Qarnain/scholara). The list endpoint is used, not /latest,
 * because alpha releases are prereleases and /latest skips those.
 * Nothing installs silently: a newer release asks first, the APK
 * download is verified against the asset size (and SHA-256 digest
 * when the API provides one), and Android's own installer — plus
 * the unknown-sources permission — stays in the user's hands.
 */
public final class Updates {

    private Updates() {
    }

    private static final String PREFS = "scholara";
    private static final String KEY_AUTO_CHECK = "auto_check_updates";
    private static final String KEY_LAST_CHECK = "last_update_check_ms";
    private static final long AUTO_CHECK_INTERVAL_MS = 24L * 60L * 60L * 1000L;
    private static final long MAX_DOWNLOAD_BYTES = 300L * 1024L * 1024L;
    private static final ExecutorService EXECUTOR =
            Executors.newSingleThreadExecutor();
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    /** Auto-check runs at most once per process after a successful check. */
    private static volatile boolean autoChecked = false;

    public static boolean autoCheckEnabled(Context context) {
        return prefs(context).getBoolean(KEY_AUTO_CHECK, true);
    }

    public static void setAutoCheckEnabled(Context context, boolean enabled) {
        prefs(context).edit().putBoolean(KEY_AUTO_CHECK, enabled).apply();
    }

    /** Epoch millis of the last completed check, 0 if never. */
    public static long lastCheckMs(Context context) {
        return prefs(context).getLong(KEY_LAST_CHECK, 0);
    }

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    private static boolean activityGone(Activity activity) {
        return activity.isFinishing() || activity.isDestroyed();
    }

    private static void dismissSafely(Dialog dialog) {
        try {
            if (dialog.isShowing()) {
                dialog.dismiss();
            }
        } catch (IllegalArgumentException ignored) {
            // The activity may already have torn down its window.
        }
    }

    /** Launch-time check: silent unless a newer release exists. */
    public static void autoCheck(Activity activity, Theme theme) {
        long now = System.currentTimeMillis();
        long last = lastCheckMs(activity);
        if (autoChecked || !autoCheckEnabled(activity)
                || (last > 0 && now - last < AUTO_CHECK_INTERVAL_MS)) {
            return;
        }
        autoChecked = true;
        check(activity, theme, false);
    }

    /**
     * Check now. Manual checks always report back (checking / up to
     * date / error); automatic ones only surface an available update.
     */
    public static void check(Activity activity, Theme theme, boolean manual) {
        if (manual) {
            Ui.toast(activity, "Checking for updates…");
        }
        EXECUTOR.execute(() -> {
            try {
                String body = Metadata.httpGet(MobileLogic.RELEASES_API_URL);
                MobileLogic.ReleaseInfo newer =
                        MobileLogic.newerRelease(body, Theme.VERSION);
                // A failed request or parse must remain eligible next launch.
                prefs(activity).edit()
                        .putLong(KEY_LAST_CHECK, System.currentTimeMillis())
                        .apply();
                MAIN.post(() -> {
                    if (activityGone(activity)) {
                        return;
                    }
                    if (newer != null) {
                        showUpdateDialog(activity, theme, newer);
                    } else if (manual) {
                        Ui.toast(activity, "Scholara v" + Theme.VERSION
                                + " is up to date.");
                    }
                });
            } catch (Exception e) {
                if (!manual) {
                    autoChecked = false;
                } else {
                    MAIN.post(() -> {
                        if (activityGone(activity)) {
                            return;
                        }
                        Ui.toastError(activity,
                                "Could not check for updates — ", e);
                    });
                }
            }
        });
    }

    private static void showUpdateDialog(Activity activity, Theme theme,
                                         MobileLogic.ReleaseInfo release) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.downloadBadge(activity, theme, 44),
                new LinearLayout.LayoutParams(Ui.dp(activity, 44),
                        Ui.dp(activity, 44)));
        column.addView(Ui.text(activity, "Update available", 19,
                theme.text, true));
        String label = release.name.isEmpty()
                ? "Scholara v" + release.version() : release.name;
        column.addView(Ui.text(activity,
                label + " is available (you have v" + Theme.VERSION
                        + "). Do you want to update?",
                14, theme.textMuted, false), Ui.stacked(activity, 8));
        if (!release.notes.trim().isEmpty()) {
            String notes = release.notes.trim();
            if (notes.length() > 600) {
                notes = notes.substring(0, 600) + "…";
            }
            column.addView(Ui.text(activity, notes, 13, theme.textFaint,
                    false), Ui.stacked(activity, 10));
        }

        Ui.FlowLayout buttons = new Ui.FlowLayout(activity);
        column.addView(buttons, Ui.stacked(activity, 16));

        Dialog dialog = Ui.showPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Later",
                v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, "View release", v -> {
            dialog.dismiss();
            Dialogs.openUrl(activity, release.htmlUrl.isEmpty()
                    ? MobileLogic.RELEASES_PAGE_URL : release.htmlUrl);
        }));
        if (!release.apkUrl.isEmpty()) {
            buttons.addView(Ui.button(activity, theme, "Update", true, false,
                    v -> {
                        dialog.dismiss();
                        downloadAndInstall(activity, theme, release);
                    }));
        }
    }

    /**
     * Download the release APK to app cache, verify size/digest,
     * then hand it to Android's installer. When install permission
     * is missing, explain and open the system setting; the verified
     * file stays cached so tapping Update again installs at once.
     */
    private static String apkFileName(String version) {
        String safe = version == null ? "" : version.replaceAll(
                "[^A-Za-z0-9._-]", "-");
        // ApkProvider rejects dot-dot path components; keep normal versions
        // readable while making unusual tags safe for the provider too.
        safe = safe.replaceAll("\\.{2,}", "-");
        while (safe.endsWith(".")) {
            safe = safe.substring(0, safe.length() - 1);
        }
        if (safe.isEmpty()) {
            safe = "unknown";
        }
        return "scholara-" + safe + ".apk";
    }

    private static void downloadAndInstall(Activity activity, Theme theme,
                                           MobileLogic.ReleaseInfo release) {
        File dir = new File(activity.getCacheDir(), "updates");
        File apk = new File(dir, apkFileName(release.version()));

        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, "Downloading update", 19,
                theme.text, true));
        TextView status = Ui.text(activity, "Starting…", 14,
                theme.textMuted, false);
        column.addView(status, Ui.stacked(activity, 8));
        Dialog progress = Ui.showPanel(activity, theme, column);
        progress.setCancelable(false);

        EXECUTOR.execute(() -> {
            try {
                if (apk.exists() && release.apkSize > 0
                        && apk.length() != release.apkSize && !apk.delete()) {
                    throw new IllegalStateException("cannot remove stale cached APK");
                }
                if (!apk.isFile() || (release.apkSize > 0
                        && apk.length() != release.apkSize)) {
                    download(release, apk, percent -> MAIN.post(() -> {
                        if (activityGone(activity)) {
                            return;
                        }
                        status.setText(percent >= 0
                                ? "Downloading… " + percent + "%"
                                : "Downloading…");
                    }));
                }
                verify(release, apk);
                MAIN.post(() -> {
                    if (activityGone(activity)) {
                        dismissSafely(progress);
                        return;
                    }
                    dismissSafely(progress);
                    install(activity, theme, apk);
                });
            } catch (Exception e) {
                MAIN.post(() -> {
                    if (activityGone(activity)) {
                        dismissSafely(progress);
                        return;
                    }
                    dismissSafely(progress);
                    Ui.toastError(activity, "Update download failed: ", e);
                });
            }
        });
    }

    private static void download(MobileLogic.ReleaseInfo release, File apk,
                                 java.util.function.IntConsumer onPercent)
            throws Exception {
        File parent = apk.getParentFile();
        if (parent == null) {
            throw new IllegalStateException("missing cache folder");
        }
        if (!parent.isDirectory() && !parent.mkdirs()) {
            throw new IllegalStateException("cannot create cache folder");
        }
        File partial = new File(parent, apk.getName() + ".part");
        HttpURLConnection connection = null;
        try {
            connection = (HttpURLConnection) new URL(release.apkUrl).openConnection();
            connection.setRequestProperty("User-Agent", Metadata.userAgent());
            connection.setConnectTimeout(15000);
            connection.setReadTimeout(60000);
            connection.setInstanceFollowRedirects(true);
            int status = connection.getResponseCode();
            if (status < 200 || status >= 300) {
                throw new IllegalStateException("server answered HTTP " + status);
            }
            long total = release.apkSize > 0
                    ? release.apkSize : connection.getContentLengthLong();
            long cap = release.apkSize > 0
                    ? Math.min(release.apkSize, MAX_DOWNLOAD_BYTES)
                    : MAX_DOWNLOAD_BYTES;
            long done = 0;
            int lastPercent = -1;
            try (InputStream in = connection.getInputStream();
                 FileOutputStream out = new FileOutputStream(partial)) {
                byte[] buffer = new byte[65536];
                int read;
                while ((read = in.read(buffer)) > 0) {
                    done += read;
                    if (done > cap) {
                        throw new IllegalStateException("download exceeds size limit");
                    }
                    out.write(buffer, 0, read);
                    if (total > 0) {
                        int percent = (int) Math.min(100,
                                Math.max(0, done * 100 / total));
                        if (percent != lastPercent) {
                            lastPercent = percent;
                            onPercent.accept(percent);
                        }
                    }
                }
            }
            if (apk.exists() && !apk.delete()) {
                throw new IllegalStateException("cannot replace cached APK");
            }
            if (!partial.renameTo(apk)) {
                throw new IllegalStateException("cannot finish download");
            }
        } catch (Exception e) {
            if (partial.exists() && !partial.delete()) {
                e.addSuppressed(new IllegalStateException("cannot delete partial download"));
            }
            throw e;
        } finally {
            if (connection != null) {
                connection.disconnect();
            }
        }
    }

    private static void verify(MobileLogic.ReleaseInfo release, File apk)
            throws Exception {
        try {
            if (release.apkSize > 0 && apk.length() != release.apkSize) {
                throw new IllegalStateException("downloaded size " + apk.length()
                        + " does not match the release (" + release.apkSize
                        + "); not installing.");
            }
            String digest = release.apkDigest;
            if (digest != null && digest.startsWith("sha256:")) {
                String expected = digest.substring("sha256:".length()).trim();
                MessageDigest sha = MessageDigest.getInstance("SHA-256");
                try (InputStream in = new FileInputStream(apk)) {
                    byte[] buffer = new byte[65536];
                    int read;
                    while ((read = in.read(buffer)) > 0) {
                        sha.update(buffer, 0, read);
                    }
                }
                StringBuilder actual = new StringBuilder();
                for (byte b : sha.digest()) {
                    actual.append(String.format("%02x", b));
                }
                if (!expected.equalsIgnoreCase(actual.toString())) {
                    throw new IllegalStateException(
                            "checksum mismatch; not installing.");
                }
            }
        } catch (Exception e) {
            // A bad cached file must not poison every later Update tap.
            if (apk.exists() && !apk.delete()) {
                e.addSuppressed(new IllegalStateException(
                        "cannot delete invalid cached APK"));
            }
            throw e;
        }
    }

    private static void install(Activity activity, Theme theme, File apk) {
        if (activityGone(activity)) {
            return;
        }
        if (Build.VERSION.SDK_INT >= 26
                && !activity.getPackageManager().canRequestPackageInstalls()) {
            Dialogs.confirm(activity, theme, "Allow installs from Scholara?",
                    "Android needs your permission before Scholara can "
                            + "install its own update. Open the system "
                            + "setting, allow it, then tap Update again — "
                            + "the verified download is kept.",
                    "Open settings", () -> {
                        if (activityGone(activity)) {
                            return;
                        }
                        Intent intent = new Intent(
                                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                Uri.parse("package:" + activity.getPackageName()));
                        try {
                            activity.startActivity(intent);
                        } catch (Exception e) {
                            if (!activityGone(activity)) {
                                Ui.toastError(activity,
                                        "Open Settings → Apps → Scholara → "
                                                + "Install unknown apps. ", e);
                            }
                        }
                    });
            return;
        }
        Uri uri = Uri.parse("content://org.scholara.android.apkprovider/"
                + apk.getName());
        Intent intent = new Intent(Intent.ACTION_VIEW);
        intent.setDataAndType(uri, "application/vnd.android.package-archive");
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
                | Intent.FLAG_ACTIVITY_NEW_TASK);
        try {
            activity.startActivity(intent);
        } catch (Exception e) {
            if (!activityGone(activity)) {
                Ui.toastError(activity, "No installer found for the update APK. ", e);
            }
        }
    }
}
