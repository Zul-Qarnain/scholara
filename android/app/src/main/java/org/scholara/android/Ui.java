package org.scholara.android;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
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
 * Programmatic building blocks shared by every screen, so Library,
 * Details and Settings are the desktop interface stacked narrow —
 * same labels, same order, same colours (docs/MOBILE_UI.md). No
 * bottom navigation, no FAB, no platform redesign.
 */
public final class Ui {

    private Ui() {
    }

    /** What the shared top bar can ask its host screen to do. */
    public interface TopBarHost {
        void onLogo();

        void onPalette();

        void onAdd();

        void onImport();

        void onSync();

        void onSettings();

        /** Tapping the (non-editable) search row on Details/Settings. */
        void onSearch();
    }

    public static int dp(Context context, float value) {
        return Math.round(value * context.getResources().getDisplayMetrics().density);
    }

    public static GradientDrawable rounded(Context context, int bg, int stroke, float radiusDp) {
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
        if (bold) {
            view.setTypeface(Typeface.DEFAULT_BOLD);
        }
        return view;
    }

    /** Small caps section label (LIBRARY, ABSTRACT, APPEARANCE…). */
    public static TextView sectionLabel(Context context, Theme theme, String value) {
        TextView view = text(context, value, 11, theme.textFaint, true);
        view.setLetterSpacing(0.08f);
        return view;
    }

    /**
     * A desktop-style button: neutral surface, or the accent surface
     * when {@code primary}, or the active-card surface when
     * {@code selected} (sort buttons, reading state).
     */
    public static TextView button(Context context, Theme theme, String label,
                                  boolean primary, boolean selected,
                                  View.OnClickListener onClick) {
        TextView view = text(context, label, 13,
                primary ? theme.onAccent : theme.text, primary);
        int bg = primary ? theme.accent : (selected ? theme.cardActiveBg : theme.buttonBg);
        view.setBackground(rounded(context, bg, selected && !primary ? theme.accent : 0, 7));
        view.setGravity(Gravity.CENTER);
        view.setPadding(dp(context, 12), dp(context, 8), dp(context, 12), dp(context, 8));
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

    /** A tag pill: {@code #methods}. */
    public static TextView tagPill(Context context, Theme theme, String tag,
                                   View.OnClickListener onClick) {
        TextView view = text(context, "#" + tag, 12, theme.tagText, false);
        view.setBackground(rounded(context, theme.tagBg, 0, 999));
        view.setPadding(dp(context, 10), dp(context, 4), dp(context, 10), dp(context, 4));
        if (onClick != null) {
            view.setClickable(true);
            view.setOnClickListener(onClick);
        }
        return view;
    }

    /** A styled single- or multi-line input, like the desktop fields. */
    public static EditText input(Context context, Theme theme, String hint, boolean multiLine) {
        EditText view = new EditText(context);
        view.setHint(hint);
        view.setHintTextColor(theme.textFaint);
        view.setTextColor(theme.text);
        view.setTextSize(14);
        view.setBackground(rounded(context, theme.codeBg, theme.border, 7));
        view.setPadding(dp(context, 12), dp(context, 10), dp(context, 12), dp(context, 10));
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

    /** The cream S mark on its badge, as in the desktop top bar. */
    public static FrameLayout logoBadge(Activity activity, Theme theme, float sizeDp,
                                        View.OnClickListener onClick) {
        FrameLayout badge = new FrameLayout(activity);
        badge.setBackground(rounded(activity, theme.logoBadgeBg, theme.border, 8));
        ImageView logo = new ImageView(activity);
        logo.setImageResource(R.drawable.scholara_logo);
        logo.setContentDescription("Scholara");
        int pad = dp(activity, sizeDp * 0.14f);
        logo.setPadding(pad, pad, pad, pad);
        badge.addView(logo, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        if (onClick != null) {
            badge.setClickable(true);
            badge.setFocusable(true);
            badge.setOnClickListener(onClick);
        }
        return badge;
    }

    /**
     * The shared top bar: logo badge, Scholara + version line, then
     * ⌘K / + Add / Import / Sync / ⚙, with the search field wrapping
     * to a second row (the desktop bar stacked narrow).
     *
     * @param searchView the screen's own search field, or {@code null}
     *                   for a tappable look-alike row (Details/Settings)
     */
    public static LinearLayout topBar(Activity activity, Theme theme, TopBarHost host,
                                      View searchView) {
        LinearLayout bar = new LinearLayout(activity);
        bar.setOrientation(LinearLayout.VERTICAL);
        bar.setBackgroundColor(theme.barBg);
        bar.setPadding(dp(activity, 12), dp(activity, 10), dp(activity, 12), dp(activity, 10));

        LinearLayout row = new LinearLayout(activity);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);

        FrameLayout badge = logoBadge(activity, theme, 38, v -> host.onLogo());
        row.addView(badge, new LinearLayout.LayoutParams(dp(activity, 38), dp(activity, 38)));

        LinearLayout titles = new LinearLayout(activity);
        titles.setOrientation(LinearLayout.VERTICAL);
        titles.setPadding(dp(activity, 9), 0, dp(activity, 6), 0);
        titles.addView(text(activity, "Scholara", 17, theme.text, true));
        TextView version = text(activity,
                "v" + Theme.VERSION + "\nlocal-first · " + theme.label,
                10, theme.textFaint, false);
        version.setSingleLine(false);
        version.setMaxLines(2);
        titles.addView(version);
        row.addView(titles, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        row.addView(topButton(activity, theme, "⌘K", v -> host.onPalette()));
        row.addView(topButton(activity, theme, "+ Add", v -> host.onAdd()));
        row.addView(topButton(activity, theme, "Import", v -> host.onImport()));
        row.addView(topButton(activity, theme, "Sync", v -> host.onSync()));
        row.addView(topButton(activity, theme, "⚙", v -> host.onSettings()));
        bar.addView(row);

        View search = searchView;
        if (search == null) {
            TextView fake = text(activity, "Search all papers, authors, tags...",
                    14, theme.textFaint, false);
            fake.setBackground(rounded(activity, theme.codeBg, theme.border, 7));
            fake.setPadding(dp(activity, 12), dp(activity, 10),
                    dp(activity, 12), dp(activity, 10));
            fake.setClickable(true);
            fake.setOnClickListener(v -> host.onSearch());
            search = fake;
        }
        LinearLayout.LayoutParams searchParams = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        searchParams.topMargin = dp(activity, 10);
        bar.addView(search, searchParams);
        return bar;
    }

    private static TextView topButton(Activity activity, Theme theme, String label,
                                      View.OnClickListener onClick) {
        TextView view = text(activity, label, 12.5f, theme.text, false);
        view.setBackground(rounded(activity, theme.buttonBg, 0, 7));
        view.setGravity(Gravity.CENTER);
        view.setSingleLine(true);
        view.setPadding(dp(activity, 8), dp(activity, 7), dp(activity, 8), dp(activity, 7));
        view.setClickable(true);
        view.setFocusable(true);
        view.setOnClickListener(onClick);
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        params.leftMargin = dp(activity, 5);
        view.setLayoutParams(params);
        return view;
    }

    /** Status/navigation bars in the theme colours. */
    @SuppressWarnings("deprecation")
    public static void applyWindow(Activity activity, Theme theme) {
        Window window = activity.getWindow();
        window.setStatusBarColor(theme.barBg);
        window.setNavigationBarColor(theme.appBg);
        int flags = window.getDecorView().getSystemUiVisibility();
        if (theme.isDark) {
            flags &= ~View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
            flags &= ~View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
        } else {
            flags |= View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
            flags |= View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
        }
        window.getDecorView().setSystemUiVisibility(flags);
        // targetSdk 35 draws edge-to-edge: keep the desktop top bar
        // below the status bar instead of underneath it.
        window.getDecorView().setOnApplyWindowInsetsListener((view, insets) -> {
            view.setPadding(0, insets.getSystemWindowInsetTop(), 0,
                    insets.getSystemWindowInsetBottom());
            return insets;
        });
    }

    /**
     * Show {@code content} as a centred panel dialog in the theme
     * colours (add-by-identifier, palette, confirmations…).
     */
    public static Dialog showPanel(Activity activity, Theme theme, View content) {
        Dialog dialog = new Dialog(activity);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        dialog.setContentView(content);
        Window window = dialog.getWindow();
        if (window != null) {
            window.setBackgroundDrawable(rounded(activity, theme.panelBg, theme.border, 12));
            int width = (int) (activity.getResources().getDisplayMetrics().widthPixels * 0.92f);
            window.setLayout(width, ViewGroup.LayoutParams.WRAP_CONTENT);
        }
        dialog.show();
        return dialog;
    }

    /** Dialog content column with the standard padding. */
    public static LinearLayout panelColumn(Activity activity) {
        LinearLayout column = new LinearLayout(activity);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(dp(activity, 18), dp(activity, 18), dp(activity, 18), dp(activity, 18));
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

    /** {@code journal_article} → {@code journal-article}, as the desktop cards show. */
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
     * A simple wrapping row for tag pills (the desktop sidebar and
     * cards wrap tags the same way). Children keep their own size;
     * rows break when the next child would overflow.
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
        protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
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
