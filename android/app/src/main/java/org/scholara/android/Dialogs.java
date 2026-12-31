package org.scholara.android;

import android.app.Activity;
import android.app.Dialog;
import android.content.Intent;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.Locale;
import java.util.regex.Pattern;

/**
 * The dialogs every screen shares: add-by-identifier, manual add,
 * import, sync, the ⌘K command palette and confirmations. Wording
 * matches the desktop; actions the read-only phone core cannot do
 * yet say so instead of faking success.
 */
public final class Dialogs {

    private Dialogs() {
    }

    /** What a dialog can ask its host screen to do afterwards. */
    public interface Host {
        String dbPath();

        void openItem(String id);

        void openSettings();

        /** A paper was added by hand on this device. */
        void manualAdded(String id);

        /** The theme changed; rebuild in the new colours. */
        void themeChanged();
    }

    public interface EditCallback {
        void onSave(JSONObject fields);
    }

    // ------------------------------------------------- add by identifier

    private static final Pattern DOI = Pattern.compile("(?i)^10\\.\\d{4,9}/\\S+$");
    private static final Pattern ARXIV_NEW =
            Pattern.compile("(?i)^(arxiv:)?\\d{4}\\.\\d{4,5}(v\\d+)?$");
    private static final Pattern ARXIV_OLD =
            Pattern.compile("(?i)^(arxiv:)?[a-z-]+(\\.[a-z]{2})?/\\d{7}(v\\d+)?$");
    private static final Pattern PMID = Pattern.compile("(?i)^(pmid:)?\\d{1,9}$");

    /** The identifier kind, or {@code null} when nothing recognises it. */
    static String identifierKind(String raw) {
        String value = raw.trim()
                .replaceFirst("(?i)^https?://(dx\\.)?doi\\.org/", "")
                .replaceFirst("(?i)^doi:\\s*", "");
        if (DOI.matcher(value).matches()) {
            return "DOI";
        }
        if (ARXIV_NEW.matcher(value).matches() || ARXIV_OLD.matcher(value).matches()) {
            return "arXiv ID";
        }
        if (isIsbn(value)) {
            return "ISBN";
        }
        if (PMID.matcher(value).matches()) {
            return "PMID";
        }
        return null;
    }

    private static boolean isIsbn(String raw) {
        String digits = raw.replaceAll("(?i)^isbn:?\\s*", "").replaceAll("[-\\s]", "");
        if (digits.matches("\\d{13}")) {
            int sum = 0;
            for (int i = 0; i < 13; i++) {
                int d = digits.charAt(i) - '0';
                sum += (i % 2 == 0) ? d : d * 3;
            }
            return sum % 10 == 0;
        }
        if (digits.matches("\\d{9}[\\dXx]")) {
            int sum = 0;
            for (int i = 0; i < 10; i++) {
                char c = digits.charAt(i);
                int d = (c == 'X' || c == 'x') ? 10 : c - '0';
                sum += d * (10 - i);
            }
            return sum % 11 == 0;
        }
        return false;
    }

    public static void showAdd(Activity activity, Theme theme, Host host) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, "Add by identifier", 18, theme.text, true));
        TextView body = Ui.text(activity,
                "Paste a DOI, arXiv ID, ISBN or PMID. Scholara fetches metadata "
                        + "and a legal open-access PDF when one exists.",
                14, theme.textMuted, false);
        column.addView(body, Ui.stacked(activity, 8));

        EditText field = Ui.input(activity, theme, "10.0000/example.alpha", false);
        field.setTypeface(android.graphics.Typeface.MONOSPACE);
        field.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                | android.text.InputType.TYPE_TEXT_VARIATION_URI
                | android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        column.addView(field, Ui.stacked(activity, 14));

        TextView error = Ui.text(activity, "", 13, theme.accent, false);
        error.setVisibility(View.GONE);
        column.addView(error, Ui.stacked(activity, 8));

        LinearLayout buttons = new LinearLayout(activity);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setGravity(Gravity.END);
        column.addView(buttons, Ui.stacked(activity, 16));

        Dialog dialog = Ui.showPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        TextView add = Ui.button(activity, theme, "Add", true, false, v -> {
            String value = field.getText().toString().trim();
            String kind = identifierKind(value);
            if (kind == null) {
                error.setText("That does not look like a DOI, arXiv ID, ISBN or PMID. "
                        + "Check it and try again, or add the paper manually.");
                error.setVisibility(View.VISIBLE);
                return;
            }
            dialog.dismiss();
            showFetchUnavailable(activity, theme, host, kind, value);
        });
        buttons.addView(add, Ui.wrap(activity, 8, 0));

        TextView manual = Ui.text(activity, "Add manually instead", 14, theme.accent, false);
        manual.setClickable(true);
        manual.setPadding(0, Ui.dp(activity, 16), 0, 0);
        manual.setOnClickListener(v -> {
            dialog.dismiss();
            showManualAdd(activity, theme, host);
        });
        column.addView(manual);
    }

    /**
     * Honest stop: the identifier is recognised, but fetching needs
     * the network metadata core, which the Android alpha does not
     * bundle. Nothing is added and nothing pretends otherwise.
     */
    private static void showFetchUnavailable(Activity activity, Theme theme, Host host,
                                             String kind, String value) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, "Recognised a " + kind, 18, theme.text, true));
        TextView body = Ui.text(activity,
                value + "\n\nFetching metadata for it needs the Scholara core and "
                        + "network access, which this Android alpha does not bundle "
                        + "yet — so nothing was added. The desktop app can fetch it; "
                        + "on this phone you can add the paper manually instead.",
                14, theme.textMuted, false);
        column.addView(body, Ui.stacked(activity, 8));
        LinearLayout buttons = new LinearLayout(activity);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setGravity(Gravity.END);
        column.addView(buttons, Ui.stacked(activity, 16));
        Dialog dialog = Ui.showPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Close", v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, "Add manually", true, false, v -> {
            dialog.dismiss();
            showManualAdd(activity, theme, host);
        }), Ui.wrap(activity, 8, 0));
    }

    // ------------------------------------------------------ manual add

    private static final String[] MANUAL_TYPES = {
            "journal-article", "conference-paper", "book", "preprint",
            "thesis", "report", "web-page"};

    public static void showManualAdd(Activity activity, Theme theme, Host host) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, "Add manually", 18, theme.text, true));
        TextView note = Ui.text(activity,
                "Saved on this device only until phone sync lands.",
                13, theme.textMuted, false);
        column.addView(note, Ui.stacked(activity, 6));

        EditText title = Ui.input(activity, theme, "Title *", false);
        EditText authors = Ui.input(activity, theme, "Authors — Family, Given; …", false);
        EditText year = Ui.input(activity, theme, "Year", false);
        year.setInputType(android.text.InputType.TYPE_CLASS_NUMBER);
        EditText venue = Ui.input(activity, theme, "Journal / venue / publisher", false);
        EditText doi = Ui.input(activity, theme, "DOI (optional)", false);
        EditText tags = Ui.input(activity, theme, "Tags, comma separated", false);
        column.addView(title, Ui.stacked(activity, 12));
        column.addView(authors, Ui.stacked(activity, 8));
        column.addView(year, Ui.stacked(activity, 8));
        column.addView(venue, Ui.stacked(activity, 8));
        column.addView(doi, Ui.stacked(activity, 8));
        column.addView(tags, Ui.stacked(activity, 8));

        final int[] typeIndex = {0};
        TextView type = Ui.button(activity, theme,
                "Type: " + MANUAL_TYPES[0], v -> {
                    typeIndex[0] = (typeIndex[0] + 1) % MANUAL_TYPES.length;
                    ((TextView) v).setText("Type: " + MANUAL_TYPES[typeIndex[0]]);
                });
        type.setGravity(Gravity.START);
        column.addView(type, Ui.stacked(activity, 10));

        TextView error = Ui.text(activity, "", 13, theme.accent, false);
        error.setVisibility(View.GONE);
        column.addView(error, Ui.stacked(activity, 8));

        LinearLayout buttons = new LinearLayout(activity);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setGravity(Gravity.END);
        column.addView(buttons, Ui.stacked(activity, 14));

        ScrollView scroll = new ScrollView(activity);
        scroll.addView(column);
        Dialog dialog = Ui.showPanel(activity, theme, scroll);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, "Add paper", true, false, v -> {
            String titleText = title.getText().toString().trim();
            if (titleText.isEmpty()) {
                error.setText("A title is required.");
                error.setVisibility(View.VISIBLE);
                return;
            }
            JSONObject item = manualRecord(
                    titleText,
                    authors.getText().toString().trim(),
                    year.getText().toString().trim(),
                    venue.getText().toString().trim(),
                    doi.getText().toString().trim(),
                    tags.getText().toString().trim(),
                    MANUAL_TYPES[typeIndex[0]]);
            String id = Store.addManualItem(activity, item);
            dialog.dismiss();
            Ui.toast(activity, "Added to this device's library.");
            host.manualAdded(id);
        }), Ui.wrap(activity, 8, 0));
    }

    /** Build the stored record for a manually added paper. */
    static JSONObject manualRecord(String title, String authors, String yearText,
                                   String venue, String doi, String tagsText, String type) {
        JSONObject item = new JSONObject();
        try {
            item.put("title", title);
            item.put("creators", authors);
            item.put("creator_list", parseCreators(authors));
            Integer year = parseYear(yearText);
            item.put("year", year == null ? JSONObject.NULL : year);
            item.put("date", year == null ? "" : String.valueOf(year));
            item.put("container_title", venue);
            item.put("doi", doi);
            item.put("url", "");
            item.put("abstract_text", "");
            item.put("item_type", type.replace('-', '_'));
            item.put("tags", parseTags(tagsText));
            item.put("collections", new JSONArray());
            item.put("is_favorite", false);
            item.put("reading_status", "unread");
            item.put("priority", 0);
            item.put("deleted", false);
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        return item;
    }

    /** "Family, Given; Family, Given" → creator objects. */
    public static JSONArray parseCreators(String authors) {
        JSONArray creators = new JSONArray();
        if (authors == null || authors.trim().isEmpty()) {
            return creators;
        }
        for (String part : authors.split(";")) {
            String name = part.trim();
            if (name.isEmpty()) {
                continue;
            }
            String family = name;
            String given = "";
            int comma = name.indexOf(',');
            if (comma >= 0) {
                family = name.substring(0, comma).trim();
                given = name.substring(comma + 1).trim();
            } else {
                int space = name.lastIndexOf(' ');
                if (space > 0) {
                    given = name.substring(0, space).trim();
                    family = name.substring(space + 1).trim();
                }
            }
            JSONObject creator = new JSONObject();
            try {
                creator.put("given_name", given);
                creator.put("family_name", family);
                creator.put("role", "author");
            } catch (JSONException ignored) {
                // Plain strings cannot fail to serialise.
            }
            creators.put(creator);
        }
        return creators;
    }

    public static JSONArray parseTags(String tagsText) {
        JSONArray tags = new JSONArray();
        if (tagsText == null) {
            return tags;
        }
        for (String part : tagsText.split(",")) {
            String tag = part.trim().replaceFirst("^#", "");
            if (!tag.isEmpty()) {
                tags.put(tag);
            }
        }
        return tags;
    }

    public static Integer parseYear(String yearText) {
        if (yearText == null || yearText.trim().isEmpty()) {
            return null;
        }
        try {
            int year = Integer.parseInt(yearText.trim());
            return (year > 0 && year < 10000) ? year : null;
        } catch (NumberFormatException e) {
            return null;
        }
    }

    // ------------------------------------------------------------ edit

    /**
     * Edit metadata. {@code current} carries title/creators/year/
     * container_title/doi/tags; the callback receives the same shape.
     */
    public static void showEdit(Activity activity, Theme theme, JSONObject current,
                                EditCallback callback) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, "Edit paper", 18, theme.text, true));
        TextView note = Ui.text(activity,
                "Edits are kept on this device until phone sync lands.",
                13, theme.textMuted, false);
        column.addView(note, Ui.stacked(activity, 6));

        EditText title = Ui.input(activity, theme, "Title *", false);
        title.setText(Ui.str(current, "title"));
        EditText authors = Ui.input(activity, theme, "Authors — Family, Given; …", false);
        authors.setText(Ui.str(current, "creators"));
        EditText year = Ui.input(activity, theme, "Year", false);
        year.setInputType(android.text.InputType.TYPE_CLASS_NUMBER);
        if (!current.isNull("year")) {
            year.setText(String.valueOf(current.optInt("year")));
        }
        EditText venue = Ui.input(activity, theme, "Journal / venue / publisher", false);
        venue.setText(Ui.str(current, "container_title"));
        EditText doi = Ui.input(activity, theme, "DOI", false);
        doi.setText(Ui.str(current, "doi"));
        EditText tags = Ui.input(activity, theme, "Tags, comma separated", false);
        JSONArray currentTags = Ui.array(current, "tags");
        StringBuilder tagText = new StringBuilder();
        for (int i = 0; i < currentTags.length(); i++) {
            if (i > 0) {
                tagText.append(", ");
            }
            tagText.append(currentTags.optString(i));
        }
        tags.setText(tagText.toString());
        column.addView(title, Ui.stacked(activity, 12));
        column.addView(authors, Ui.stacked(activity, 8));
        column.addView(year, Ui.stacked(activity, 8));
        column.addView(venue, Ui.stacked(activity, 8));
        column.addView(doi, Ui.stacked(activity, 8));
        column.addView(tags, Ui.stacked(activity, 8));

        LinearLayout buttons = new LinearLayout(activity);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setGravity(Gravity.END);
        column.addView(buttons, Ui.stacked(activity, 14));

        ScrollView scroll = new ScrollView(activity);
        scroll.addView(column);
        Dialog dialog = Ui.showPanel(activity, theme, scroll);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, "Save", true, false, v -> {
            if (title.getText().toString().trim().isEmpty()) {
                Ui.toast(activity, "A title is required.");
                return;
            }
            JSONObject fields = new JSONObject();
            try {
                fields.put("title", title.getText().toString().trim());
                fields.put("creators", authors.getText().toString().trim());
                fields.put("creator_list",
                        parseCreators(authors.getText().toString().trim()));
                Integer parsedYear = parseYear(year.getText().toString());
                fields.put("year", parsedYear == null ? JSONObject.NULL : parsedYear);
                fields.put("container_title", venue.getText().toString().trim());
                fields.put("doi", doi.getText().toString().trim());
                fields.put("tags", parseTags(tags.getText().toString()));
            } catch (JSONException ignored) {
                // Plain values cannot fail to serialise.
            }
            dialog.dismiss();
            callback.onSave(fields);
        }), Ui.wrap(activity, 8, 0));
    }

    // ---------------------------------------------------- import / sync

    public static void showImport(Activity activity, Theme theme) {
        info(activity, theme, "Import",
                "On desktop, Scholara imports BibLaTeX, BibTeX, RIS, CSL-JSON, "
                        + "CSV and Zotero libraries.\n\n"
                        + "This Android alpha is a read-only viewer over its bundled "
                        + "example library, so importing is not available here yet — "
                        + "nothing was imported. Import on desktop; phone sync will "
                        + "bring the library here when it lands.");
    }

    public static void showSync(Activity activity, Theme theme) {
        info(activity, theme, "Sync",
                "Desktop Scholara syncs a group library through a shared "
                        + "operation log over file, folder, Git, WebDAV or S3 "
                        + "transports — no account, the group is the shared "
                        + "location.\n\n"
                        + "This Android alpha cannot join a group or sync yet: it "
                        + "shows its bundled example library read-only, and "
                        + "changes you make here stay on this device. Open Sync "
                        + "on desktop to set a group up.");
    }

    public static void info(Activity activity, Theme theme, String title, String body) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, title, 18, theme.text, true));
        column.addView(Ui.text(activity, body, 14, theme.textMuted, false),
                Ui.stacked(activity, 8));
        LinearLayout buttons = new LinearLayout(activity);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setGravity(Gravity.END);
        column.addView(buttons, Ui.stacked(activity, 16));
        Dialog dialog = Ui.showPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Close", v -> dialog.dismiss()));
    }

    public static void confirm(Activity activity, Theme theme, String title, String body,
                               String confirmLabel, Runnable onConfirm) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, title, 18, theme.text, true));
        column.addView(Ui.text(activity, body, 14, theme.textMuted, false),
                Ui.stacked(activity, 8));
        LinearLayout buttons = new LinearLayout(activity);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setGravity(Gravity.END);
        column.addView(buttons, Ui.stacked(activity, 16));
        Dialog dialog = Ui.showPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, confirmLabel, true, false, v -> {
            dialog.dismiss();
            onConfirm.run();
        }), Ui.wrap(activity, 8, 0));
    }

    // --------------------------------------------------- command palette

    /**
     * The ⌘K palette: passages the query hits inside papers (their
     * abstracts on the phone — labelled as such), then the commands.
     */
    public static void showPalette(Activity activity, Theme theme, Host host) {
        LinearLayout column = Ui.panelColumn(activity);
        EditText field = Ui.input(activity, theme, "Search papers or type a command…", false);
        column.addView(field);

        LinearLayout results = new LinearLayout(activity);
        results.setOrientation(LinearLayout.VERTICAL);
        ScrollView scroll = new ScrollView(activity);
        scroll.addView(results);
        LinearLayout.LayoutParams scrollParams = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                Ui.dp(activity, 380));
        scrollParams.topMargin = Ui.dp(activity, 12);
        column.addView(scroll, scrollParams);

        Dialog dialog = Ui.showPanel(activity, theme, column);
        Handler handler = new Handler(Looper.getMainLooper());
        Runnable[] pending = new Runnable[1];

        Runnable render = () -> renderPalette(activity, theme, host, dialog, results,
                field.getText().toString().trim());
        render.run();
        field.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {
            }

            @Override
            public void onTextChanged(CharSequence s, int start, int before, int count) {
                if (pending[0] != null) {
                    handler.removeCallbacks(pending[0]);
                }
                pending[0] = render;
                handler.postDelayed(render, 180);
            }

            @Override
            public void afterTextChanged(Editable s) {
            }
        });
        field.requestFocus();
    }

    private static void renderPalette(Activity activity, Theme theme, Host host, Dialog dialog,
                                      LinearLayout results, String query) {
        results.removeAllViews();
        String lower = query.toLowerCase(Locale.ROOT);

        if (!query.isEmpty()) {
            JSONArray passages = new JSONArray();
            try {
                String json = new Library().nativePaletteSearch(host.dbPath(), query);
                JSONObject parsed = new JSONObject(json);
                if (!parsed.has("error")) {
                    passages = Ui.array(parsed, "passages");
                }
            } catch (Exception ignored) {
                // No passages is an honest empty section.
            }
            if (passages.length() > 0) {
                results.addView(Ui.sectionLabel(activity, theme, "IN PDFs"));
                for (int i = 0; i < passages.length(); i++) {
                    JSONObject passage = passages.optJSONObject(i);
                    if (passage == null) {
                        continue;
                    }
                    String id = passage.optString("id");
                    LinearLayout card = new LinearLayout(activity);
                    card.setOrientation(LinearLayout.VERTICAL);
                    card.setBackground(Ui.rounded(activity, theme.cardBg, theme.border, 8));
                    card.setPadding(Ui.dp(activity, 12), Ui.dp(activity, 10),
                            Ui.dp(activity, 12), Ui.dp(activity, 10));
                    card.addView(Ui.text(activity,
                            passage.optString("title") + " · "
                                    + passage.optString("source", "Abstract"),
                            14, theme.text, true));
                    TextView snippet = Ui.text(activity, passage.optString("snippet"),
                            13, theme.textMuted, false);
                    card.addView(snippet, Ui.stacked(activity, 3));
                    card.setClickable(true);
                    card.setOnClickListener(v -> {
                        dialog.dismiss();
                        host.openItem(id);
                    });
                    results.addView(card, Ui.stacked(activity, 8));
                }
            }
        }

        TextView commandsLabel = Ui.sectionLabel(activity, theme, "COMMANDS");
        results.addView(commandsLabel, Ui.stacked(activity, query.isEmpty() ? 0 : 16));
        String[][] commands = {
                {"Add by identifier…", "add"},
                {"Add manually…", "manual"},
                {"Import…", "import"},
                {"Sync now", "sync"},
                {"Settings", "settings"},
                {"Theme: Midnight", "midnight"},
                {"Theme: Parchment", "parchment"},
                {"Theme: Ink", "ink"},
        };
        boolean anyCommand = false;
        for (String[] command : commands) {
            if (!lower.isEmpty() && !command[0].toLowerCase(Locale.ROOT).contains(lower)) {
                continue;
            }
            anyCommand = true;
            String action = command[1];
            TextView row = Ui.text(activity, command[0], 15, theme.textMuted, false);
            row.setPadding(Ui.dp(activity, 12), Ui.dp(activity, 11),
                    Ui.dp(activity, 12), Ui.dp(activity, 11));
            row.setClickable(true);
            row.setOnClickListener(v -> {
                dialog.dismiss();
                switch (action) {
                    case "add":
                        showAdd(activity, theme, host);
                        break;
                    case "manual":
                        showManualAdd(activity, theme, host);
                        break;
                    case "import":
                        showImport(activity, theme);
                        break;
                    case "sync":
                        showSync(activity, theme);
                        break;
                    case "settings":
                        host.openSettings();
                        break;
                    default:
                        Theme.save(activity, action);
                        host.themeChanged();
                        break;
                }
            });
            results.addView(row, Ui.stacked(activity, 2));
        }
        if (!anyCommand && query.isEmpty()) {
            results.addView(Ui.text(activity, "No commands.", 14, theme.textFaint, false),
                    Ui.stacked(activity, 8));
        }
    }

    /** Open a web page in the browser (updates); honest toast if none. */
    public static void openUrl(Activity activity, String url) {
        try {
            activity.startActivity(new Intent(Intent.ACTION_VIEW,
                    android.net.Uri.parse(url)));
        } catch (Exception e) {
            Ui.toast(activity, "No browser found to open " + url);
        }
    }
}
