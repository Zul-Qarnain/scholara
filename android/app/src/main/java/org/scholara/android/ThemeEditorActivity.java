package org.scholara.android;

import android.app.Activity;
import android.app.Dialog;
import android.content.Intent;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Custom-theme editor: name, dark/light, and a hex field + swatch for
 * every colour role, with a live preview, hex validation and a
 * contrast warning. Themes save/apply/edit/delete here and
 * import/export as the exact JSON shape both platforms share:
 * {@code {"name":...,"is_dark":bool,"colors":{"app_bg":"#0A1018",...}}}.
 */
public class ThemeEditorActivity extends Activity {

    private static final int REQUEST_EXPORT = 71;
    private static final int REQUEST_IMPORT = 72;

    /** Role labels, in MobileLogic.THEME_ROLES order. */
    private static final String[] ROLE_LABELS = {
            "App background", "Panel background", "Bar background",
            "Card background", "Card active background", "Border",
            "Text", "Text muted", "Text faint", "Accent",
            "Tag background", "Tag text", "Button background",
            "Button hover background", "Code background", "Logo stroke",
            "Logo badge background", "On accent"};

    /** Swatch choices offered when a swatch is tapped. */
    private static final String[] SWATCHES = {
            "#0A1018", "#14110E", "#1B1713", "#0E1622", "#1E2C42", "#24344A",
            "#F7EEE2", "#F2E4D4", "#FBF5EC", "#E8D3B4", "#FFFFFF", "#000000",
            "#E6EDF7", "#8397B0", "#5D708A", "#2B2118", "#6B5A49", "#947F68",
            "#38BDF8", "#7DD3FC", "#D9A441", "#E8C789", "#9A6333", "#7A4F28",
            "#34D399", "#F87171", "#A78BFA", "#F472B6", "#FBBF24", "#60A5FA"};

    private Theme theme;
    private String originalName; // null when creating
    private boolean isDark = true;
    private EditText nameField;
    private TextView darkToggle;
    private TextView warning;
    private LinearLayout preview;
    private final Map<String, EditText> fields = new LinkedHashMap<>();
    private final Map<String, View> swatches = new LinkedHashMap<>();

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        theme = Theme.load(this);
        originalName = getIntent().getStringExtra("themeName");
        buildUi();
        MobileLogic.ThemeData start = null;
        if (originalName != null) {
            for (MobileLogic.ThemeData candidate : Theme.customThemes(this)) {
                if (candidate.name.equals(originalName)) {
                    start = candidate;
                }
            }
        }
        if (start == null) {
            // New theme starts from the active palette so every role is valid.
            start = theme.data;
            originalName = null;
        }
        fill(start);
        refreshPreview();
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

        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setBackgroundColor(theme.barBg);
        bar.setPadding(Ui.dp(this, 4), Ui.dp(this, 4), Ui.dp(this, 4), Ui.dp(this, 4));
        bar.addView(Ui.iconButton(this, theme, "‹", "Back", v -> finish()));
        TextView title = Ui.oneLine(Ui.text(this,
                originalName == null ? "New custom theme" : "Edit custom theme",
                19, theme.text, true), 1);
        bar.addView(title, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        shell.addView(bar);

        ScrollView scroll = new ScrollView(this);
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(Ui.dp(this, 16), Ui.dp(this, 14),
                Ui.dp(this, 16), Ui.dp(this, 28));
        scroll.addView(column);
        shell.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        column.addView(Ui.sectionLabel(this, theme, "NAME"));
        nameField = Ui.input(this, theme, "My theme", false);
        column.addView(nameField, Ui.stacked(this, 8));

        darkToggle = Ui.button(this, theme, "Dark theme: On", v -> {
            isDark = !isDark;
            refreshToggle();
            refreshPreview();
        });
        column.addView(darkToggle, Ui.stacked(this, 12));

        column.addView(Ui.sectionLabel(this, theme, "PREVIEW"), Ui.stacked(this, 18));
        preview = new LinearLayout(this);
        preview.setOrientation(LinearLayout.VERTICAL);
        column.addView(preview, Ui.stacked(this, 8));

        warning = Ui.text(this, "", 13, theme.accent, false);
        warning.setVisibility(View.GONE);
        column.addView(warning, Ui.stacked(this, 10));

        column.addView(Ui.sectionLabel(this, theme, "COLOURS"), Ui.stacked(this, 18));
        for (int i = 0; i < MobileLogic.THEME_ROLES.length; i++) {
            column.addView(roleRow(MobileLogic.THEME_ROLES[i], ROLE_LABELS[i]),
                    Ui.stacked(this, 8));
        }

        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.HORIZONTAL);
        actions.addView(Ui.button(this, theme, "Save", v -> save(false)),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        TextView apply = Ui.button(this, theme, "Save & apply", true, false,
                v -> save(true));
        LinearLayout.LayoutParams applyParams = new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        applyParams.leftMargin = Ui.dp(this, 10);
        actions.addView(apply, applyParams);
        column.addView(actions, Ui.stacked(this, 20));

        LinearLayout io = new LinearLayout(this);
        io.setOrientation(LinearLayout.HORIZONTAL);
        io.addView(Ui.button(this, theme, "Export JSON", v -> launchExport()),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        TextView importButton = Ui.button(this, theme, "Import JSON",
                v -> launchImport());
        LinearLayout.LayoutParams importParams = new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        importParams.leftMargin = Ui.dp(this, 10);
        io.addView(importButton, importParams);
        column.addView(io, Ui.stacked(this, 10));

        if (originalName != null) {
            column.addView(Ui.button(this, theme, "Delete theme", v ->
                    Dialogs.confirm(this, theme, "Delete this theme?",
                            "“" + originalName + "” will be removed from this "
                                    + "device. Export it first if you want to keep it.",
                            "Delete", () -> {
                                Theme.deleteCustomTheme(this, originalName);
                                Ui.toast(this, "Theme deleted.");
                                finish();
                            })), Ui.stacked(this, 10));
        }

        setContentView(root);
        Ui.applyWindow(this, theme, shell, null);
    }

    private View roleRow(String role, String label) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);

        View swatch = new View(this);
        swatch.setContentDescription(label + " swatch");
        swatch.setClickable(true);
        swatch.setOnClickListener(v -> pickSwatch(role, label));
        swatches.put(role, swatch);
        row.addView(swatch, new LinearLayout.LayoutParams(
                Ui.dp(this, 48), Ui.dp(this, 48)));

        LinearLayout titles = new LinearLayout(this);
        titles.setOrientation(LinearLayout.VERTICAL);
        titles.setPadding(Ui.dp(this, 12), 0, Ui.dp(this, 10), 0);
        titles.addView(Ui.oneLine(Ui.text(this, label, 15, theme.text, false), 1));
        titles.addView(Ui.oneLine(Ui.text(this, role, 12, theme.textFaint, false), 1));
        row.addView(titles, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        EditText field = Ui.input(this, theme, "#RRGGBB", false);
        field.setTypeface(android.graphics.Typeface.MONOSPACE);
        field.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                | android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                | android.text.InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS);
        field.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {
            }

            @Override
            public void onTextChanged(CharSequence s, int start, int before, int count) {
                refreshPreview();
            }

            @Override
            public void afterTextChanged(Editable s) {
            }
        });
        fields.put(role, field);
        row.addView(field, new LinearLayout.LayoutParams(
                Ui.dp(this, 124), ViewGroup.LayoutParams.WRAP_CONTENT));
        return row;
    }

    private void pickSwatch(String role, String label) {
        LinearLayout column = Ui.panelColumn(this);
        column.addView(Ui.text(this, label, 17, theme.text, true));
        Dialog dialog = Ui.showPanel(this, theme, column);
        LinearLayout gridRow = null;
        for (int i = 0; i < SWATCHES.length; i++) {
            if (i % 6 == 0) {
                gridRow = new LinearLayout(this);
                gridRow.setOrientation(LinearLayout.HORIZONTAL);
                column.addView(gridRow, Ui.stacked(this, 10));
            }
            String hex = SWATCHES[i];
            View cell = new View(this);
            cell.setBackground(Ui.rounded(this, Color.parseColor(hex), theme.border, 8));
            cell.setContentDescription(hex);
            cell.setClickable(true);
            cell.setOnClickListener(v -> {
                fields.get(role).setText(hex);
                dialog.dismiss();
            });
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                    Ui.dp(this, 48), Ui.dp(this, 48));
            params.rightMargin = Ui.dp(this, 8);
            gridRow.addView(cell, params);
        }
    }

    private void fill(MobileLogic.ThemeData data) {
        nameField.setText(originalName == null ? "" : data.name);
        isDark = data.isDark;
        refreshToggle();
        for (String role : MobileLogic.THEME_ROLES) {
            String hex = MobileLogic.normaliseHex(data.colors.get(role));
            fields.get(role).setText(hex == null ? "#000000" : hex);
        }
    }

    private void refreshToggle() {
        darkToggle.setText("Dark theme: " + (isDark ? "On" : "Off"));
    }

    /** Current editor state, or null when a hex field is invalid. */
    private MobileLogic.ThemeData currentData(boolean requireName) {
        MobileLogic.ThemeData data = new MobileLogic.ThemeData();
        data.name = nameField.getText().toString().trim();
        if (requireName && data.name.isEmpty()) {
            return null;
        }
        if (data.name.isEmpty()) {
            data.name = "Preview";
        }
        data.isDark = isDark;
        for (String role : MobileLogic.THEME_ROLES) {
            String hex = MobileLogic.normaliseHex(
                    fields.get(role).getText().toString());
            if (hex == null) {
                return null;
            }
            data.colors.put(role, hex);
        }
        return data;
    }

    private void refreshPreview() {
        for (String role : MobileLogic.THEME_ROLES) {
            String hex = MobileLogic.normaliseHex(
                    fields.get(role).getText().toString());
            swatches.get(role).setBackground(Ui.rounded(this,
                    hex == null ? theme.cardBg : Color.parseColor(hex),
                    theme.border, 9));
        }
        MobileLogic.ThemeData data = currentData(false);
        preview.removeAllViews();
        if (data == null) {
            warning.setText("Every colour must be a hex value like #0A1018.");
            warning.setVisibility(View.VISIBLE);
            return;
        }
        Theme previewTheme = Theme.fromData(data);
        preview.setBackground(Ui.rounded(this, previewTheme.appBg,
                previewTheme.border, 12));
        preview.setPadding(Ui.dp(this, 14), Ui.dp(this, 12),
                Ui.dp(this, 14), Ui.dp(this, 14));
        LinearLayout head = new LinearLayout(this);
        head.setOrientation(LinearLayout.HORIZONTAL);
        head.setGravity(Gravity.CENTER_VERTICAL);
        head.addView(Ui.logoBadge(this, previewTheme, 36, null),
                new LinearLayout.LayoutParams(Ui.dp(this, 36), Ui.dp(this, 36)));
        TextView headTitle = Ui.oneLine(Ui.text(this, "Scholara", 17,
                previewTheme.text, true), 1);
        headTitle.setPadding(Ui.dp(this, 10), 0, 0, 0);
        head.addView(headTitle);
        preview.addView(head);

        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setBackground(Ui.rounded(this, previewTheme.cardBg,
                previewTheme.border, 9));
        card.setPadding(Ui.dp(this, 14), Ui.dp(this, 12),
                Ui.dp(this, 14), Ui.dp(this, 12));
        card.addView(Ui.oneLine(Ui.text(this, "Example paper title", 15,
                previewTheme.text, true), 2));
        card.addView(Ui.oneLine(Ui.text(this, "Author, A. · 2026 · journal-article",
                13, previewTheme.textMuted, false), 1), Ui.stacked(this, 4));
        LinearLayout cardBottom = new LinearLayout(this);
        cardBottom.setOrientation(LinearLayout.HORIZONTAL);
        cardBottom.setGravity(Gravity.CENTER_VERTICAL);
        cardBottom.addView(Ui.tagPill(this, previewTheme, "methods", null));
        TextView accentButton = Ui.button(this, previewTheme, "Add",
                true, false, null);
        cardBottom.addView(accentButton, Ui.wrap(this, 10, 0));
        card.addView(cardBottom, Ui.stacked(this, 10));
        preview.addView(card, Ui.stacked(this, 12));

        double textRatio = MobileLogic.contrastRatio(
                data.colors.get("text"), data.colors.get("app_bg"));
        double accentRatio = MobileLogic.contrastRatio(
                data.colors.get("on_accent"), data.colors.get("accent"));
        if (textRatio < 4.5 || accentRatio < 3.0) {
            warning.setText(String.format(java.util.Locale.ROOT,
                    "Contrast warning: text on background is %.1f:1 (aim for "
                            + "4.5:1 or more), button text on accent is %.1f:1. "
                            + "You can still save it.", textRatio, accentRatio));
            warning.setVisibility(View.VISIBLE);
        } else {
            warning.setVisibility(View.GONE);
        }
    }

    private void save(boolean apply) {
        MobileLogic.ThemeData data = currentData(true);
        if (data == null) {
            Ui.toast(this, nameField.getText().toString().trim().isEmpty()
                    ? "Give the theme a name first."
                    : "Every colour must be a hex value like #0A1018.");
            return;
        }
        if (originalName != null && !originalName.equals(data.name)) {
            Theme.deleteCustomTheme(this, originalName);
        }
        Theme.saveCustomTheme(this, data);
        if (apply) {
            Theme.save(this, Theme.CUSTOM_PREFIX + data.name);
        }
        Ui.toast(this, apply ? "Theme applied." : "Theme saved.");
        finish();
    }

    // ------------------------------------------------------ import/export

    private void launchExport() {
        if (currentData(true) == null) {
            Ui.toast(this, "Name the theme and fix any invalid hex colours first.");
            return;
        }
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("application/json");
        intent.putExtra(Intent.EXTRA_TITLE,
                nameField.getText().toString().trim() + ".json");
        try {
            startActivityForResult(intent, REQUEST_EXPORT);
        } catch (Exception e) {
            Ui.toast(this, "No file picker found on this device.");
        }
    }

    private void launchImport() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("*/*");
        try {
            startActivityForResult(intent, REQUEST_IMPORT);
        } catch (Exception e) {
            Ui.toast(this, "No file picker found on this device.");
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (resultCode != RESULT_OK || data == null || data.getData() == null) {
            return;
        }
        Uri uri = data.getData();
        try {
            if (requestCode == REQUEST_EXPORT) {
                MobileLogic.ThemeData themeData = currentData(true);
                if (themeData == null) {
                    return;
                }
                try (OutputStream out = getContentResolver().openOutputStream(uri)) {
                    if (out != null) {
                        out.write(MobileLogic.themeToJson(themeData)
                                .getBytes(StandardCharsets.UTF_8));
                    }
                }
                Ui.toast(this, "Theme exported as JSON.");
            } else if (requestCode == REQUEST_IMPORT) {
                String json;
                try (InputStream in = getContentResolver().openInputStream(uri);
                     ByteArrayOutputStream buffer = new ByteArrayOutputStream()) {
                    if (in == null) {
                        throw new java.io.IOException("Could not open the file.");
                    }
                    byte[] chunk = new byte[8192];
                    int read;
                    while ((read = in.read(chunk)) > 0) {
                        buffer.write(chunk, 0, read);
                    }
                    json = buffer.toString(StandardCharsets.UTF_8.name());
                }
                MobileLogic.ThemeData imported = MobileLogic.themeFromJson(json);
                if (imported == null) {
                    Ui.toast(this, "That file is not a Scholara theme JSON "
                            + "(name, is_dark and all 18 colours are required).");
                    return;
                }
                originalName = null;
                fill(imported);
                nameField.setText(imported.name);
                refreshPreview();
                Ui.toast(this, "Theme imported — review it, then Save.");
            }
        } catch (Exception e) {
            Ui.toast(this, "Could not complete that: " + e.getMessage());
        }
    }
}
