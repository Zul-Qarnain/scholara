package org.scholara.android;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

/**
 * The Settings screen: the desktop appearance picker (Midnight /
 * Parchment / Ink, same subtitles) with a working, persisted theme
 * switch, plus About and Updates.
 */
public class SettingsActivity extends Activity
        implements Ui.TopBarHost, Dialogs.Host {

    private Theme theme;
    private String dbPath;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        theme = Theme.load(this);
        Ui.applyWindow(this, theme);
        dbPath = getIntent().getStringExtra("dbPath");
        buildUi();
    }

    private void buildUi() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(theme.appBg);
        root.addView(Ui.topBar(this, theme, this, null));

        ScrollView scroll = new ScrollView(this);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(Ui.dp(this, 16), Ui.dp(this, 14),
                Ui.dp(this, 16), Ui.dp(this, 28));
        scroll.addView(column);
        root.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        column.addView(Ui.text(this, "Settings", 20, theme.text, true));
        column.addView(Ui.sectionLabel(this, theme, "APPEARANCE"), Ui.stacked(this, 18));
        for (Theme candidate : Theme.all()) {
            column.addView(themeRow(candidate), Ui.stacked(this, 10));
        }
        column.addView(Ui.text(this,
                "The theme is remembered in settings.json — it is a preference of "
                        + "this device, not library data.",
                13.5f, theme.textMuted, false), Ui.stacked(this, 14));

        column.addView(Ui.sectionLabel(this, theme, "ABOUT"), Ui.stacked(this, 22));
        LinearLayout about = new LinearLayout(this);
        about.setOrientation(LinearLayout.VERTICAL);
        about.setBackground(Ui.rounded(this, theme.cardBg, theme.border, 9));
        about.setPadding(Ui.dp(this, 14), Ui.dp(this, 12), Ui.dp(this, 14), Ui.dp(this, 12));
        about.addView(Ui.text(this, "Scholara v" + Theme.VERSION, 15, theme.text, false));
        about.addView(Ui.text(this, "Local-first · no account needed", 13.5f,
                theme.textMuted, false), Ui.stacked(this, 3));
        column.addView(about, Ui.stacked(this, 8));

        column.addView(Ui.sectionLabel(this, theme, "UPDATES"), Ui.stacked(this, 22));
        LinearLayout updatesRow = new LinearLayout(this);
        updatesRow.setOrientation(LinearLayout.HORIZONTAL);
        updatesRow.addView(Ui.button(this, theme, "Check for updates", v -> {
            Ui.toast(this, "Opening the Scholara releases page…");
            Dialogs.openUrl(this, "https://github.com/Zul-Qarnain/scholara/releases");
        }));
        column.addView(updatesRow, Ui.stacked(this, 8));

        setContentView(root);
    }

    /** One appearance row: swatch preview, name, desktop subtitle, ✓. */
    private View themeRow(Theme candidate) {
        boolean selected = candidate.name.equals(theme.name);
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setBackground(Ui.rounded(this, theme.cardBg,
                selected ? theme.accent : theme.border, 10));
        row.setPadding(Ui.dp(this, 14), Ui.dp(this, 12), Ui.dp(this, 14), Ui.dp(this, 12));

        // Swatch: the candidate's panel with its accent and muted bars.
        LinearLayout swatch = new LinearLayout(this);
        swatch.setOrientation(LinearLayout.VERTICAL);
        swatch.setBackground(Ui.rounded(this, candidate.panelBg, candidate.border, 7));
        swatch.setPadding(Ui.dp(this, 9), Ui.dp(this, 12), Ui.dp(this, 9), Ui.dp(this, 12));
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
        titles.addView(Ui.text(this, candidate.label, 16, theme.text, true));
        titles.addView(Ui.text(this, candidate.subtitle, 13.5f,
                theme.textMuted, false), Ui.stacked(this, 3));
        row.addView(titles, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        if (selected) {
            row.addView(Ui.text(this, "✓", 20, theme.accent, true));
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
        Dialogs.showImport(this, theme);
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
    public void onSearch() {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        startActivity(intent);
    }

    @Override
    public String dbPath() {
        return dbPath;
    }

    @Override
    public void openItem(String id) {
        Store.setSelectedId(this, id);
        Intent intent = new Intent(this, DetailActivity.class);
        intent.putExtra("dbPath", dbPath);
        intent.putExtra("itemId", id);
        startActivity(intent);
    }

    @Override
    public void openSettings() {
        // Already here.
    }

    @Override
    public void manualAdded(String id) {
        openItem(id);
    }

    @Override
    public void themeChanged() {
        recreate();
    }
}
