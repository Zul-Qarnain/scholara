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

import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * The dialogs every screen shares: add-by-identifier, manual add,
 * BibTeX/RIS import, sync, the command palette and confirmations.
 * Wording matches iOS exactly. Add-by-identifier really fetches
 * metadata (see {@link Metadata}); group sync still says so instead
 * of faking success. Everything writes to {@link LocalDb}.
 */
public final class Dialogs {

    private Dialogs() {
    }

    /** What a dialog can ask its host screen to do afterwards. */
    public interface Host {
        void openItem(String id);

        void openSettings();

        /** A paper was added on this device; refresh/show it. */
        void manualAdded(String id);

        /** The theme changed; rebuild in the new colours. */
        void themeChanged();

        /** Launch the system file picker for a BibTeX/RIS file. */
        void importFile();

        /** Show backup export/restore (Settings backup section). */
        void showBackup();

        /** Open the custom-theme editor (null name = new theme). */
        void showThemeEditor(String themeName);
    }

    public interface EditCallback {
        void onSave(JSONObject fields);
    }

    // ------------------------------------------------- add by identifier

    public static void showAdd(Activity activity, Theme theme, Host host) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, "Add by identifier", 19, theme.text, true));
        column.addView(Ui.text(activity,
                "Paste a DOI, arXiv ID, ISBN or PMID (a doi.org link "
                        + "works too). Scholara fetches the title, authors "
                        + "and year from Crossref, arXiv, Open Library or "
                        + "PubMed and saves the paper to this device.",
                14, theme.textMuted, false), Ui.stacked(activity, 8));

        EditText field = Ui.input(activity, theme, "10.0000/example.alpha", false);
        field.setTypeface(android.graphics.Typeface.MONOSPACE);
        field.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                | android.text.InputType.TYPE_TEXT_VARIATION_URI
                | android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        column.addView(field, Ui.stacked(activity, 14));

        TextView error = Ui.text(activity, "", 13, theme.accent, false);
        error.setVisibility(View.GONE);
        column.addView(error, Ui.stacked(activity, 8));

        // Shown only after a failed fetch: saving the bare identifier
        // stays possible offline, but it is the user's explicit call.
        TextView saveOnly = Ui.button(activity, theme,
                "Save identifier only (no metadata)", null);
        saveOnly.setVisibility(View.GONE);
        column.addView(saveOnly, Ui.stacked(activity, 10));

        LinearLayout buttons = new LinearLayout(activity);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setGravity(Gravity.END);
        column.addView(buttons, Ui.stacked(activity, 16));

        Dialog dialog = Ui.showPanel(activity, theme, column);
        saveOnly.setOnClickListener(v -> {
            String value = MobileLogic.normaliseIdentifier(
                    field.getText().toString());
            String kind = MobileLogic.identifierKind(value);
            if (kind == null) {
                return;
            }
            String id = addByIdentifier(activity, kind, value);
            dialog.dismiss();
            Ui.toast(activity, kind + " saved. Edit it to add the "
                    + "title and authors.");
            host.manualAdded(id);
        });
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        TextView addButton = Ui.button(activity, theme, "Add", true, false, null);
        addButton.setOnClickListener(v -> {
            String value = MobileLogic.normaliseIdentifier(
                    field.getText().toString());
            String kind = MobileLogic.identifierKind(value);
            if (kind == null) {
                error.setText("That does not look like a DOI, arXiv ID, ISBN or "
                        + "PMID. Check it and try again, or add the paper manually.");
                error.setVisibility(View.VISIBLE);
                return;
            }
            JSONObject duplicate = Metadata.findDuplicate(activity, kind, value);
            if (duplicate != null) {
                error.setText("Already in your library: \u201c"
                        + Ui.str(duplicate, "title") + "\u201d. "
                        + "No second copy was added.");
                error.setVisibility(View.VISIBLE);
                saveOnly.setVisibility(View.GONE);
                return;
            }
            error.setVisibility(View.GONE);
            saveOnly.setVisibility(View.GONE);
            addButton.setText("Fetching\u2026");
            addButton.setEnabled(false);
            field.setEnabled(false);
            Metadata.fetch(kind, value, new Metadata.Callback() {
                @Override
                public void onFetched(MobileLogic.FetchedPaper paper) {
                    if (activity.isFinishing()) {
                        return;
                    }
                    String id = addFetched(activity, paper);
                    dialog.dismiss();
                    Ui.toast(activity, "Added: " + paper.title
                            + " (via " + paper.source + ")");
                    host.manualAdded(id);
                }

                @Override
                public void onError(String message) {
                    if (activity.isFinishing()) {
                        return;
                    }
                    addButton.setText("Add");
                    addButton.setEnabled(true);
                    field.setEnabled(true);
                    error.setText(message);
                    error.setVisibility(View.VISIBLE);
                    saveOnly.setVisibility(View.VISIBLE);
                }
            });
        });
        buttons.addView(addButton, Ui.wrap(activity, 8, 0));

        TextView manual = Ui.text(activity, "Add manually instead", 15,
                theme.accent, false);
        manual.setMinHeight(Ui.dp(activity, 48));
        manual.setGravity(Gravity.CENTER_VERTICAL);
        manual.setClickable(true);
        manual.setOnClickListener(v -> {
            dialog.dismiss();
            showManualAdd(activity, theme, host);
        });
        column.addView(manual);
    }

    /** Insert a fetched record with its real metadata. */
    static String addFetched(Activity activity, MobileLogic.FetchedPaper paper) {
        JSONObject item = manualRecord(paper.title, paper.authors, paper.year,
                paper.venue, paper.doi, "", paper.type);
        try {
            item.put("url", paper.url);
            item.put("abstract_text", paper.abstractText);
        } catch (JSONException ignored) {
            // Plain strings cannot fail to serialise.
        }
        return LocalDb.get(activity).insert(item);
    }

    /**
     * Local create for a recognised identifier with no metadata —
     * only the explicit offline fallback now. The canonical doi/url
     * pair is stored so duplicate detection still recognises it.
     */
    static String addByIdentifier(Activity activity, String kind, String value) {
        String[] doiAndUrl = MobileLogic.storedDoiAndUrl(kind, value);
        JSONObject item = manualRecord(kind + ": " + value, "", "", "",
                doiAndUrl[0], "", "ISBN".equals(kind) ? "book"
                        : "arXiv ID".equals(kind) ? "preprint"
                        : "journal-article");
        try {
            item.put("url", doiAndUrl[1]);
        } catch (JSONException ignored) {
            // Plain strings cannot fail to serialise.
        }
        return LocalDb.get(activity).insert(item);
    }

    // ------------------------------------------------------ manual add

    private static final String[] MANUAL_TYPES = {
            "journal-article", "conference-paper", "book", "preprint",
            "thesis", "report", "web-page"};

    public static void showManualAdd(Activity activity, Theme theme, Host host) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, "Add manually", 19, theme.text, true));
        column.addView(Ui.text(activity,
                "Saved in this device's library. Sync is optional and not set up yet.",
                13, theme.textMuted, false), Ui.stacked(activity, 6));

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
        type.setGravity(Gravity.CENTER_VERTICAL);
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
            String doiText = MobileLogic.normaliseIdentifier(
                    doi.getText().toString());
            if (!doiText.isEmpty()
                    && Metadata.findDuplicate(activity, "DOI", doiText) != null) {
                error.setText("A paper with this DOI is already in your "
                        + "library. No second copy was added.");
                error.setVisibility(View.VISIBLE);
                return;
            }
            JSONObject item = manualRecord(
                    titleText,
                    authors.getText().toString().trim(),
                    year.getText().toString().trim(),
                    venue.getText().toString().trim(),
                    doiText,
                    tags.getText().toString().trim(),
                    MANUAL_TYPES[typeIndex[0]]);
            String id = LocalDb.get(activity).insert(item);
            dialog.dismiss();
            Ui.toast(activity, "Added to this device's library.");
            host.manualAdded(id);
        }), Ui.wrap(activity, 8, 0));
    }

    /** Build the stored record for a manually added/imported paper. */
    static JSONObject manualRecord(String title, String authors, String yearText,
                                   String venue, String doi, String tagsText,
                                   String type) {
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
        column.addView(Ui.text(activity, "Edit paper", 19, theme.text, true));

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

    // ---------------------------------------------------------- import

    /**
     * Import BibTeX/RIS from a picked file or pasted text. Papers land
     * in the local library immediately; duplicates are not merged yet
     * (the Duplicates scope shows DOI collisions).
     */
    public static void showImport(Activity activity, Theme theme, Host host) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, "Import library", 19, theme.text, true));
        column.addView(Ui.text(activity,
                "Import BibTeX or RIS — pick a .bib/.ris file, or paste the "
                        + "text below. Papers are added to this device's library.",
                14, theme.textMuted, false), Ui.stacked(activity, 8));

        EditText paste = Ui.input(activity, theme,
                "@article{key, title = {…}, …}", true);
        paste.setTypeface(android.graphics.Typeface.MONOSPACE);
        column.addView(paste, Ui.stacked(activity, 14));

        LinearLayout buttons = new LinearLayout(activity);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setGravity(Gravity.END);
        column.addView(buttons, Ui.stacked(activity, 16));

        ScrollView scroll = new ScrollView(activity);
        scroll.addView(column);
        Dialog dialog = Ui.showPanel(activity, theme, scroll);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, "Choose file", v -> {
            dialog.dismiss();
            host.importFile();
        }), Ui.wrap(activity, 8, 0));
        buttons.addView(Ui.button(activity, theme, "Import pasted", true, false, v -> {
            int added = importText(activity, paste.getText().toString());
            if (added == 0) {
                Ui.toast(activity, "No BibTeX/RIS entries with a title found — "
                        + "nothing was imported.");
                return;
            }
            dialog.dismiss();
            Ui.toast(activity, "Imported " + added
                    + (added == 1 ? " paper." : " papers."));
            host.manualAdded("");
        }), Ui.wrap(activity, 8, 0));
    }

    /** Parse + insert BibTeX/RIS text; returns how many papers were added. */
    public static int importText(Activity activity, String text) {
        List<Map<String, String>> papers = MobileLogic.parseImport(text);
        LocalDb db = LocalDb.get(activity);
        for (Map<String, String> paper : papers) {
            JSONObject item = manualRecord(
                    paper.getOrDefault("title", ""),
                    paper.getOrDefault("authors", ""),
                    paper.getOrDefault("year", ""),
                    paper.getOrDefault("venue", ""),
                    paper.getOrDefault("doi", ""),
                    paper.getOrDefault("tags", ""),
                    paper.getOrDefault("type", "journal-article"));
            try {
                item.put("abstract_text", paper.getOrDefault("abstract", ""));
            } catch (JSONException ignored) {
                // A plain string cannot fail to serialise.
            }
            db.insert(item);
        }
        return papers.size();
    }

    // ------------------------------------------------------------ sync

    public static void showSync(Activity activity, Theme theme) {
        info(activity, theme, "Sync",
                "Desktop Scholara syncs a group library through a shared "
                        + "operation log over file, folder, Git, WebDAV or S3 "
                        + "transports — no account, the group is the shared "
                        + "location.\n\n"
                        + "This phone build cannot join a group or sync yet: "
                        + "your library lives on this device (use Backup to "
                        + "move it), and nothing here pretends otherwise. "
                        + "Open Sync on desktop to set a group up.");
    }

    public static void info(Activity activity, Theme theme, String title, String body) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, title, 19, theme.text, true));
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
        column.addView(Ui.text(activity, title, 19, theme.text, true));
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

    /** One-field prompt (new collection / saved search / tag). */
    public interface PromptCallback {
        void onValue(String value);
    }

    public static void prompt(Activity activity, Theme theme, String title,
                              String hint, String confirmLabel,
                              PromptCallback callback) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, title, 19, theme.text, true));
        EditText field = Ui.input(activity, theme, hint, false);
        column.addView(field, Ui.stacked(activity, 12));
        LinearLayout buttons = new LinearLayout(activity);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setGravity(Gravity.END);
        column.addView(buttons, Ui.stacked(activity, 16));
        Dialog dialog = Ui.showPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, confirmLabel, true, false, v -> {
            String value = field.getText().toString().trim();
            if (value.isEmpty()) {
                Ui.toast(activity, "Type a name first.");
                return;
            }
            dialog.dismiss();
            callback.onValue(value);
        }), Ui.wrap(activity, 8, 0));
    }

    // --------------------------------------------------- command palette

    /**
     * The command palette: papers/passages the query hits in the local
     * library (titles and abstracts — labelled as such), then commands.
     */
    public static void showPalette(Activity activity, Theme theme, Host host) {
        LinearLayout column = Ui.panelColumn(activity);
        EditText field = Ui.input(activity, theme,
                "Search papers or type a command…", false);
        column.addView(field);

        LinearLayout results = new LinearLayout(activity);
        results.setOrientation(LinearLayout.VERTICAL);
        ScrollView scroll = new ScrollView(activity);
        scroll.addView(results);
        LinearLayout.LayoutParams scrollParams = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(activity, 380));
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

    private static void renderPalette(Activity activity, Theme theme, Host host,
                                      Dialog dialog, LinearLayout results,
                                      String query) {
        results.removeAllViews();
        String lower = query.toLowerCase(Locale.ROOT);

        if (!query.isEmpty()) {
            List<JSONObject> matches = new java.util.ArrayList<>();
            for (JSONObject item : LocalDb.get(activity).allItems()) {
                if (item.optBoolean("deleted", false)) {
                    continue;
                }
                String haystack = (Ui.str(item, "title") + " "
                        + Ui.str(item, "abstract_text") + " "
                        + Ui.str(item, "creators")).toLowerCase(Locale.ROOT);
                if (haystack.contains(lower)) {
                    matches.add(item);
                }
            }
            if (!matches.isEmpty()) {
                results.addView(Ui.sectionLabel(activity, theme, "PAPERS"));
                for (JSONObject item : matches) {
                    String id = item.optString("id");
                    LinearLayout card = new LinearLayout(activity);
                    card.setOrientation(LinearLayout.VERTICAL);
                    card.setBackground(Ui.rounded(activity, theme.cardBg, theme.border, 8));
                    card.setPadding(Ui.dp(activity, 12), Ui.dp(activity, 10),
                            Ui.dp(activity, 12), Ui.dp(activity, 10));
                    card.setMinimumHeight(Ui.dp(activity, 48));
                    card.addView(Ui.oneLine(Ui.text(activity,
                            Ui.str(item, "title"), 15, theme.text, true), 2));
                    String snippet = Ui.str(item, "abstract_text");
                    if (!snippet.isEmpty()) {
                        card.addView(Ui.oneLine(Ui.text(activity, snippet, 13,
                                theme.textMuted, false), 2),
                                Ui.stacked(activity, 3));
                    }
                    card.setClickable(true);
                    card.setOnClickListener(v -> {
                        dialog.dismiss();
                        host.openItem(id);
                    });
                    results.addView(card, Ui.stacked(activity, 8));
                }
            }
        }

        results.addView(Ui.sectionLabel(activity, theme, "COMMANDS"),
                Ui.stacked(activity, query.isEmpty() ? 0 : 16));
        List<String[]> commands = new java.util.ArrayList<>();
        commands.add(new String[]{"Add by identifier…", "add"});
        commands.add(new String[]{"Add manually…", "manual"});
        commands.add(new String[]{"Import BibTeX / RIS…", "import"});
        commands.add(new String[]{"Backup…", "backup"});
        commands.add(new String[]{"Sync now", "sync"});
        commands.add(new String[]{"Settings", "settings"});
        commands.add(new String[]{"New custom theme…", "theme-editor"});
        for (Theme builtin : Theme.builtins()) {
            commands.add(new String[]{"Theme: " + builtin.label, "theme:" + builtin.name});
        }
        for (MobileLogic.ThemeData custom : Theme.customThemes(activity)) {
            commands.add(new String[]{"Theme: " + custom.name,
                    "theme:" + Theme.CUSTOM_PREFIX + custom.name});
        }
        boolean anyCommand = false;
        for (String[] command : commands) {
            if (!lower.isEmpty()
                    && !command[0].toLowerCase(Locale.ROOT).contains(lower)) {
                continue;
            }
            anyCommand = true;
            String action = command[1];
            TextView row = Ui.text(activity, command[0], 16, theme.textMuted, false);
            row.setMinHeight(Ui.dp(activity, 48));
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.setPadding(Ui.dp(activity, 12), 0, Ui.dp(activity, 12), 0);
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
                        showImport(activity, theme, host);
                        break;
                    case "backup":
                        host.showBackup();
                        break;
                    case "sync":
                        showSync(activity, theme);
                        break;
                    case "settings":
                        host.openSettings();
                        break;
                    case "theme-editor":
                        host.showThemeEditor(null);
                        break;
                    default:
                        Theme.save(activity, action.substring("theme:".length()));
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
