package org.scholara.android;

import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Color;

import org.json.JSONArray;
import org.json.JSONException;

import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;

/**
 * Colour schemes: the three desktop palettes (Midnight / Parchment /
 * Ink, copied from {@code crates/scholara-ui/src/theme.rs}) plus
 * user-made custom themes. Android and iOS share the same roles and
 * the same custom-theme JSON interchange shape
 * ({@code {"name":...,"is_dark":bool,"colors":{"app_bg":"#0A1018",...}}}),
 * so a theme exported on one phone imports on the other.
 *
 * <p>The chosen scheme and the custom themes are per-device
 * preferences (SharedPreferences), like {@code settings.json} on
 * desktop — they travel in backups, but they are not library data.
 */
public final class Theme {

    /** Shown in the drawer footer and Settings; generated from the APK version. */
    public static final String VERSION = BuildConfig.VERSION_NAME;

    private static final String PREFS = "scholara";
    private static final String KEY_THEME = "theme";
    private static final String KEY_CUSTOM = "custom_themes";
    /** Selected-id prefix for a custom theme: {@code custom:<name>}. */
    public static final String CUSTOM_PREFIX = "custom:";

    public final String name;
    public final String label;
    public final String subtitle;
    public final boolean isDark;
    public final boolean isCustom;
    public final MobileLogic.ThemeData data;

    public final int appBg;
    public final int panelBg;
    public final int barBg;
    public final int cardBg;
    public final int cardActiveBg;
    public final int border;
    public final int text;
    public final int textMuted;
    public final int textFaint;
    public final int accent;
    public final int tagBg;
    public final int tagText;
    public final int buttonBg;
    public final int buttonHoverBg;
    public final int codeBg;
    public final int logoStroke;
    public final int logoBadgeBg;
    public final int onAccent;

    private Theme(String name, String label, String subtitle, boolean isCustom,
                  MobileLogic.ThemeData data) {
        this.name = name;
        this.label = label;
        this.subtitle = subtitle;
        this.isCustom = isCustom;
        this.data = data;
        this.isDark = data.isDark;
        this.appBg = color(data, "app_bg");
        this.panelBg = color(data, "panel_bg");
        this.barBg = color(data, "bar_bg");
        this.cardBg = color(data, "card_bg");
        this.cardActiveBg = color(data, "card_active_bg");
        this.border = color(data, "border");
        this.text = color(data, "text");
        this.textMuted = color(data, "text_muted");
        this.textFaint = color(data, "text_faint");
        this.accent = color(data, "accent");
        this.tagBg = color(data, "tag_bg");
        this.tagText = color(data, "tag_text");
        this.buttonBg = color(data, "button_bg");
        this.buttonHoverBg = color(data, "button_hover_bg");
        this.codeBg = color(data, "code_bg");
        this.logoStroke = color(data, "logo_stroke");
        this.logoBadgeBg = color(data, "logo_badge_bg");
        this.onAccent = color(data, "on_accent");
    }

    private static int color(MobileLogic.ThemeData data, String role) {
        String hex = MobileLogic.normaliseHex(data.colors.get(role));
        return Color.parseColor(hex == null ? "#000000" : hex);
    }

    private static MobileLogic.ThemeData data(String name, boolean isDark,
                                              String... hexes) {
        MobileLogic.ThemeData data = new MobileLogic.ThemeData();
        data.name = name;
        data.isDark = isDark;
        for (int i = 0; i < MobileLogic.THEME_ROLES.length; i++) {
            data.colors.put(MobileLogic.THEME_ROLES[i], hexes[i]);
        }
        return data;
    }

    public static Theme midnight() {
        return new Theme("midnight", "Midnight",
                "Blue-slate dark theme · matches the app mockup", false,
                data("Midnight", true,
                        "#0A1018", "#0E1622", "#0B131E", "#141D2B", "#1E2C42",
                        "#1D2A3D", "#E6EDF7", "#8397B0", "#5D708A", "#38BDF8",
                        "#153043", "#7DD3FC", "#1A2637", "#24344A", "#0B1220",
                        "#F2E4D4", "#16293B", "#06121C"));
    }

    public static Theme parchment() {
        return new Theme("parchment", "Parchment",
                "Warm paper light theme · the logo in ink", false,
                data("Parchment", false,
                        "#F7EEE2", "#F2E4D4", "#ECDCC6", "#FBF5EC", "#E8D3B4",
                        "#DCC6A5", "#2B2118", "#6B5A49", "#947F68", "#9A6333",
                        "#EADCC4", "#7A4F28", "#ECDFCA", "#E1CDB0", "#F8F1E6",
                        "#1F2937", "#EADCC4", "#FDF8F2"));
    }

    public static Theme ink() {
        return new Theme("ink", "Ink",
                "Warm dark theme · the logo in cream, gold accent", false,
                data("Ink", true,
                        "#14110E", "#1B1713", "#181410", "#231E19", "#352C23",
                        "#342C23", "#F2E4D4", "#B9A58C", "#8A7862", "#D9A441",
                        "#3A2F1C", "#E8C789", "#2A231C", "#3A3026", "#0F0D0B",
                        "#F2E4D4", "#2C241C", "#241A08"));
    }

    /** The builtins, in the order the picker shows them. */
    public static Theme[] builtins() {
        return new Theme[]{midnight(), parchment(), ink()};
    }

    public static Theme fromData(MobileLogic.ThemeData data) {
        return new Theme(CUSTOM_PREFIX + data.name, data.name,
                "Custom theme", true, data);
    }

    /** Stable identity of the name, dark flag, and every colour role. */
    public String paletteHash() {
        StringBuilder canonical = new StringBuilder();
        canonical.append(data.name == null ? "" : data.name)
                .append('\n').append(data.isDark ? '1' : '0');
        for (String role : MobileLogic.THEME_ROLES) {
            canonical.append('\n').append(role).append('=')
                    .append(data.colors.get(role));
        }
        try {
            byte[] digest = java.security.MessageDigest.getInstance("SHA-256")
                    .digest(canonical.toString().getBytes(StandardCharsets.UTF_8));
            StringBuilder hash = new StringBuilder();
            for (byte b : digest) {
                hash.append(String.format(java.util.Locale.ROOT, "%02x", b));
            }
            return hash.toString();
        } catch (java.security.NoSuchAlgorithmException e) {
            throw new IllegalStateException("SHA-256 is unavailable", e);
        }
    }

    public static boolean isBuiltinName(String name) {
        if (name == null) {
            return false;
        }
        String trimmed = name.trim();
        return "Midnight".equalsIgnoreCase(trimmed)
                || "Parchment".equalsIgnoreCase(trimmed)
                || "Ink".equalsIgnoreCase(trimmed);
    }

    // ------------------------------------------------------- storage

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    /** Every saved custom theme (invalid stored entries are skipped). */
    public static List<MobileLogic.ThemeData> customThemes(Context context) {
        List<MobileLogic.ThemeData> themes = new ArrayList<>();
        String raw = prefs(context).getString(KEY_CUSTOM, "");
        if (raw == null || raw.isEmpty()) {
            return themes;
        }
        try {
            JSONArray array = new JSONArray(raw);
            for (int i = 0; i < array.length(); i++) {
                MobileLogic.ThemeData theme =
                        MobileLogic.themeFromJson(array.optString(i));
                if (theme != null) {
                    themes.add(theme);
                }
            }
        } catch (JSONException ignored) {
            // A corrupt preference must not crash the picker.
        }
        return themes;
    }

    /** Case-insensitive overwrite check; stored theme keys remain exact names. */
    public static boolean customThemeExists(Context context, String name) {
        if (name == null) {
            return false;
        }
        for (MobileLogic.ThemeData existing : customThemes(context)) {
            if (existing.name != null && existing.name.equalsIgnoreCase(name)) {
                return true;
            }
        }
        return false;
    }

    private static void saveCustomThemes(Context context,
                                         List<MobileLogic.ThemeData> themes) {
        JSONArray array = new JSONArray();
        for (MobileLogic.ThemeData theme : themes) {
            array.put(MobileLogic.themeToJson(theme));
        }
        prefs(context).edit().putString(KEY_CUSTOM, array.toString()).apply();
    }

    /** Insert or replace (by exact name) one custom theme. */
    public static void saveCustomTheme(Context context, MobileLogic.ThemeData theme) {
        if (theme == null || theme.name == null || theme.name.trim().isEmpty()) {
            return;
        }
        List<MobileLogic.ThemeData> themes = customThemes(context);
        themes.removeIf(existing -> theme.name.equals(existing.name));
        themes.add(theme);
        saveCustomThemes(context, themes);
    }

    /** Save a rename without deleting the active selection through midnight. */
    public static void saveCustomThemeRenaming(Context context,
                                               MobileLogic.ThemeData theme,
                                               String oldName) {
        if (theme == null || theme.name == null || theme.name.trim().isEmpty()) {
            return;
        }
        boolean renamed = oldName != null && !oldName.equals(theme.name);
        if (renamed) {
            List<MobileLogic.ThemeData> themes = customThemes(context);
            themes.removeIf(existing -> oldName.equals(existing.name));
            saveCustomThemes(context, themes);
        }
        saveCustomTheme(context, theme);
        if (renamed && (CUSTOM_PREFIX + oldName).equals(selectedId(context))) {
            save(context, CUSTOM_PREFIX + theme.name);
        }
    }

    public static void deleteCustomTheme(Context context, String name) {
        if (name == null) {
            return;
        }
        List<MobileLogic.ThemeData> themes = customThemes(context);
        themes.removeIf(existing -> name.equals(existing.name));
        saveCustomThemes(context, themes);
        if ((CUSTOM_PREFIX + name).equals(selectedId(context))) {
            save(context, "midnight");
        }
    }

    public static String selectedId(Context context) {
        return prefs(context).getString(KEY_THEME, "midnight");
    }

    public static void save(Context context, String name) {
        prefs(context).edit().putString(KEY_THEME, name).apply();
    }

    /** The active theme; falls back to Midnight if the custom one is gone. */
    public static Theme load(Context context) {
        String selected = selectedId(context);
        if (selected != null && selected.startsWith(CUSTOM_PREFIX)) {
            String name = selected.substring(CUSTOM_PREFIX.length());
            for (MobileLogic.ThemeData theme : customThemes(context)) {
                if (theme.name.equals(name)) {
                    return fromData(theme);
                }
            }
            return midnight();
        }
        if ("parchment".equals(selected)) {
            return parchment();
        }
        if ("ink".equals(selected)) {
            return ink();
        }
        return midnight();
    }
}
