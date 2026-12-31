package org.scholara.android;

import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Color;

/**
 * The three desktop colour schemes, copied exactly from
 * {@code crates/scholara-ui/src/theme.rs} (the source of truth — see
 * {@code docs/MOBILE_UI.md}). Android and iOS show the same palettes
 * as the desktop; the chosen scheme is a per-device preference, like
 * {@code settings.json} on desktop.
 */
public final class Theme {

    /** Shown in the top bar and Settings; keep in step with the APK version. */
    public static final String VERSION = "0.1.0-alpha.8";

    private static final String PREFS = "scholara";
    private static final String KEY_THEME = "theme";

    public final String name;      // stable id: midnight / parchment / ink
    public final String label;     // Midnight / Parchment / Ink
    public final String subtitle;  // the desktop one-liner
    public final boolean isDark;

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

    private Theme(String name, String label, String subtitle, boolean isDark,
                  String appBg, String panelBg, String barBg, String cardBg,
                  String cardActiveBg, String border, String text, String textMuted,
                  String textFaint, String accent, String tagBg, String tagText,
                  String buttonBg, String buttonHoverBg, String codeBg,
                  String logoStroke, String logoBadgeBg, String onAccent) {
        this.name = name;
        this.label = label;
        this.subtitle = subtitle;
        this.isDark = isDark;
        this.appBg = Color.parseColor(appBg);
        this.panelBg = Color.parseColor(panelBg);
        this.barBg = Color.parseColor(barBg);
        this.cardBg = Color.parseColor(cardBg);
        this.cardActiveBg = Color.parseColor(cardActiveBg);
        this.border = Color.parseColor(border);
        this.text = Color.parseColor(text);
        this.textMuted = Color.parseColor(textMuted);
        this.textFaint = Color.parseColor(textFaint);
        this.accent = Color.parseColor(accent);
        this.tagBg = Color.parseColor(tagBg);
        this.tagText = Color.parseColor(tagText);
        this.buttonBg = Color.parseColor(buttonBg);
        this.buttonHoverBg = Color.parseColor(buttonHoverBg);
        this.codeBg = Color.parseColor(codeBg);
        this.logoStroke = Color.parseColor(logoStroke);
        this.logoBadgeBg = Color.parseColor(logoBadgeBg);
        this.onAccent = Color.parseColor(onAccent);
    }

    public static Theme midnight() {
        return new Theme("midnight", "Midnight",
                "Blue-slate dark theme · matches the app mockup", true,
                "#0A1018", "#0E1622", "#0B131E", "#141D2B", "#1E2C42", "#1D2A3D",
                "#E6EDF7", "#8397B0", "#5D708A", "#38BDF8", "#153043", "#7DD3FC",
                "#1A2637", "#24344A", "#0B1220", "#F2E4D4", "#16293B", "#06121C");
    }

    public static Theme parchment() {
        return new Theme("parchment", "Parchment",
                "Warm paper light theme · the logo in ink", false,
                "#F7EEE2", "#F2E4D4", "#ECDCC6", "#FBF5EC", "#E8D3B4", "#DCC6A5",
                "#2B2118", "#6B5A49", "#947F68", "#9A6333", "#EADCC4", "#7A4F28",
                "#ECDFCA", "#E1CDB0", "#F8F1E6", "#1F2937", "#EADCC4", "#FDF8F2");
    }

    public static Theme ink() {
        return new Theme("ink", "Ink",
                "Warm dark theme · the logo in cream, gold accent", true,
                "#14110E", "#1B1713", "#181410", "#231E19", "#352C23", "#342C23",
                "#F2E4D4", "#B9A58C", "#8A7862", "#D9A441", "#3A2F1C", "#E8C789",
                "#2A231C", "#3A3026", "#0F0D0B", "#F2E4D4", "#2C241C", "#241A08");
    }

    /** Every scheme, in the order the picker shows them. */
    public static Theme[] all() {
        return new Theme[]{midnight(), parchment(), ink()};
    }

    public static Theme byName(String name) {
        if ("parchment".equals(name)) {
            return parchment();
        }
        if ("ink".equals(name)) {
            return ink();
        }
        return midnight();
    }

    public static Theme load(Context context) {
        SharedPreferences prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
        return byName(prefs.getString(KEY_THEME, "midnight"));
    }

    public static void save(Context context, String name) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                .edit().putString(KEY_THEME, name).apply();
    }
}
