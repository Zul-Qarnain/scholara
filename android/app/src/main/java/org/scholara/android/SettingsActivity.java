package org.scholara.android;

import android.app.Activity;
import android.app.Dialog;
import android.content.Intent;
import android.content.res.ColorStateList;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;

import java.io.File;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Settings, mobile v3: Appearance (Midnight / Parchment / Ink plus
 * custom themes with edit/delete), Backup (export/restore the
 * single-file backup), Library (labelled demo loader, empty trash),
 * About and Updates. Same sections and labels on iOS.
 */
public class SettingsActivity extends Activity
        implements Ui.TopBarHost, Dialogs.Host {

    private static final String STATE_SCROLL_Y = "scrollY";

    private Theme theme;
    private String paletteHash;
    private boolean firstResume = true;
    private ScrollView scroll;
    private LinearLayout backupSection;
    private LinearLayout updatesSection;
    private TextView lastCheckedView;
    private int pendingScrollY = -1;

    private final ExecutorService ioExecutor = Executors.newSingleThreadExecutor();
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private Dialog workingDialog;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        theme = Theme.load(this);
        paletteHash = theme.paletteHash();
        if (savedInstanceState != null) {
            pendingScrollY = savedInstanceState.getInt(STATE_SCROLL_Y, -1);
        }
        int requestedScroll = pendingScrollY;
        buildUi();
        if (requestedScroll < 0) {
            if ("backup".equals(getIntent().getStringExtra("focus"))) {
                scroll.post(() -> scroll.smoothScrollTo(0, backupSection.getTop()));
            } else if ("updates".equals(getIntent().getStringExtra("focus"))) {
                scroll.post(() -> scroll.smoothScrollTo(0, updatesSection.getTop()));
            }
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        Theme loaded = Theme.load(this);
        if (!loaded.paletteHash().equals(paletteHash)) {
            recreate();
            return;
        }
        if (firstResume) {
            firstResume = false;
            refreshLastChecked();
            return;
        }
        // Returning from an editor or a file picker must not reset scroll.
        pendingScrollY = scroll == null ? -1 : scroll.getScrollY();
        theme = Theme.load(this);
        paletteHash = theme.paletteHash();
        buildUi();
    }

    @Override
    protected void onSaveInstanceState(Bundle outState) {
        outState.putInt(STATE_SCROLL_Y, scroll == null ? pendingScrollY : scroll.getScrollY());
        super.onSaveInstanceState(outState);
    }

    @Override
    protected void onDestroy() {
        mainHandler.removeCallbacksAndMessages(null);
        ioExecutor.shutdownNow();
        dismissWorking();
        super.onDestroy();
    }

    private void buildUi() {
        android.widget.FrameLayout root = new android.widget.FrameLayout(this);
        root.setBackgroundColor(theme.barBg);
        LinearLayout shell = new LinearLayout(this);
        shell.setOrientation(LinearLayout.VERTICAL);
        shell.setBackgroundColor(theme.appBg);
        root.addView(shell, new android.widget.FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT));
        shell.addView(Ui.topBar(this, theme, this));

        scroll = new ScrollView(this);
        scroll.setVerticalScrollBarEnabled(false);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(Ui.dp(this, 16), Ui.dp(this, 14),
                Ui.dp(this, 16), Ui.dp(this, 48));
        scroll.addView(column);
        shell.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        shell.addView(Ui.bottomNav(this, theme, this, "settings"));

        LinearLayout headingRow = new LinearLayout(this);
        headingRow.setOrientation(LinearLayout.HORIZONTAL);
        headingRow.setGravity(Gravity.CENTER_VERTICAL);
        headingRow.addView(Ui.iconButton(this, theme, "‹", "Back to library",
                v -> goLibrary()));
        headingRow.addView(Ui.text(this, "Settings", 20, theme.text, true));
        column.addView(headingRow);

        // APPEARANCE
        column.addView(Ui.sectionLabel(this, theme, "APPEARANCE"),
                Ui.stacked(this, 18));
        for (Theme candidate : Theme.builtins()) {
            column.addView(themeRow(candidate), Ui.stacked(this, 10));
        }
        for (MobileLogic.ThemeData custom : Theme.customThemes(this)) {
            column.addView(themeRow(Theme.fromData(custom)), Ui.stacked(this, 10));
        }
        column.addView(Ui.button(this, theme, "＋  New custom theme",
                v -> showThemeEditor(null)), Ui.stacked(this, 12));
        column.addView(Ui.button(this, theme, "Import custom theme…",
                v -> showThemeEditorImport()), Ui.stacked(this, 10));
        column.addView(Ui.text(this,
                "The theme is remembered on this device — it is a preference "
                        + "of this device, not library data. Custom themes can "
                        + "be exported and imported as JSON from the editor.",
                13, theme.textMuted, false), Ui.stacked(this, 12));

        // BACKUP
        backupSection = new LinearLayout(this);
        backupSection.setOrientation(LinearLayout.VERTICAL);
        backupSection.addView(Ui.sectionLabel(this, theme, "BACKUP"));
        backupSection.addView(Ui.text(this,
                "One backup file holds your library, settings and custom "
                        + "themes. Keep it somewhere safe; restoring replaces "
                        + "what is on this device (a safety copy is saved first).",
                13, theme.textMuted, false), Ui.stacked(this, 8));
        Ui.FlowLayout backupButtons = new Ui.FlowLayout(this);
        backupButtons.addView(Ui.button(this, theme, "Export backup",
                true, false, v -> Backup.launchExport(this)));
        backupButtons.addView(Ui.button(this, theme, "Restore backup",
                v -> Backup.launchRestore(this)));
        TextView restoreSafety = Ui.button(this, theme, "Restore safety copy",
                v -> confirmSafetyRestore());
        boolean hasSafetyCopy = Backup.latestSafetyCopy(this) != null;
        restoreSafety.setEnabled(hasSafetyCopy);
        restoreSafety.setAlpha(hasSafetyCopy ? 1f : 0.5f);
        backupButtons.addView(restoreSafety);
        backupSection.addView(backupButtons, Ui.stacked(this, 12));
        column.addView(backupSection, Ui.stacked(this, 24));

        // LIBRARY
        column.addView(Ui.sectionLabel(this, theme, "LIBRARY"),
                Ui.stacked(this, 24));
        column.addView(Ui.button(this, theme,
                "Load example library (demo)", v -> {
                    ExampleLibrary.LoadResult result = ExampleLibrary.loadWithResult(this);
                    StringBuilder message = new StringBuilder("Added ")
                            .append(result.added).append(" example papers");
                    if (result.skipped > 0) {
                        message.append("; ").append(result.skipped).append(" already present");
                    }
                    if (result.skippedTrashed > 0) {
                        message.append(" (").append(result.skippedTrashed).append(" in Trash)");
                    }
                    message.append(".");
                    Ui.toast(this, message.toString());
                }), Ui.stacked(this, 10));
        column.addView(Ui.text(this,
                "Demo only: adds clearly-labelled example papers so you can "
                        + "look around. Your real library starts empty.",
                13, theme.textMuted, false), Ui.stacked(this, 8));
        column.addView(Ui.destructiveButton(this, theme, "Empty Trash", v ->
                Dialogs.confirm(this, theme, "Empty Trash?",
                        "Every paper in Trash will be permanently deleted "
                                + "from this device. This cannot be undone.",
                        "Empty Trash", true, () -> {
                            int removed = LocalDb.get(this).emptyTrash();
                            Ui.toast(this, removed == 0
                                    ? "Trash is already empty."
                                    : "Permanently deleted " + removed
                                    + (removed == 1 ? " paper." : " papers."));
                        })), Ui.stacked(this, 12));

        // ABOUT
        column.addView(Ui.sectionLabel(this, theme, "ABOUT"), Ui.stacked(this, 24));
        LinearLayout about = new LinearLayout(this);
        about.setOrientation(LinearLayout.VERTICAL);
        about.setBackground(Ui.rounded(this, theme.cardBg, theme.border, 10));
        about.setPadding(Ui.dp(this, 14), Ui.dp(this, 12),
                Ui.dp(this, 14), Ui.dp(this, 12));
        about.addView(Ui.text(this, "Scholara v" + Theme.VERSION, 15,
                theme.text, false));
        about.addView(Ui.text(this, "Local-first · no account needed", 13,
                theme.textMuted, false), Ui.stacked(this, 3));
        column.addView(about, Ui.stacked(this, 8));

        // UPDATES — the whole row toggles the clearly coloured switch.
        updatesSection = new LinearLayout(this);
        updatesSection.setOrientation(LinearLayout.VERTICAL);
        updatesSection.addView(Ui.sectionLabel(this, theme, "UPDATES"));
        column.addView(updatesSection, Ui.stacked(this, 24));
        LinearLayout updateRow = new LinearLayout(this);
        updateRow.setOrientation(LinearLayout.HORIZONTAL);
        updateRow.setGravity(Gravity.CENTER_VERTICAL);
        updateRow.setMinimumHeight(Ui.dp(this, 64));
        updateRow.setBackground(Ui.rounded(this, theme.cardBg, theme.border, 10));
        updateRow.setPadding(Ui.dp(this, 12), Ui.dp(this, 10),
                Ui.dp(this, 12), Ui.dp(this, 10));
        updateRow.addView(Ui.downloadBadge(this, theme, 40),
                new LinearLayout.LayoutParams(Ui.dp(this, 40), Ui.dp(this, 40)));
        LinearLayout updateTitles = new LinearLayout(this);
        updateTitles.setOrientation(LinearLayout.VERTICAL);
        updateTitles.setPadding(Ui.dp(this, 12), 0, Ui.dp(this, 8), 0);
        updateTitles.addView(Ui.text(this, "Automatic updates", 15,
                theme.text, true));
        updateTitles.addView(Ui.text(this,
                "Check GitHub Releases once a day. Nothing installs "
                        + "without your click.",
                13, theme.textMuted, false), Ui.stacked(this, 2));
        updateRow.addView(updateTitles, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        Switch autoSwitch = new Switch(this);
        boolean autoChecked = Updates.autoCheckEnabled(this);
        autoSwitch.setChecked(autoChecked);
        autoSwitch.setThumbTintList(new ColorStateList(
                new int[][]{{android.R.attr.state_checked}, {}},
                new int[]{0xFFFFFFFF, theme.textFaint}));
        autoSwitch.setTrackTintList(new ColorStateList(
                new int[][]{{android.R.attr.state_checked}, {}},
                new int[]{theme.accent, theme.buttonBg}));
        updateUpdateDescription(autoSwitch, updateRow, autoChecked);
        autoSwitch.setOnCheckedChangeListener((button, checked) -> {
            Updates.setAutoCheckEnabled(this, checked);
            updateUpdateDescription(autoSwitch, updateRow, checked);
        });
        updateRow.setClickable(true);
        updateRow.setFocusable(true);
        updateRow.setOnClickListener(v -> autoSwitch.setChecked(!autoSwitch.isChecked()));
        updateRow.addView(autoSwitch);
        column.addView(updateRow, Ui.stacked(this, 8));
        lastCheckedView = Ui.text(this, "", 13, theme.textMuted, false);
        column.addView(lastCheckedView, Ui.stacked(this, 8));
        column.addView(Ui.button(this, theme, "Check for updates", v -> {
            Updates.check(this, theme, true);
            scheduleLastCheckedRefresh();
        }), Ui.stacked(this, 10));

        setContentView(root);
        Ui.applyWindow(this, theme, shell, null);
        refreshLastChecked();
        restoreScroll();
    }

    private void updateUpdateDescription(Switch autoSwitch, View row, boolean checked) {
        String state = checked ? "on" : "off";
        autoSwitch.setSelected(checked);
        autoSwitch.setContentDescription("Automatic updates: " + state);
        row.setSelected(checked);
        row.setContentDescription("Automatic updates: " + state
                + ". Tap to turn " + (checked ? "off" : "on") + ".");
    }

    private void refreshLastChecked() {
        if (lastCheckedView == null) {
            return;
        }
        long lastCheck = Updates.lastCheckMs(this);
        String lastChecked = lastCheck > 0
                ? new java.text.SimpleDateFormat("yyyy-MM-dd", java.util.Locale.US)
                .format(new java.util.Date(lastCheck))
                : "never";
        lastCheckedView.setText("Scholara v" + Theme.VERSION
                + " · Last checked: " + lastChecked);
    }

    private void scheduleLastCheckedRefresh() {
        // Updates.check writes last-check time on its worker thread. Poll a
        // few times rather than assuming a fixed network duration.
        for (int delay : new int[]{2500, 5000, 10000}) {
            mainHandler.postDelayed(this::refreshLastChecked, delay);
        }
    }

    private void restoreScroll() {
        if (scroll == null || pendingScrollY < 0) {
            return;
        }
        int target = pendingScrollY;
        pendingScrollY = -1;
        scroll.post(() -> scroll.scrollTo(0, target));
    }

    /** One appearance row: swatch preview, name, subtitle, ✓, edit/delete. */
    private View themeRow(Theme candidate) {
        boolean selected = candidate.name.equals(theme.name);
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(Ui.dp(this, 64));
        row.setBackground(Ui.rounded(this, theme.cardBg,
                selected ? theme.accent : theme.border, 10));
        row.setPadding(Ui.dp(this, 14), Ui.dp(this, 12),
                Ui.dp(this, 8), Ui.dp(this, 12));
        row.setContentDescription(candidate.label + (selected ? ", selected" : ""));
        Ui.markSelected(row, selected, selected ? "selected" : "not selected");

        LinearLayout swatch = new LinearLayout(this);
        swatch.setOrientation(LinearLayout.VERTICAL);
        swatch.setBackground(Ui.rounded(this, candidate.panelBg, candidate.border, 7));
        swatch.setPadding(Ui.dp(this, 9), Ui.dp(this, 12),
                Ui.dp(this, 9), Ui.dp(this, 12));
        View accentBar = new View(this);
        accentBar.setBackground(Ui.rounded(this, candidate.accent, 0, 999));
        swatch.addView(accentBar, new LinearLayout.LayoutParams(
                Ui.dp(this, 46), Ui.dp(this, 7)));
        View mutedBar = new View(this);
        mutedBar.setBackground(Ui.rounded(this, candidate.textMuted, 0, 999));
        LinearLayout.LayoutParams mutedParams = new LinearLayout.LayoutParams(
                Ui.dp(this, 32), Ui.dp(this, 7));
        mutedParams.topMargin = Ui.dp(this, 7);
        swatch.addView(mutedBar, mutedParams);
        row.addView(swatch, new LinearLayout.LayoutParams(
                Ui.dp(this, 66), ViewGroup.LayoutParams.WRAP_CONTENT));

        LinearLayout titles = new LinearLayout(this);
        titles.setOrientation(LinearLayout.VERTICAL);
        titles.setPadding(Ui.dp(this, 14), 0, Ui.dp(this, 8), 0);
        titles.addView(Ui.oneLine(Ui.text(this, candidate.label, 16,
                theme.text, true), 1));
        titles.addView(Ui.text(this, candidate.subtitle, 13,
                theme.textMuted, false), Ui.stacked(this, 3));
        row.addView(titles, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        if (selected) {
            row.addView(Ui.text(this, "✓", 20, theme.accent, true));
        }
        if (candidate.isCustom) {
            row.addView(Ui.iconButton(this, theme, "✎",
                    "Edit theme " + candidate.label,
                    v -> showThemeEditor(candidate.label)));
            row.addView(Ui.iconButton(this, theme, "✕",
                    "Delete theme " + candidate.label, v -> confirmDeleteTheme(candidate)));
        }
        row.setClickable(true);
        row.setFocusable(true);
        row.setOnClickListener(v -> {
            if (!candidate.name.equals(theme.name)) {
                Theme.save(this, candidate.name);
                recreate();
            }
        });
        return row;
    }

    private void confirmDeleteTheme(Theme candidate) {
        // Theme.name is the selection key (custom:Name); storage APIs use
        // the raw custom theme label.
        String name = candidate.label;
        Dialogs.confirm(this, theme, "Delete theme " + candidate.label + "?",
                "“" + candidate.label + "” will be removed from this device. "
                        + "If it is active, Midnight will be selected instead.",
                "Delete theme", true, () -> {
                    Theme.deleteCustomTheme(this, name);
                    theme = Theme.load(this);
                    paletteHash = theme.paletteHash();
                    pendingScrollY = scroll == null ? -1 : scroll.getScrollY();
                    buildUi();
                    Ui.toast(this, "Theme deleted.");
                });
    }

    // ------------------------------------------------------ backup flow

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (resultCode != RESULT_OK || data == null || data.getData() == null) {
            return;
        }
        Uri uri = data.getData();
        if (requestCode == Backup.REQUEST_EXPORT) {
            exportBackup(uri);
        } else if (requestCode == Backup.REQUEST_RESTORE) {
            readBackup(uri);
        }
    }

    private void exportBackup(Uri uri) {
        showWorking();
        ioExecutor.execute(() -> {
            Exception failure = null;
            try {
                Backup.writeToUri(this, uri);
            } catch (Exception e) {
                failure = e;
            }
            Exception result = failure;
            mainHandler.post(() -> {
                dismissWorking();
                if (activityGone()) {
                    return;
                }
                if (result == null) {
                    Ui.toast(this, "Backup exported.");
                } else {
                    Ui.toastError(this, "Backup failed: ", result);
                }
            });
        });
    }

    private void readBackup(Uri uri) {
        showWorking();
        ioExecutor.execute(() -> {
            Backup.PendingRestore pending = null;
            Exception failure = null;
            try {
                pending = Backup.readPending(this, uri);
            } catch (Exception e) {
                failure = e;
            }
            Backup.PendingRestore result = pending;
            Exception error = failure;
            mainHandler.post(() -> {
                dismissWorking();
                if (activityGone()) {
                    return;
                }
                if (error != null) {
                    Ui.toastError(this, "Could not read backup: ", error);
                    return;
                }
                Dialogs.confirm(SettingsActivity.this, theme, "Restore this backup?",
                        result.summary, "Restore", true, () -> applyBackup(result));
            });
        });
    }

    private void applyBackup(Backup.PendingRestore pending) {
        showWorking();
        ioExecutor.execute(() -> {
            String safety = null;
            Exception failure = null;
            try {
                safety = Backup.applyRestore(this, pending);
            } catch (Exception e) {
                failure = e;
            }
            String result = safety;
            Exception error = failure;
            mainHandler.post(() -> {
                dismissWorking();
                if (activityGone()) {
                    return;
                }
                if (error != null) {
                    Ui.toastError(this, "Restore failed: ", error);
                } else {
                    Ui.toast(this, "Backup restored. Safety copy saved first: " + result);
                    recreate();
                }
            });
        });
    }

    private void confirmSafetyRestore() {
        File safety = Backup.latestSafetyCopy(this);
        if (safety == null) {
            Ui.toast(this, "No safety copy is available.");
            return;
        }
        Dialogs.confirm(this, theme, "Restore safety copy?",
                "Replace the current library and settings with the newest safety copy. "
                        + "The current state will be safety-copied first.",
                "Restore safety copy", true, this::restoreSafetyCopy);
    }

    private void restoreSafetyCopy() {
        showWorking();
        ioExecutor.execute(() -> {
            Exception failure = null;
            try {
                Backup.restoreSafetyCopy(this);
            } catch (Exception e) {
                failure = e;
            }
            Exception result = failure;
            mainHandler.post(() -> {
                dismissWorking();
                if (activityGone()) {
                    return;
                }
                if (result == null) {
                    Ui.toast(this, "Safety copy restored. A new safety copy was saved first.");
                    recreate();
                } else {
                    Ui.toastError(this, "Safety-copy restore failed: ", result);
                }
            });
        });
    }

    private boolean activityGone() {
        return isFinishing() || isDestroyed();
    }

    private void showWorking() {
        dismissWorking();
        Dialog dialog = new Dialog(this);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        dialog.setContentView(Ui.text(this, "Working…", 16, theme.text, false));
        dialog.setCancelable(false);
        dialog.setCanceledOnTouchOutside(false);
        dialog.show();
        workingDialog = dialog;
    }

    private void dismissWorking() {
        if (workingDialog != null) {
            try {
                if (workingDialog.isShowing()) {
                    workingDialog.dismiss();
                }
            } catch (IllegalArgumentException ignored) {
                // The activity window may already be gone.
            }
            workingDialog = null;
        }
    }

    // ------------------------------------------------------- host events

    private void launchLibrary() {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        intent.putExtra("screen", "library");
        intent.putExtra("query", "");
        startActivity(intent);
    }

    private void goLibrary() {
        launchLibrary();
    }

    @Override
    public void onBackPressed() {
        goLibrary();
    }

    @Override
    public void onLogo() {
        goLibrary();
    }

    @Override
    public void onPalette() {
        Dialogs.showPalette(this, theme, this);
    }

    @Override
    public void onAdd() {
        Dialogs.showAdd(this, theme, this);
    }

    @Override
    public void onImport() {
        Dialogs.showImport(this, theme, this);
    }

    @Override
    public void onSync() {
        Dialogs.showSync(this, theme);
    }

    @Override
    public void onSettings() {
        // Already here.
    }

    @Override
    public void onBackup() {
        if (scroll != null && backupSection != null) {
            scroll.post(() -> scroll.smoothScrollTo(0, backupSection.getTop()));
        }
    }

    @Override
    public void onSearch() {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        intent.putExtra("query", "");
        startActivity(intent);
    }

    @Override
    public void onLibrary() {
        goLibrary();
    }

    @Override
    public void onQueue() {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        intent.putExtra("screen", "queue");
        startActivity(intent);
    }

    @Override
    public void openItem(String id) {
        Store.setSelectedId(this, id);
        Intent intent = new Intent(this, DetailActivity.class);
        intent.putExtra("itemId", id);
        startActivity(intent);
    }

    @Override
    public void openSettings() {
        // Already here.
    }

    @Override
    public void manualAdded(String id) {
        if (id != null && !id.isEmpty()) {
            openItem(id);
        }
    }

    @Override
    public void themeChanged() {
        pendingScrollY = scroll == null ? -1 : scroll.getScrollY();
        recreate();
    }

    @Override
    public void importFile() {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        intent.putExtra("action", "import");
        startActivity(intent);
    }

    @Override
    public void showBackup() {
        onBackup();
    }

    @Override
    public void showThemeEditor(String themeName) {
        Intent intent = new Intent(this, ThemeEditorActivity.class);
        if (themeName != null) {
            intent.putExtra("themeName", themeName);
        }
        startActivity(intent);
    }

    private void showThemeEditorImport() {
        Intent intent = new Intent(this, ThemeEditorActivity.class);
        intent.putExtra("action", "import");
        startActivity(intent);
    }
}
