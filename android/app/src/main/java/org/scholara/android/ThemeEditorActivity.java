package org.scholara.android;

import android.app.Activity;
import android.app.Dialog;
import android.content.Intent;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Custom-theme editor: name, dark/light, and a hex field + swatch for
 * every colour role, with a live preview, hex validation and a
 * contrast warning. Themes save/apply/edit/delete here and
 * import/export as the exact JSON shape both platforms share:
 * {@code {"name":...,"is_dark":bool,"colors":{"app_bg":"#0A1018",...}}}.
 */
public class ThemeEditorActivity extends Activity
        implements Ui.TopBarHost, Dialogs.Host {

    private static final int REQUEST_EXPORT = 71;
    private static final int REQUEST_IMPORT = 72;
    private static final int MAX_IMPORT_BYTES = 1024 * 1024;
    private static final String STATE_NAME = "name";
    private static final String STATE_DARK = "isDark";
    private static final String STATE_ORIGINAL_NAME = "originalName";
    private static final String STATE_IMPORTED_UNSAVED = "importedUnsaved";
    private static final String STATE_SNAPSHOT = "snapshot";
    private static final String STATE_SCROLL_Y = "scrollY";
    private static final String STATE_HEX_PREFIX = "hex:";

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
    private String originalName; // null when creating or after import
    private boolean isDark = true;
    private boolean importedUnsaved;
    private String initialSnapshot = "";
    private EditText nameField;
    private TextView darkToggle;
    private TextView warning;
    private TextView editorTitle;
    private TextView deleteButton;
    private LinearLayout preview;
    private ScrollView scroll;
    private int pendingScrollY = -1;
    private final Map<String, EditText> fields = new LinkedHashMap<>();
    private final Map<String, View> swatches = new LinkedHashMap<>();

    private final ExecutorService ioExecutor = Executors.newSingleThreadExecutor();
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private Dialog workingDialog;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        theme = Theme.load(this);
        if (savedInstanceState == null) {
            originalName = getIntent().getStringExtra("themeName");
        } else {
            originalName = savedInstanceState.getString(STATE_ORIGINAL_NAME);
            importedUnsaved = savedInstanceState.getBoolean(STATE_IMPORTED_UNSAVED, false);
        }
        buildUi();
        if (savedInstanceState != null) {
            restoreState(savedInstanceState);
            restoreScroll();
        } else {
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
            if (originalName == null) {
                nameField.setText("");
            }
            initialSnapshot = currentSnapshot();
            refreshPreview();
            updateEditorChrome();
            if ("import".equals(getIntent().getStringExtra("action"))) {
                scroll.post(this::launchImport);
            }
        }
    }

    @Override
    protected void onSaveInstanceState(Bundle outState) {
        outState.putString(STATE_NAME, nameField.getText().toString());
        outState.putBoolean(STATE_DARK, isDark);
        outState.putString(STATE_ORIGINAL_NAME, originalName);
        outState.putBoolean(STATE_IMPORTED_UNSAVED, importedUnsaved);
        outState.putString(STATE_SNAPSHOT, initialSnapshot);
        outState.putInt(STATE_SCROLL_Y, scroll == null ? pendingScrollY : scroll.getScrollY());
        for (String role : MobileLogic.THEME_ROLES) {
            outState.putString(STATE_HEX_PREFIX + role,
                    fields.get(role).getText().toString());
        }
        super.onSaveInstanceState(outState);
    }

    @Override
    protected void onDestroy() {
        mainHandler.removeCallbacksAndMessages(null);
        ioExecutor.shutdownNow();
        dismissWorking();
        super.onDestroy();
    }

    private void restoreState(Bundle state) {
        nameField.setText(state.getString(STATE_NAME, ""));
        isDark = state.getBoolean(STATE_DARK, true);
        originalName = state.getString(STATE_ORIGINAL_NAME);
        importedUnsaved = state.getBoolean(STATE_IMPORTED_UNSAVED, false);
        initialSnapshot = state.getString(STATE_SNAPSHOT, "");
        if (initialSnapshot == null) {
            initialSnapshot = "";
        }
        pendingScrollY = state.getInt(STATE_SCROLL_Y, -1);
        for (String role : MobileLogic.THEME_ROLES) {
            fields.get(role).setText(state.getString(STATE_HEX_PREFIX + role, "#000000"));
        }
        refreshToggle();
        refreshPreview();
        updateEditorChrome();
    }

    private void restoreScroll() {
        if (scroll == null || pendingScrollY < 0) {
            return;
        }
        int target = pendingScrollY;
        pendingScrollY = -1;
        scroll.post(() -> scroll.scrollTo(0, target));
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
                Ui.dp(this, 16), Ui.dp(this, 32));
        scroll.addView(column);
        shell.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        editorTitle = Ui.text(this,
                originalName == null ? "New custom theme" : "Edit custom theme",
                20, theme.text, true);
        column.addView(editorTitle);

        column.addView(Ui.sectionLabel(this, theme, "NAME"), Ui.stacked(this, 14));
        nameField = Ui.input(this, theme, "My theme", false);
        nameField.setContentDescription("Theme name");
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

        Ui.FlowLayout io = new Ui.FlowLayout(this);
        io.addView(Ui.button(this, theme, "Export JSON", v -> launchExport()));
        io.addView(Ui.button(this, theme, "Import JSON", v -> launchImport()));
        column.addView(io, Ui.stacked(this, 20));

        deleteButton = Ui.button(this, theme, "Delete theme", v -> confirmDelete());
        column.addView(deleteButton, Ui.stacked(this, 10));

        // Sticky actions stay visible above the shell's bottom navigation.
        LinearLayout footer = new LinearLayout(this);
        footer.setOrientation(LinearLayout.HORIZONTAL);
        footer.setGravity(Gravity.CENTER_VERTICAL);
        footer.setBackgroundColor(theme.barBg);
        footer.setPadding(Ui.dp(this, 8), Ui.dp(this, 6),
                Ui.dp(this, 8), Ui.dp(this, 6));
        footer.addView(Ui.button(this, theme, "Save", v -> save(false)),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        TextView apply = Ui.button(this, theme, "Save & apply", true, false,
                v -> save(true));
        LinearLayout.LayoutParams applyParams = new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        applyParams.leftMargin = Ui.dp(this, 10);
        footer.addView(apply, applyParams);
        shell.addView(footer);
        shell.addView(Ui.bottomNav(this, theme, this, ""));

        setContentView(root);
        Ui.applyWindow(this, theme, shell, null);
        updateEditorChrome();
    }

    private View roleRow(String role, String label) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);

        View swatch = new View(this);
        swatch.setContentDescription(label + " swatch");
        swatch.setClickable(true);
        swatch.setFocusable(true);
        swatch.setOnClickListener(v -> pickSwatch(role, label));
        swatches.put(role, swatch);
        row.addView(swatch, new LinearLayout.LayoutParams(
                Ui.dp(this, 48), Ui.dp(this, 48)));

        LinearLayout titles = new LinearLayout(this);
        titles.setOrientation(LinearLayout.VERTICAL);
        titles.setPadding(Ui.dp(this, 10), 0, Ui.dp(this, 8), 0);
        TextView labelView = Ui.text(this, label, 15, theme.text, false);
        labelView.setMaxLines(2);
        titles.addView(labelView);
        TextView roleView = Ui.text(this, role, 12, theme.textFaint, false);
        roleView.setMaxLines(2);
        titles.addView(roleView, Ui.stacked(this, 2));
        row.addView(titles, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        EditText field = Ui.input(this, theme, "#RRGGBB", false);
        field.setContentDescription(label + " hex colour");
        field.setMinWidth(Ui.dp(this, 104));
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
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        return row;
    }

    private void pickSwatch(String role, String label) {
        LinearLayout column = Ui.panelColumn(this);
        column.addView(Ui.text(this, label, 17, theme.text, true));
        Ui.FlowLayout grid = new Ui.FlowLayout(this);
        column.addView(grid, Ui.stacked(this, 12));
        Dialog dialog = Ui.showPanel(this, theme, column);
        for (String hex : SWATCHES) {
            FrameLayout wrapper = new FrameLayout(this);
            wrapper.setPadding(Ui.dp(this, 3), Ui.dp(this, 3),
                    Ui.dp(this, 3), Ui.dp(this, 3));
            View cell = new View(this);
            cell.setBackground(Ui.rounded(this, Color.parseColor(hex),
                    contrastingBorder(hex), 8));
            cell.setContentDescription(hex);
            cell.setClickable(true);
            cell.setFocusable(true);
            cell.setOnClickListener(v -> {
                fields.get(role).setText(hex);
                dialog.dismiss();
            });
            wrapper.addView(cell, new FrameLayout.LayoutParams(
                    Ui.dp(this, 48), Ui.dp(this, 48), Gravity.CENTER));
            grid.addView(wrapper, new ViewGroup.LayoutParams(
                    Ui.dp(this, 54), Ui.dp(this, 54)));
        }
    }

    private void fill(MobileLogic.ThemeData data) {
        nameField.setText(data.name == null ? "" : data.name);
        isDark = data.isDark;
        refreshToggle();
        for (String role : MobileLogic.THEME_ROLES) {
            String hex = MobileLogic.normaliseHex(data.colors.get(role));
            fields.get(role).setText(hex == null ? "#000000" : hex);
        }
    }

    private void refreshToggle() {
        darkToggle.setText("Dark theme: " + (isDark ? "On" : "Off"));
        darkToggle.setContentDescription("Dark theme: " + (isDark ? "On" : "Off")
                + (isDark ? ", selected" : ""));
        darkToggle.setBackground(Ui.rounded(this,
                isDark ? theme.cardActiveBg : theme.buttonBg,
                isDark ? theme.accent : 0, 8));
        Ui.markSelected(darkToggle, isDark, isDark ? "selected" : "not selected");
    }

    private String currentSnapshot() {
        if (nameField == null) {
            return "";
        }
        StringBuilder snapshot = new StringBuilder();
        snapshot.append(nameField.getText().toString()).append('\n')
                .append(isDark ? '1' : '0');
        for (String role : MobileLogic.THEME_ROLES) {
            snapshot.append('\n').append(role).append('=')
                    .append(fields.get(role).getText().toString());
        }
        return snapshot.toString();
    }

    private boolean isDirty() {
        return importedUnsaved || !initialSnapshot.equals(currentSnapshot());
    }

    /** Current editor state, or null when a required name/hex is invalid. */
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

    private String roleLabel(String role) {
        for (int i = 0; i < MobileLogic.THEME_ROLES.length; i++) {
            if (MobileLogic.THEME_ROLES[i].equals(role)) {
                return ROLE_LABELS[i];
            }
        }
        return role;
    }

    private String validationError(boolean forSave) {
        String name = nameField.getText().toString().trim();
        if (name.isEmpty()) {
            return "Give the theme a name first.";
        }
        if (forSave && Theme.isBuiltinName(name)) {
            return "Midnight, Parchment and Ink are built-in names. Choose another name.";
        }
        List<String> invalid = new ArrayList<>();
        for (String role : MobileLogic.THEME_ROLES) {
            if (MobileLogic.normaliseHex(fields.get(role).getText().toString()) == null) {
                invalid.add(roleLabel(role));
            }
        }
        if (!invalid.isEmpty()) {
            return "Invalid hex colour for " + String.join(", ", invalid)
                    + ". Use #RRGGBB.";
        }
        return null;
    }

    private double relativeLuminance(String hex) {
        String value = MobileLogic.normaliseHex(hex);
        if (value == null) {
            return 0;
        }
        int color = Color.parseColor(value);
        double[] channels = new double[3];
        channels[0] = Color.red(color) / 255.0;
        channels[1] = Color.green(color) / 255.0;
        channels[2] = Color.blue(color) / 255.0;
        for (int i = 0; i < 3; i++) {
            channels[i] = channels[i] <= 0.03928 ? channels[i] / 12.92
                    : Math.pow((channels[i] + 0.055) / 1.055, 2.4);
        }
        return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
    }

    private int contrastingBorder(String hex) {
        return relativeLuminance(hex) < 0.18 ? 0xFFE6EDF7 : 0xFF2B2118;
    }

    private void addContrastWarning(List<String> problems, MobileLogic.ThemeData data,
                                    String foreground, String background, String label,
                                    double threshold) {
        double ratio = MobileLogic.contrastRatio(data.colors.get(foreground),
                data.colors.get(background));
        if (ratio < threshold) {
            problems.add(String.format(Locale.ROOT,
                    "%s %.1f:1 (aim for %.1f:1)", label, ratio, threshold));
        }
    }

    private void refreshPreview() {
        List<String> problems = new ArrayList<>();
        List<String> invalid = new ArrayList<>();
        for (String role : MobileLogic.THEME_ROLES) {
            String raw = fields.get(role).getText().toString();
            String hex = MobileLogic.normaliseHex(raw);
            boolean isInvalid = hex == null;
            if (isInvalid) {
                invalid.add(roleLabel(role));
            }
            int color = isInvalid ? theme.cardBg : Color.parseColor(hex);
            int border = isInvalid ? 0xFFB3261E : contrastingBorder(hex);
            swatches.get(role).setBackground(Ui.rounded(this, color, border, 9));
            fields.get(role).setBackground(Ui.rounded(this, theme.codeBg,
                    isInvalid ? 0xFFB3261E : theme.border, 8));
            fields.get(role).setContentDescription(roleLabel(role) + " hex colour"
                    + (isInvalid ? ", invalid" : ""));
        }
        if (!invalid.isEmpty()) {
            problems.add("Invalid hex colour for " + String.join(", ", invalid)
                    + ". Use #RRGGBB.");
        }

        MobileLogic.ThemeData data = currentData(false);
        preview.removeAllViews();
        if (data == null) {
            warning.setText(String.join("\n", problems));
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
        TextView previewPill = Ui.text(this, "Add", 13, previewTheme.onAccent, true);
        previewPill.setBackground(Ui.rounded(this, previewTheme.accent, 0, 999));
        previewPill.setGravity(Gravity.CENTER);
        previewPill.setMinHeight(Ui.dp(this, 48));
        previewPill.setPadding(Ui.dp(this, 14), Ui.dp(this, 6),
                Ui.dp(this, 14), Ui.dp(this, 6));
        previewPill.setContentDescription("Preview only");
        previewPill.setClickable(false);
        previewPill.setFocusable(false);
        cardBottom.addView(previewPill, Ui.wrap(this, 10, 0));
        card.addView(cardBottom, Ui.stacked(this, 10));
        preview.addView(card, Ui.stacked(this, 12));

        addContrastWarning(problems, data, "text", "app_bg",
                "Text / App background", 4.5);
        addContrastWarning(problems, data, "text_muted", "app_bg",
                "Text muted / App background", 4.5);
        addContrastWarning(problems, data, "text_faint", "app_bg",
                "Text faint / App background", 4.5);
        addContrastWarning(problems, data, "tag_text", "tag_bg",
                "Tag text / Tag background", 3.0);
        addContrastWarning(problems, data, "logo_stroke", "logo_badge_bg",
                "Logo stroke / Logo badge", 3.0);
        addContrastWarning(problems, data, "on_accent", "accent",
                "On accent / Accent", 3.0);
        double backgroundLuminance = relativeLuminance(data.colors.get("app_bg"));
        if (isDark && backgroundLuminance > 0.5) {
            problems.add("Dark theme is On but the background looks light — status bar "
                    + "icons may be unreadable.");
        } else if (!isDark && backgroundLuminance < 0.18) {
            problems.add("Dark theme is Off but the background looks dark — status bar "
                    + "icons may be unreadable.");
        }
        if (problems.isEmpty()) {
            warning.setVisibility(View.GONE);
        } else {
            warning.setText(String.join("\n", problems));
            warning.setVisibility(View.VISIBLE);
        }
    }

    private String collidingCustomTheme(String name) {
        for (MobileLogic.ThemeData existing : Theme.customThemes(this)) {
            if (originalName != null && existing.name.equalsIgnoreCase(originalName)) {
                continue;
            }
            if (existing.name.equalsIgnoreCase(name)) {
                return existing.name;
            }
        }
        return null;
    }

    private void save(boolean apply) {
        save(apply, null);
    }

    private void save(boolean apply, Runnable afterSave) {
        String error = validationError(true);
        if (error != null) {
            Ui.toast(this, error);
            return;
        }
        MobileLogic.ThemeData data = currentData(true);
        if (data == null) {
            Ui.toast(this, "Give the theme a name and fix every invalid hex colour first.");
            return;
        }
        String collision = collidingCustomTheme(data.name);
        if (collision != null) {
            Dialogs.confirm(this, theme, "Replace existing theme " + collision + "?",
                    "Saving “" + data.name + "” will replace the existing custom theme "
                            + "with that name.",
                    "Replace", true, () -> performSave(data, apply, afterSave, collision));
        } else {
            performSave(data, apply, afterSave, null);
        }
    }

    private void performSave(MobileLogic.ThemeData data, boolean apply,
                             Runnable afterSave, String replacedName) {
        boolean replacedWasSelected = replacedName != null
                && (Theme.CUSTOM_PREFIX + replacedName).equals(Theme.selectedId(this));
        if (replacedName != null) {
            Theme.deleteCustomTheme(this, replacedName);
        }
        if (originalName != null && !originalName.equals(data.name)) {
            Theme.saveCustomThemeRenaming(this, data, originalName);
        } else {
            Theme.saveCustomTheme(this, data);
        }
        if (apply || replacedWasSelected) {
            Theme.save(this, Theme.CUSTOM_PREFIX + data.name);
        }
        originalName = data.name;
        importedUnsaved = false;
        initialSnapshot = currentSnapshot();
        updateEditorChrome();
        Ui.toast(this, apply ? "Theme applied." : "Theme saved.");
        if (afterSave != null) {
            afterSave.run();
        } else {
            finish();
        }
    }

    private void confirmDelete() {
        if (originalName == null) {
            return;
        }
        String name = originalName;
        Dialogs.confirm(this, theme, "Delete this theme?",
                "“" + name + "” will be removed from this device. Export it first "
                        + "if you want to keep it.",
                "Delete", true, () -> {
                    Theme.deleteCustomTheme(this, name);
                    importedUnsaved = false;
                    initialSnapshot = currentSnapshot();
                    Ui.toast(this, "Theme deleted.");
                    launchLibrary();
                });
    }

    private void updateEditorChrome() {
        if (editorTitle != null) {
            editorTitle.setText(originalName == null
                    ? "New custom theme" : "Edit custom theme");
        }
        if (deleteButton != null) {
            deleteButton.setVisibility(originalName == null ? View.GONE : View.VISIBLE);
            deleteButton.setContentDescription(originalName == null ? "Delete theme"
                    : "Delete theme " + originalName);
        }
    }

    // ------------------------------------------------------ import/export

    private String exportFilename() {
        String base = nameField.getText().toString().trim()
                .replaceAll("[^A-Za-z0-9._-]", "-");
        if (base.isEmpty() || base.matches("[._-]+")) {
            base = "theme";
        }
        if (!base.toLowerCase(Locale.ROOT).endsWith(".json")) {
            base += ".json";
        }
        return base;
    }

    private void launchExport() {
        String error = validationError(false);
        if (error != null) {
            Ui.toast(this, error);
            return;
        }
        if (isDirty()) {
            Dialogs.confirm(this, theme, "Export current unsaved colours?",
                    "The exported JSON will contain the colours currently in this editor, "
                            + "not a saved custom theme.",
                    "Export", false, this::launchExportPicker);
        } else {
            launchExportPicker();
        }
    }

    private void launchExportPicker() {
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("application/json");
        intent.putExtra(Intent.EXTRA_TITLE, exportFilename());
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
        if (requestCode == REQUEST_EXPORT) {
            exportTheme(uri);
        } else if (requestCode == REQUEST_IMPORT) {
            importTheme(uri);
        }
    }

    private void exportTheme(Uri uri) {
        String error = validationError(false);
        if (error != null) {
            Ui.toast(this, error);
            return;
        }
        MobileLogic.ThemeData themeData = currentData(true);
        if (themeData == null) {
            Ui.toast(this, "Name the theme and fix any invalid hex colours first.");
            return;
        }
        showWorking();
        ioExecutor.execute(() -> {
            Exception failure = null;
            try (OutputStream out = getContentResolver().openOutputStream(uri, "wt")) {
                if (out == null) {
                    throw new IOException("Could not open the chosen file.");
                }
                out.write(MobileLogic.themeToJson(themeData)
                        .getBytes(StandardCharsets.UTF_8));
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
                    Ui.toast(this, "Theme exported as JSON.");
                } else {
                    Ui.toastError(this, "Could not export theme: ", result);
                }
            });
        });
    }

    private MobileLogic.ThemeData readTheme(Uri uri) throws Exception {
        String json;
        try (InputStream in = getContentResolver().openInputStream(uri);
             ByteArrayOutputStream buffer = new ByteArrayOutputStream()) {
            if (in == null) {
                throw new IOException("Could not open the file.");
            }
            byte[] chunk = new byte[8192];
            int total = 0;
            int read;
            while ((read = in.read(chunk)) >= 0) {
                if (read == 0) {
                    continue;
                }
                total += read;
                if (total > MAX_IMPORT_BYTES) {
                    throw new IOException("Theme JSON must be 1 MB or smaller.");
                }
                buffer.write(chunk, 0, read);
            }
            json = buffer.toString(StandardCharsets.UTF_8.name());
        }
        MobileLogic.ThemeData imported = MobileLogic.themeFromJson(json);
        if (imported == null) {
            throw new IOException("That file is not a Scholara theme JSON "
                    + "(name, is_dark and all 18 colours are required).");
        }
        return imported;
    }

    private void importTheme(Uri uri) {
        showWorking();
        ioExecutor.execute(() -> {
            MobileLogic.ThemeData imported = null;
            Exception failure = null;
            try {
                imported = readTheme(uri);
            } catch (Exception e) {
                failure = e;
            }
            MobileLogic.ThemeData result = imported;
            Exception error = failure;
            mainHandler.post(() -> {
                dismissWorking();
                if (activityGone()) {
                    return;
                }
                if (error != null) {
                    Ui.toastError(this, "Could not import theme: ", error);
                    return;
                }
                if (isDirty()) {
                    Dialogs.confirm(ThemeEditorActivity.this, theme,
                            "Replace current theme edits?",
                            "The imported theme will replace the unsaved colours in this editor. "
                                    + "Review it before saving.",
                            "Import", true, () -> applyImport(result));
                } else {
                    applyImport(result);
                }
            });
        });
    }

    private void applyImport(MobileLogic.ThemeData imported) {
        originalName = null;
        importedUnsaved = true;
        fill(imported);
        nameField.setText(imported.name);
        // An imported-but-unsaved theme is dirty relative to no saved original.
        initialSnapshot = "";
        refreshToggle();
        refreshPreview();
        updateEditorChrome();
        Ui.toast(this, "Theme imported — review it, then Save.");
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

    // ------------------------------------------------------- dirty/nav

    private void discardEdits() {
        MobileLogic.ThemeData restored = null;
        if (originalName != null) {
            for (MobileLogic.ThemeData candidate : Theme.customThemes(this)) {
                if (candidate.name.equals(originalName)) {
                    restored = candidate;
                    break;
                }
            }
        }
        importedUnsaved = false;
        if (restored != null) {
            fill(restored);
        } else {
            originalName = null;
            fill(theme.data);
            nameField.setText("");
        }
        initialSnapshot = currentSnapshot();
        refreshToggle();
        refreshPreview();
        updateEditorChrome();
    }

    private void withDirtyCheck(Runnable action) {
        if (!isDirty()) {
            action.run();
            return;
        }
        LinearLayout content = Ui.panelColumn(this);
        content.addView(Ui.text(this, "Discard unsaved theme edits?", 19, theme.text, true));
        content.addView(Ui.text(this,
                "Your theme name and colours have changes that have not been saved.",
                14, theme.textMuted, false), Ui.stacked(this, 8));
        Ui.FlowLayout buttons = new Ui.FlowLayout(this);
        content.addView(buttons, Ui.stacked(this, 16));
        Dialog dialog = Ui.showPanel(this, theme, content);
        buttons.addView(Ui.button(this, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(this, theme, "Save", true, false, v -> {
            dialog.dismiss();
            save(false, action);
        }));
        buttons.addView(Ui.destructiveButton(this, theme, "Discard", v -> {
            discardEdits();
            dialog.dismiss();
            action.run();
        }));
    }

    private void launchLibrary() {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        intent.putExtra("screen", "library");
        intent.putExtra("query", "");
        startActivity(intent);
    }

    private void goLibrary() {
        withDirtyCheck(this::launchLibrary);
    }

    private void launchMain(String screen, String query) {
        Intent intent = new Intent(this, MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        if (screen != null) {
            intent.putExtra("screen", screen);
        }
        if (query != null) {
            intent.putExtra("query", query);
        }
        startActivity(intent);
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
        withDirtyCheck(() -> Dialogs.showPalette(this, theme, this));
    }

    @Override
    public void onAdd() {
        withDirtyCheck(() -> Dialogs.showAdd(this, theme, this));
    }

    @Override
    public void onImport() {
        withDirtyCheck(() -> Dialogs.showImport(this, theme, this));
    }

    @Override
    public void onSync() {
        withDirtyCheck(() -> Dialogs.showSync(this, theme));
    }

    @Override
    public void onSettings() {
        openSettings();
    }

    @Override
    public void onBackup() {
        showBackup();
    }

    @Override
    public void onSearch() {
        withDirtyCheck(() -> launchMain(null, ""));
    }

    @Override
    public void onLibrary() {
        goLibrary();
    }

    @Override
    public void onQueue() {
        withDirtyCheck(() -> launchMain("queue", null));
    }

    @Override
    public void openItem(String id) {
        withDirtyCheck(() -> {
            Store.setSelectedId(this, id);
            Intent intent = new Intent(this, DetailActivity.class);
            intent.putExtra("itemId", id);
            startActivity(intent);
        });
    }

    private void launchSettings(String focus) {
        Intent intent = new Intent(this, SettingsActivity.class);
        if (focus != null) {
            intent.putExtra("focus", focus);
        }
        startActivity(intent);
    }

    @Override
    public void openSettings() {
        withDirtyCheck(() -> launchSettings(null));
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
        withDirtyCheck(() -> {
            Intent intent = new Intent(this, MainActivity.class);
            intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP);
            intent.putExtra("action", "import");
            startActivity(intent);
        });
    }

    @Override
    public void showBackup() {
        withDirtyCheck(() -> launchSettings("backup"));
    }

    @Override
    public void showThemeEditor(String themeName) {
        withDirtyCheck(() -> {
            Intent intent = new Intent(this, ThemeEditorActivity.class);
            if (themeName != null) {
                intent.putExtra("themeName", themeName);
            }
            startActivity(intent);
        });
    }
}
