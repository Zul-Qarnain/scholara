package org.scholara.android;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.content.res.ColorStateList;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;

/**
 * Settings, mobile v3: Appearance (Midnight / Parchment / Ink plus
 * custom themes with edit/delete), Backup (export/restore the
 * single-file backup), Library (labelled demo loader, empty trash),
 * About and Updates. Same sections and labels on iOS.
 */
public class SettingsActivity extends Activity
        implements Ui.TopBarHost, Dialogs.Host {

    private Theme theme;
    private boolean firstResume = true;
    private ScrollView scroll;
    private LinearLayout backupSection;
    private LinearLayout updatesSection;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        theme = Theme.load(this);
        buildUi();
        if ("backup".equals(getIntent().getStringExtra("focus"))) {
            scroll.post(() -> scroll.smoothScrollTo(0, backupSection.getTop()));
        } else if ("updates".equals(getIntent().getStringExtra("focus"))) {
            scroll.post(() -> scroll.smoothScrollTo(0, updatesSection.getTop()));
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (firstResume) {
            firstResume = false;
            return;
        }
        // Returning from the theme editor / backup restore: rebuild so
        // custom-theme rows and colours are current.
        theme = Theme.load(this);
        buildUi();
    }

    private void buildUi() {
        // Bar colour behind the system bars; shell padded inside.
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
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(Ui.dp(this, 16), Ui.dp(this, 14),
                Ui.dp(this, 16), Ui.dp(this, 28));
        scroll.addView(column);
        shell.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        shell.addView(Ui.bottomNav(this, theme, this, "settings"));

        LinearLayout headingRow = new LinearLayout(this);
        headingRow.setOrientation(LinearLayout.HORIZONTAL);
        headingRow.setGravity(Gravity.CENTER_VERTICAL);
        headingRow.addView(Ui.iconButton(this, theme, "‹", "Back to library",
                v -> finish()));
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
        LinearLayout backupButtons = new LinearLayout(this);
        backupButtons.setOrientation(LinearLayout.HORIZONTAL);
        backupButtons.addView(Ui.button(this, theme, "Export backup",
                        true, false, v -> Backup.launchExport(this)),
                new LinearLayout.LayoutParams(0,
                        ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        TextView restore = Ui.button(this, theme, "Restore backup",
                v -> Backup.launchRestore(this));
        LinearLayout.LayoutParams restoreParams = new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        restoreParams.leftMargin = Ui.dp(this, 10);
        backupButtons.addView(restore, restoreParams);
        backupSection.addView(backupButtons, Ui.stacked(this, 12));
        column.addView(backupSection, Ui.stacked(this, 24));

        // LIBRARY
        column.addView(Ui.sectionLabel(this, theme, "LIBRARY"),
                Ui.stacked(this, 24));
        column.addView(Ui.button(this, theme,
                "Load example library (demo)", v -> {
                    int added = ExampleLibrary.load(this);
                    Ui.toast(this, added == 0
                            ? "Example library is already loaded."
                            : "Loaded " + added + " example papers (demo data).");
                }), Ui.stacked(this, 10));
        column.addView(Ui.text(this,
                "Demo only: adds clearly-labelled example papers so you can "
                        + "look around. Your real library starts empty.",
                13, theme.textMuted, false), Ui.stacked(this, 8));
        column.addView(Ui.button(this, theme, "Empty Trash", v ->
                Dialogs.confirm(this, theme, "Empty Trash?",
                        "Every paper in Trash will be permanently deleted "
                                + "from this device. This cannot be undone.",
                        "Empty Trash", () -> {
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

        // UPDATES — download icon badge + label/description + a
        // real switch, identical to desktop and iOS.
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
        autoSwitch.setChecked(Updates.autoCheckEnabled(this));
        autoSwitch.setContentDescription("Automatic updates");
        autoSwitch.setThumbTintList(new ColorStateList(
                new int[][]{{android.R.attr.state_checked}, {}},
                new int[]{theme.onAccent, theme.textFaint}));
        autoSwitch.setTrackTintList(new ColorStateList(
                new int[][]{{android.R.attr.state_checked}, {}},
                new int[]{theme.accent, theme.buttonBg}));
        autoSwitch.setOnCheckedChangeListener((button, checked) ->
                Updates.setAutoCheckEnabled(this, checked));
        updateRow.addView(autoSwitch);
        column.addView(updateRow, Ui.stacked(this, 8));
        long lastCheck = Updates.lastCheckMs(this);
        String lastChecked = lastCheck > 0
                ? new java.text.SimpleDateFormat("yyyy-MM-dd",
                        java.util.Locale.US).format(new java.util.Date(lastCheck))
                : "never";
        column.addView(Ui.text(this,
                "Scholara v" + Theme.VERSION + " · Last checked: " + lastChecked,
                13, theme.textMuted, false), Ui.stacked(this, 8));
        column.addView(Ui.button(this, theme, "Check for updates",
                v -> Updates.check(this, theme, true)), Ui.stacked(this, 10));

        setContentView(root);
        Ui.applyWindow(this, theme, shell, null);
    }

    /** One appearance row: swatch preview, name, subtitle, ✓, edit. */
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
        }
        row.setClickable(true);
        row.setOnClickListener(v -> {
            if (!candidate.name.equals(theme.name)) {
                Theme.save(this, candidate.name);
                recreate();
            }
        });
        return row;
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
            try {
                Backup.writeToUri(this, uri);
                Ui.toast(this, "Backup exported.");
            } catch (Exception e) {
                Ui.toast(this, "Backup failed: " + e.getMessage());
            }
        } else if (requestCode == Backup.REQUEST_RESTORE) {
            try {
                Backup.PendingRestore pending = Backup.readPending(this, uri);
                Dialogs.confirm(this, theme, "Restore this backup?",
                        pending.summary, "Restore", () -> {
                            try {
                                String safety = Backup.applyRestore(this, pending);
                                Ui.toast(this, "Backup restored. Safety copy: "
                                        + safety);
                                recreate();
                            } catch (Exception e) {
                                Ui.toast(this, "Restore failed: " + e.getMessage());
                            }
                        });
            } catch (Exception e) {
                Ui.toast(this, e.getMessage());
            }
        }
    }

    // ------------------------------------------------------- host events

    @Override
    public void onLogo() {
        finish();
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
        scroll.post(() -> scroll.smoothScrollTo(0, backupSection.getTop()));
    }

    @Override
    public void onSearch() {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP
                | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        intent.putExtra("query", "");
        startActivity(intent);
    }

    @Override
    public void onLibrary() {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP
                | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        intent.putExtra("screen", "library");
        startActivity(intent);
    }

    @Override
    public void onQueue() {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP
                | Intent.FLAG_ACTIVITY_SINGLE_TOP);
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
        recreate();
    }

    @Override
    public void importFile() {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP
                | Intent.FLAG_ACTIVITY_SINGLE_TOP);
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
}
