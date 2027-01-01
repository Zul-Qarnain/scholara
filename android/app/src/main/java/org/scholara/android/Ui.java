package org.scholara.android;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PorterDuff;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.Locale;

/**
 * Programmatic building blocks shared by every screen — mobile v3:
 * hamburger + logo + one-line ellipsised title + icon actions +
 * overflow on top, Library/Search/＋/Queue/Settings bottom navigation,
 * edge-swipe drawer. Identical layout, labels and tokens on iOS.
 * Touch targets are at least 48dp; safe areas come from WindowInsets,
 * never hardcoded heights.
 */
public final class Ui {

    private static int latestBottomInsetPx;

    private Ui() {
    }

    /** What the shared bars can ask their host screen to do. */
    public interface TopBarHost {
        /** Hamburger (or logo) tapped: toggle the drawer / go back. */
        void onLogo();

        void onPalette();

        void onAdd();

        void onImport();

        void onSync();

        void onSettings();

        /** Backup (overflow menu / bottom nav routes through Settings). */
        void onBackup();

        /** Search action: focus/show the library search field. */
        void onSearch();

        /** Bottom-nav Library tab. */
        void onLibrary();

        /** Bottom-nav Queue tab. */
        void onQueue();
    }

    public static int dp(Context context, float value) {
        return Math.round(value * context.getResources().getDisplayMetrics().density);
    }

    /** Latest bottom system-bar or IME inset, in physical pixels. */
    public static int bottomInsetPx() {
        return latestBottomInsetPx;
    }

    /** Current window width in dp (responsive breakpoints). */
    public static int widthDp(Context context) {
        return Math.round(context.getResources().getDisplayMetrics().widthPixels
                / context.getResources().getDisplayMetrics().density);
    }

    public static GradientDrawable rounded(Context context, int bg, int stroke,
                                           float radiusDp) {
        GradientDrawable drawable = new GradientDrawable();
        drawable.setShape(GradientDrawable.RECTANGLE);
        drawable.setColor(bg);
        drawable.setCornerRadius(dp(context, radiusDp));
        if (stroke != 0) {
            drawable.setStroke(Math.max(1, dp(context, 1)), stroke);
        }
        return drawable;
    }

    public static TextView text(Context context, String value, float sizeSp, int color,
                                boolean bold) {
        TextView view = new TextView(context);
        view.setText(value);
        view.setTextSize(sizeSp);
        view.setTextColor(color);
        view.setIncludeFontPadding(true);
        if (bold) {
            view.setTypeface(Typeface.DEFAULT_BOLD);
        }
        return view;
    }

    /** Single line, ellipsised — titles/meta never wrap or clip mid-word. */
    public static TextView oneLine(TextView view, int maxLines) {
        view.setMaxLines(maxLines);
        view.setEllipsize(TextUtils.TruncateAt.END);
        return view;
    }

    /** Small caps section label (LIBRARY, ABSTRACT, APPEARANCE…). */
    public static TextView sectionLabel(Context context, Theme theme, String value) {
        TextView view = text(context, value, 11, theme.textFaint, true);
        view.setLetterSpacing(0.08f);
        return view;
    }

    /**
     * A button: neutral surface, accent when {@code primary}, active-card
     * when {@code selected}. At least 48dp tall (touch target rule).
     */
    public static TextView button(Context context, Theme theme, String label,
                                  boolean primary, boolean selected,
                                  View.OnClickListener onClick) {
        TextView view = text(context, label, 14,
                primary ? theme.onAccent : theme.text, primary);
        int bg = primary ? theme.accent
                : (selected ? theme.cardActiveBg : theme.buttonBg);
        view.setBackground(rounded(context, bg,
                selected && !primary ? theme.accent : 0, 8));
        view.setGravity(Gravity.CENTER);
        view.setIncludeFontPadding(true);
        view.setMinHeight(dp(context, 48));
        view.setPadding(dp(context, 14), dp(context, 8),
                dp(context, 14), dp(context, 8));
        view.setClickable(true);
        view.setFocusable(true);
        if (onClick != null) {
            view.setOnClickListener(onClick);
        }
        return view;
    }

    public static TextView button(Context context, Theme theme, String label,
                                  View.OnClickListener onClick) {
        return button(context, theme, label, false, false, onClick);
    }

    /** A high-contrast red action for irreversible or destructive work. */
    public static TextView destructiveButton(Context context, Theme theme,
                                             String label,
                                             View.OnClickListener onClick) {
        TextView view = button(context, theme, label, false, false, onClick);
        view.setBackground(rounded(context, 0xFFB3261E, 0, 8));
        view.setTextColor(0xFFFFFFFF);
        return view;
    }

    /** Expose selection to accessibility services without changing the layout. */
    public static void markSelected(View view, boolean selected, String stateText) {
        view.setSelected(selected);
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            view.setStateDescription(stateText);
        }
    }

    /** A throwable message that is always safe to show to a user. */
    public static String errorMessage(Throwable throwable) {
        String message = throwable == null ? null : throwable.getMessage();
        if (message == null || message.trim().isEmpty()
                || "null".equalsIgnoreCase(message.trim())) {
            return "unknown error";
        }
        return message;
    }

    public static void toastError(Context context, String prefix,
                                  Throwable throwable) {
        toast(context, (prefix == null ? "" : prefix) + errorMessage(throwable));
    }

    /**
     * A sort chip: at least 48dp tall with the same 14dp
     * horizontal padding and 13sp label, selected one outlined in
     * accent. Wrapping height keeps large font scales unclipped.
     */
    public static TextView sortChip(Context context, Theme theme, String label,
                                    boolean selected,
                                    View.OnClickListener onClick) {
        TextView view = text(context, label, 13, theme.text, selected);
        view.setIncludeFontPadding(true);
        view.setGravity(Gravity.CENTER);
        view.setSingleLine(true);
        view.setBackground(rounded(context,
                selected ? theme.cardActiveBg : theme.buttonBg,
                selected ? theme.accent : 0, 8));
        view.setPadding(dp(context, 14), dp(context, 4),
                dp(context, 14), dp(context, 4));
        view.setMinHeight(dp(context, 48));
        view.setClickable(true);
        view.setFocusable(true);
        view.setOnClickListener(onClick);
        return view;
    }

    /** Drawer surface: panel colour, 16dp radius on the free edge only. */
    public static GradientDrawable drawerBackground(Context context, Theme theme) {
        GradientDrawable drawable = new GradientDrawable();
        drawable.setShape(GradientDrawable.RECTANGLE);
        drawable.setColor(theme.panelBg);
        float radius = dp(context, 16);
        drawable.setCornerRadii(new float[]{
                0, 0, radius, radius, radius, radius, 0, 0});
        return drawable;
    }

    /**
     * A 48dp icon button (☰, ＋, ⌕, ⋮, ✕…): every glyph is the same
     * 24sp in the same 48dp square, font padding off, so a row of
     * them sits on one optical baseline (identical on iOS).
     */
    public static TextView iconButton(Context context, Theme theme, String glyph,
                                      String description,
                                      View.OnClickListener onClick) {
        TextView view = text(context, glyph, 24, theme.text, false);
        view.setIncludeFontPadding(false);
        view.setGravity(Gravity.CENTER);
        view.setMinWidth(dp(context, 48));
        view.setMinHeight(dp(context, 48));
        view.setContentDescription(description);
        view.setClickable(true);
        view.setFocusable(true);
        if (onClick != null) {
            view.setOnClickListener(onClick);
        }
        return view;
    }

    /** A compact, single-line tag pill: {@code #methods}. */
    public static TextView tagPill(Context context, Theme theme, String tag,
                                   View.OnClickListener onClick) {
        TextView view = oneLine(text(context, "#" + tag, 13, theme.tagText, false), 1);
        view.setBackground(rounded(context, theme.tagBg, 0, 999));
        view.setGravity(Gravity.CENTER);
        view.setMinHeight(dp(context, 36));
        view.setPadding(dp(context, 14), dp(context, 6),
                dp(context, 14), dp(context, 6));
        if (onClick != null) {
            view.setClickable(true);
            view.setOnClickListener(onClick);
        }
        return view;
    }

    /** A styled single- or multi-line input. */
    public static EditText input(Context context, Theme theme, String hint,
                                 boolean multiLine) {
        EditText view = new EditText(context);
        view.setHint(hint);
        view.setHintTextColor(theme.textFaint);
        view.setTextColor(theme.text);
        view.setTextSize(15);
        view.setIncludeFontPadding(true);
        view.setBackground(rounded(context, theme.codeBg, theme.border, 8));
        view.setMinHeight(dp(context, 48));
        view.setPadding(dp(context, 12), dp(context, 10),
                dp(context, 12), dp(context, 10));
        if (multiLine) {
            view.setInputType(InputType.TYPE_CLASS_TEXT
                    | InputType.TYPE_TEXT_FLAG_MULTI_LINE
                    | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
            view.setGravity(Gravity.TOP | Gravity.START);
            view.setMinLines(3);
        } else {
            view.setInputType(InputType.TYPE_CLASS_TEXT
                    | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
            view.setSingleLine(true);
        }
        return view;
    }

    /**
     * The S mark on its badge. The artwork is tinted with the theme's
     * logo stroke (cream on Midnight/Ink, ink on Parchment) so it is
     * visible in every theme, custom ones included.
     */
    public static FrameLayout logoBadge(Activity activity, Theme theme, float sizeDp,
                                        View.OnClickListener onClick) {
        FrameLayout touchFrame = new FrameLayout(activity);
        touchFrame.setMinimumWidth(dp(activity, 48));
        touchFrame.setMinimumHeight(dp(activity, 48));
        touchFrame.setContentDescription("Scholara");
        FrameLayout badge = new FrameLayout(activity);
        badge.setBackground(rounded(activity, theme.logoBadgeBg, theme.border, 9));
        ImageView logo = new ImageView(activity);
        logo.setImageResource(R.drawable.scholara_logo);
        logo.setColorFilter(theme.logoStroke, PorterDuff.Mode.SRC_IN);
        logo.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        int pad = dp(activity, sizeDp * 0.14f);
        logo.setPadding(pad, pad, pad, pad);
        badge.addView(logo, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        touchFrame.addView(badge, new FrameLayout.LayoutParams(
                dp(activity, sizeDp), dp(activity, sizeDp), Gravity.CENTER));
        if (onClick != null) {
            touchFrame.setClickable(true);
            touchFrame.setFocusable(true);
            touchFrame.setOnClickListener(onClick);
        }
        return touchFrame;
    }

    /**
     * The update mark: a download arrow into a tray, drawn with the
     * same 2-unit stroke as the desktop Lucide-style icon set (no
     * emoji, no font glyph), in an accent-tinted badge. Used by the
     * Settings update row and the update-available dialog; iOS draws
     * the identical mark.
     */
    public static FrameLayout downloadBadge(Context context, Theme theme,
                                            float sizeDp) {
        FrameLayout badge = new FrameLayout(context);
        badge.setBackground(rounded(context, theme.tagBg, 0, 10));
        badge.setContentDescription("Automatic updates");
        View icon = new View(context) {
            @Override
            protected void onDraw(Canvas canvas) {
                super.onDraw(canvas);
                float side = Math.min(getWidth(), getHeight());
                float inset = side * 0.24f;
                canvas.translate(inset, inset);
                float u = (side - 2 * inset) / 24f;
                Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
                paint.setColor(theme.accent);
                paint.setStyle(Paint.Style.STROKE);
                paint.setStrokeWidth(2f * u);
                paint.setStrokeCap(Paint.Cap.ROUND);
                paint.setStrokeJoin(Paint.Join.ROUND);
                Path path = new Path();
                // Tray: M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4
                path.moveTo(21 * u, 15 * u);
                path.lineTo(21 * u, 19 * u);
                path.quadTo(21 * u, 21 * u, 19 * u, 21 * u);
                path.lineTo(5 * u, 21 * u);
                path.quadTo(3 * u, 21 * u, 3 * u, 19 * u);
                path.lineTo(3 * u, 15 * u);
                // Arrow head: 7 10 -> 12 15 -> 17 10; shaft 12 3 -> 12 15
                path.moveTo(7 * u, 10 * u);
                path.lineTo(12 * u, 15 * u);
                path.lineTo(17 * u, 10 * u);
                path.moveTo(12 * u, 15 * u);
                path.lineTo(12 * u, 3 * u);
                canvas.drawPath(path, paint);
            }
        };
        badge.addView(icon, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT));
        return badge;
    }

    /**
     * The v3 top bar: ☰ (48dp) + logo + "Scholara" (one line,
     * ellipsised, min 72dp, never wraps) + ＋ / ⌕ / ⋮ icon actions.
     * Below 360dp the search icon collapses into the overflow, keeping
     * ＋ and ⋮. Overflow holds Import / Sync / Backup / Settings and
     * the command palette. No version subtitle in the bar.
     */
    public static LinearLayout topBar(Activity activity, Theme theme, TopBarHost host) {
        LinearLayout bar = new LinearLayout(activity);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setBackgroundColor(theme.barBg);
        bar.setPadding(dp(activity, 4), dp(activity, 4),
                dp(activity, 4), dp(activity, 4));
        bar.setMinimumHeight(dp(activity, 56));
        bar.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT));

        bar.addView(iconButton(activity, theme, "☰", "Open navigation drawer",
                v -> host.onLogo()));
        FrameLayout badge = logoBadge(activity, theme, 36, v -> host.onLogo());
        LinearLayout.LayoutParams badgeParams = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT);
        badgeParams.leftMargin = dp(activity, 2);
        bar.addView(badge, badgeParams);

        TextView title = oneLine(text(activity, "Scholara", 19, theme.text, true), 1);
        title.setMinWidth(dp(activity, 72));
        title.setPadding(dp(activity, 10), 0, dp(activity, 6), 0);
        bar.addView(title, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        bar.addView(iconButton(activity, theme, "＋", "Add paper",
                v -> host.onAdd()));
        if (widthDp(activity) >= 360) {
            bar.addView(iconButton(activity, theme, "⌕", "Search",
                    v -> host.onSearch()));
        }
        bar.addView(iconButton(activity, theme, "⋮", "More actions",
                v -> showOverflow(activity, theme, host)));
        return bar;
    }

    /** Overflow menu: Import / Sync / Backup / Settings / palette. */
    public static void showOverflow(Activity activity, Theme theme, TopBarHost host) {
        LinearLayout column = panelColumn(activity);
        column.addView(text(activity, "Scholara", 17, theme.text, true));
        java.util.List<String[]> rows = new java.util.ArrayList<>();
        rows.add(new String[]{"⌘  Command palette", "palette"});
        if (widthDp(activity) < 360) {
            rows.add(new String[]{"⌕  Search", "search"});
        }
        rows.add(new String[]{"⇩  Import BibTeX / RIS", "import"});
        rows.add(new String[]{"⇄  Sync (not available yet)", "sync"});
        rows.add(new String[]{"⛁  Backup", "backup"});
        rows.add(new String[]{"⚙  Settings", "settings"});
        Dialog dialog = showPanel(activity, theme, column);
        for (String[] row : rows) {
            String action = row[1];
            TextView view = text(activity, row[0], 16, theme.text, false);
            view.setMinHeight(dp(activity, 52));
            view.setGravity(Gravity.CENTER_VERTICAL);
            view.setPadding(dp(activity, 8), 0, dp(activity, 8), 0);
            view.setClickable(true);
            view.setOnClickListener(v -> {
                dialog.dismiss();
                switch (action) {
                    case "palette":
                        host.onPalette();
                        break;
                    case "import":
                        host.onImport();
                        break;
                    case "search":
                        host.onSearch();
                        break;
                    case "sync":
                        host.onSync();
                        break;
                    case "backup":
                        host.onBackup();
                        break;
                    default:
                        host.onSettings();
                        break;
                }
            });
            column.addView(view, stacked(activity, 2));
        }
    }

    /**
     * Bottom navigation: Library / Search / centre ＋ Add (48dp accent
     * circle) / Queue / Settings. Height 64dp plus the gesture-bar
     * inset, which {@link #applyWindow} adds as window padding.
     * {@code active} is library/search/queue/settings or "".
     */
    public static LinearLayout bottomNav(Activity activity, Theme theme,
                                         TopBarHost host, String active) {
        LinearLayout nav = new LinearLayout(activity);
        nav.setOrientation(LinearLayout.HORIZONTAL);
        nav.setGravity(Gravity.CENTER_VERTICAL);
        nav.setBackgroundColor(theme.barBg);
        nav.setMinimumHeight(dp(activity, 64));
        nav.setPadding(dp(activity, 4), dp(activity, 4),
                dp(activity, 4), dp(activity, 4));
        nav.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT));

        nav.addView(navItem(activity, theme, "▤", "Library",
                "library".equals(active), v -> host.onLibrary()),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        nav.addView(navItem(activity, theme, "⌕", "Search",
                "search".equals(active), v -> host.onSearch()),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        TextView add = text(activity, "＋", 28, theme.onAccent, true);
        add.setIncludeFontPadding(false);
        add.setGravity(Gravity.CENTER);
        add.setBackground(rounded(activity, theme.accent, 0, 999));
        add.setContentDescription("Add paper");
        add.setClickable(true);
        add.setFocusable(true);
        add.setOnClickListener(v -> host.onAdd());
        LinearLayout addCell = new LinearLayout(activity);
        addCell.setGravity(Gravity.CENTER);
        addCell.setMinimumHeight(dp(activity, 56));
        addCell.addView(add, new LinearLayout.LayoutParams(
                dp(activity, 52), dp(activity, 52)));
        nav.addView(addCell, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        nav.addView(navItem(activity, theme, "☰", "Queue",
                "queue".equals(active), v -> host.onQueue()),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        nav.addView(navItem(activity, theme, "⚙", "Settings",
                "settings".equals(active), v -> host.onSettings()),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        return nav;
    }

    /**
     * One bottom-nav tab: wrap-content glyph and label in a cell with
     * a 56dp minimum so large font scales do not clip descenders. The
     * selected tab gets a filled pill and an explicit selected state.
     */
    private static LinearLayout navItem(Activity activity, Theme theme, String glyph,
                                        String label, boolean active,
                                        View.OnClickListener onClick) {
        LinearLayout item = new LinearLayout(activity);
        item.setOrientation(LinearLayout.VERTICAL);
        item.setGravity(Gravity.CENTER);
        item.setMinimumHeight(dp(activity, 56));
        if (active) {
            item.setBackground(rounded(activity, theme.cardActiveBg, 0, 12));
        }
        int color = active ? theme.accent : theme.textMuted;
        TextView icon = oneLine(text(activity, glyph, 24, color, active), 1);
        icon.setIncludeFontPadding(true);
        icon.setGravity(Gravity.CENTER);
        icon.setMinHeight(dp(activity, 28));
        item.addView(icon, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT));
        TextView caption = oneLine(text(activity, label, 12, color, active), 1);
        caption.setIncludeFontPadding(true);
        caption.setGravity(Gravity.CENTER);
        caption.setMinHeight(dp(activity, 16));
        item.addView(caption, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT));
        String description = "Library".equals(label) ? "Library (home)" : label;
        item.setContentDescription(active ? description + " (selected)" : description);
        markSelected(item, active, active ? "selected" : "not selected");
        item.setClickable(true);
        item.setFocusable(true);
        item.setOnClickListener(onClick);
        return item;
    }

    /** Receives the current system-bar insets (px) on every change. */
    public interface InsetListener {
        void onInsets(int left, int top, int right, int bottom);
    }

    /**
     * Edge-to-edge with the theme's bar colour behind the status and
     * navigation bars — never the default black window background
     * (the alpha.9 bug: decor padding exposed the unpainted window
     * in both themes). Call after setContentView, on every Activity
     * and again when the theme changes.
     *
     * <p>{@code padTarget} is the shell that must stay inside the
     * safe area; its parent paints {@code theme.barBg} so the inset
     * strips match the top/bottom bars exactly. {@code listener}
     * (nullable) receives the same insets for full-height overlays
     * such as the drawer, which paints edge-to-edge itself and pads
     * only its content. Status/navigation icon lightness follows
     * the theme (dark icons on Parchment, light on Midnight/Ink).
     */
    @SuppressWarnings("deprecation")
    public static void applyWindow(Activity activity, Theme theme,
                                   View padTarget, InsetListener listener) {
        Window window = activity.getWindow();
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false);
        } else {
            // Pre-30 decor fitting would otherwise pad the shell twice.
            int edgeFlags = View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_STABLE;
            window.getDecorView().setSystemUiVisibility(
                    window.getDecorView().getSystemUiVisibility() | edgeFlags);
        }
        if (android.os.Build.VERSION.SDK_INT >= 28) {
            WindowManager.LayoutParams attributes = window.getAttributes();
            attributes.layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            window.setAttributes(attributes);
        }
        android.graphics.drawable.ColorDrawable barColour =
                new android.graphics.drawable.ColorDrawable(theme.barBg);
        window.setBackgroundDrawable(barColour);
        window.getDecorView().setBackgroundColor(theme.barBg);
        window.setStatusBarColor(theme.barBg);
        window.setNavigationBarColor(theme.barBg);
        if (android.os.Build.VERSION.SDK_INT >= 29) {
            window.setStatusBarContrastEnforced(false);
            window.setNavigationBarContrastEnforced(false);
        }
        boolean lightBars = !theme.isDark;
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            android.view.WindowInsetsController controller =
                    window.getDecorView().getWindowInsetsController();
            if (controller != null) {
                int appearance = lightBars
                        ? android.view.WindowInsetsController
                                .APPEARANCE_LIGHT_STATUS_BARS
                                | android.view.WindowInsetsController
                                        .APPEARANCE_LIGHT_NAVIGATION_BARS
                        : 0;
                controller.setSystemBarsAppearance(appearance,
                        android.view.WindowInsetsController
                                .APPEARANCE_LIGHT_STATUS_BARS
                                | android.view.WindowInsetsController
                                        .APPEARANCE_LIGHT_NAVIGATION_BARS);
            }
        }
        int flags = window.getDecorView().getSystemUiVisibility();
        if (lightBars) {
            flags |= View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
            flags |= View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
        } else {
            flags &= ~View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
            flags &= ~View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
        }
        window.getDecorView().setSystemUiVisibility(flags);
        window.getDecorView().setOnApplyWindowInsetsListener((view, insets) -> {
            int top = insets.getSystemWindowInsetTop();
            int bottom = insets.getSystemWindowInsetBottom();
            int left = insets.getSystemWindowInsetLeft();
            int right = insets.getSystemWindowInsetRight();
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets bars = insets.getInsets(
                        WindowInsets.Type.systemBars()
                                | WindowInsets.Type.displayCutout());
                top = Math.max(top, bars.top);
                bottom = Math.max(bottom, bars.bottom);
                left = Math.max(left, bars.left);
                right = Math.max(right, bars.right);
                android.graphics.Insets ime =
                        insets.getInsets(WindowInsets.Type.ime());
                bottom = Math.max(bottom, ime.bottom);
            }
            // On older APIs systemWindowInsetBottom already includes IME.
            latestBottomInsetPx = bottom;
            if (padTarget != null) {
                padTarget.setPadding(left, top, right, bottom);
            }
            if (listener != null) {
                listener.onInsets(left, top, right, bottom);
            }
            return insets;
        });
        window.getDecorView().requestApplyInsets();
    }

    /**
     * A root layout that reports a left-edge swipe (drawer affordance)
     * without stealing ordinary scrolling: the gesture must start
     * within 24dp of the left edge and travel mostly horizontally.
     */
    public static final class EdgeSwipeLayout extends FrameLayout {
        private Runnable onEdgeSwipe;
        private Runnable onSwipeClose;
        private boolean drawerOpen;
        private float downX;
        private float downY;
        private boolean tracking;
        private boolean trackingClose;

        public EdgeSwipeLayout(Context context) {
            super(context);
        }

        public void setOnEdgeSwipe(Runnable onEdgeSwipe) {
            this.onEdgeSwipe = onEdgeSwipe;
        }

        public void setOnSwipeClose(Runnable onSwipeClose) {
            this.onSwipeClose = onSwipeClose;
        }

        public void setDrawerOpen(boolean drawerOpen) {
            this.drawerOpen = drawerOpen;
            tracking = false;
        }

        @Override
        public boolean onInterceptTouchEvent(MotionEvent event) {
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    downX = event.getX();
                    downY = event.getY();
                    trackingClose = drawerOpen;
                    tracking = drawerOpen
                            ? onSwipeClose != null
                            : downX <= dp(getContext(), 24);
                    break;
                case MotionEvent.ACTION_MOVE:
                    if (tracking) {
                        float dx = event.getX() - downX;
                        float dy = Math.abs(event.getY() - downY);
                        if (trackingClose) {
                            if (dx < -dp(getContext(), 56) && -dx > dy * 1.5f
                                    && onSwipeClose != null) {
                                tracking = false;
                                onSwipeClose.run();
                                return true;
                            }
                        } else if (dx > dp(getContext(), 56) && dx > dy * 1.5f) {
                            tracking = false;
                            if (onEdgeSwipe != null) {
                                onEdgeSwipe.run();
                            }
                            return true;
                        }
                    }
                    break;
                default:
                    tracking = false;
                    break;
            }
            return super.onInterceptTouchEvent(event);
        }
    }

    /**
     * Undo snackbar: a bar above the bottom navigation with an Undo
     * action, auto-dismissing after 5 seconds. Added to {@code root}
     * (a FrameLayout) by the host.
     */
    public static void showUndoSnackbar(Activity activity, Theme theme,
                                        FrameLayout root, String message,
                                        Runnable onUndo) {
        LinearLayout bar = new LinearLayout(activity);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setBackground(rounded(activity, theme.cardActiveBg, theme.border, 10));
        bar.setPadding(dp(activity, 16), dp(activity, 6),
                dp(activity, 8), dp(activity, 6));
        TextView label = text(activity, message, 14, theme.text, false);
        bar.addView(label, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        TextView undo = text(activity, "Undo", 15, theme.accent, true);
        undo.setMinHeight(dp(activity, 48));
        undo.setGravity(Gravity.CENTER);
        undo.setPadding(dp(activity, 14), 0, dp(activity, 14), 0);
        undo.setClickable(true);
        bar.addView(undo);

        FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM);
        params.leftMargin = dp(activity, 14);
        params.rightMargin = dp(activity, 14);
        params.bottomMargin = dp(activity, 78) + bottomInsetPx();
        root.addView(bar, params);

        Handler handler = new Handler(Looper.getMainLooper());
        Runnable dismiss = () -> root.removeView(bar);
        undo.setOnClickListener(v -> {
            handler.removeCallbacks(dismiss);
            root.removeView(bar);
            onUndo.run();
        });
        handler.postDelayed(dismiss, 5000);
    }

    /** Centred panel dialog in the theme colours. */
    public static Dialog showPanel(Activity activity, Theme theme, View content) {
        Dialog dialog = new Dialog(activity);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        dialog.setContentView(content);
        Window window = dialog.getWindow();
        if (window != null) {
            window.setBackgroundDrawable(rounded(activity, theme.panelBg, theme.border, 14));
            window.setSoftInputMode(
                    WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
            int width = (int) (activity.getResources().getDisplayMetrics().widthPixels * 0.92f);
            window.setLayout(Math.min(width, dp(activity, 560)),
                    ViewGroup.LayoutParams.WRAP_CONTENT);
        }
        dialog.show();
        return dialog;
    }

    /** Dialog content column with the standard padding. */
    public static LinearLayout panelColumn(Activity activity) {
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(dp(activity, 18), dp(activity, 18),
                dp(activity, 18), dp(activity, 18));
        return column;
    }

    public static void toast(Context context, String message) {
        Toast.makeText(context, message, Toast.LENGTH_LONG).show();
    }

    /** Margins helper for stacked views. */
    public static LinearLayout.LayoutParams stacked(Context context, int topDp) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.topMargin = dp(context, topDp);
        return params;
    }

    public static LinearLayout.LayoutParams wrap(Context context, int leftDp, int topDp) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.leftMargin = dp(context, leftDp);
        params.topMargin = dp(context, topDp);
        return params;
    }

    // ------------------------------------------------------------ JSON

    /** String field, "" when missing/null (org.json returns "null" otherwise). */
    public static String str(JSONObject obj, String name) {
        if (obj == null || obj.isNull(name)) {
            return "";
        }
        return obj.optString(name, "");
    }

    public static JSONArray array(JSONObject obj, String name) {
        JSONArray array = obj == null ? null : obj.optJSONArray(name);
        return array == null ? new JSONArray() : array;
    }

    /** {@code journal_article} → {@code journal-article}, as the cards show. */
    public static String typeLabel(String itemType) {
        if (itemType == null || itemType.isEmpty()) {
            return "";
        }
        String type = itemType.startsWith("other:")
                ? itemType.substring("other:".length()) : itemType;
        return type.replace('_', '-').toLowerCase(Locale.ROOT);
    }

    /** {@code unread} → {@code Unread}. */
    public static String capitalise(String value) {
        if (value == null || value.isEmpty()) {
            return "";
        }
        return value.substring(0, 1).toUpperCase(Locale.ROOT) + value.substring(1);
    }

    /** Join the non-empty parts with {@code sep}. */
    public static String join(String sep, String... parts) {
        StringBuilder out = new StringBuilder();
        for (String part : parts) {
            if (part != null && !part.isEmpty()) {
                if (out.length() > 0) {
                    out.append(sep);
                }
                out.append(part);
            }
        }
        return out.toString();
    }

    /**
     * A simple wrapping row for tag pills. Children keep their own
     * size; rows break when the next child would overflow.
     */
    public static final class FlowLayout extends ViewGroup {
        private final int spacing;

        public FlowLayout(Context context) {
            super(context);
            spacing = dp(context, 6);
        }

        @Override
        protected void onMeasure(int widthSpec, int heightSpec) {
            int maxWidth = MeasureSpec.getSize(widthSpec)
                    - getPaddingLeft() - getPaddingRight();
            int x = 0;
            int y = 0;
            int rowHeight = 0;
            for (int i = 0; i < getChildCount(); i++) {
                View child = getChildAt(i);
                if (child.getVisibility() == GONE) {
                    continue;
                }
                measureChild(child, widthSpec, heightSpec);
                int childWidth = child.getMeasuredWidth();
                int childHeight = child.getMeasuredHeight();
                if (x > 0 && x + childWidth > maxWidth) {
                    x = 0;
                    y += rowHeight + spacing;
                    rowHeight = 0;
                }
                x += childWidth + spacing;
                rowHeight = Math.max(rowHeight, childHeight);
            }
            int height = y + rowHeight + getPaddingTop() + getPaddingBottom();
            setMeasuredDimension(MeasureSpec.getSize(widthSpec),
                    resolveSize(height, heightSpec));
        }

        @Override
        protected void onLayout(boolean changed, int left, int top, int right,
                                int bottom) {
            int maxWidth = right - left - getPaddingLeft() - getPaddingRight();
            int x = getPaddingLeft();
            int y = getPaddingTop();
            int rowHeight = 0;
            for (int i = 0; i < getChildCount(); i++) {
                View child = getChildAt(i);
                if (child.getVisibility() == GONE) {
                    continue;
                }
                int childWidth = child.getMeasuredWidth();
                int childHeight = child.getMeasuredHeight();
                if (x > getPaddingLeft() && x - getPaddingLeft() + childWidth > maxWidth) {
                    x = getPaddingLeft();
                    y += rowHeight + spacing;
                    rowHeight = 0;
                }
                child.layout(x, y, x + childWidth, y + childHeight);
                x += childWidth + spacing;
                rowHeight = Math.max(rowHeight, childHeight);
            }
        }
    }
}
