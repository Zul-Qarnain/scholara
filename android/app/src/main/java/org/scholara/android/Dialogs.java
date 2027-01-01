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

import java.text.Normalizer;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;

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

    /** All normalised identifier keys carried by a stored record. */
    public static Set<String> duplicateKeys(JSONObject item) {
        if (item == null) {
            return new LinkedHashSet<>();
        }
        return MobileLogic.storedIdentifierKeys(
                Ui.str(item, "doi"), Ui.str(item, "url"),
                firstField(item, "isbn"), firstField(item, "pmid"),
                firstField(item, "arxiv_id", "arxiv", "eprint"));
    }

    private static Set<String> fetchedKeys(MobileLogic.FetchedPaper paper) {
        return paper == null ? new LinkedHashSet<>()
                : MobileLogic.storedIdentifierKeys(paper.doi, paper.url,
                        paper.isbn, paper.pmid, paper.arxivId);
    }

    private static String firstField(JSONObject item, String... names) {
        for (String name : names) {
            String value = Ui.str(item, name);
            if (!value.isEmpty()) {
                return value;
            }
        }
        return "";
    }

    /**
     * Multi-key duplicate lookup over every stored row, including Trash.
     * {@code excludeId} is used by edit so the record being edited does not
     * collide with itself.
     */
    public static JSONObject findDuplicateMulti(Activity activity, Set<String> keys,
                                                 String excludeId) {
        if (keys == null || keys.isEmpty()) {
            return null;
        }
        for (JSONObject item : LocalDb.get(activity).allItems()) {
            if (excludeId != null && excludeId.equals(item.optString("id"))) {
                continue;
            }
            for (String storedKey : duplicateKeys(item)) {
                if (keys.contains(storedKey)) {
                    return item;
                }
            }
        }
        return null;
    }

    private static String duplicateMessage(JSONObject duplicate) {
        String title = Ui.str(duplicate, "title");
        if (title.isEmpty()) {
            title = "Untitled paper";
        }
        if (duplicate.optBoolean("deleted", false)) {
            return "A paper with this identifier is already in Trash: \u201c"
                    + title + "\u201d. Restore it instead of adding a second copy.";
        }
        return "Already in your library: \u201c" + title
                + "\u201d. No second copy was added.";
    }

    private static String fold(String value) {
        if (value == null) {
            return "";
        }
        return Normalizer.normalize(value, Normalizer.Form.NFD)
                .replaceAll("\\p{M}", "")
                .toLowerCase(Locale.ROOT);
    }

    private static boolean matchesQuery(String haystack, String query) {
        String foldedQuery = fold(query).trim();
        if (foldedQuery.isEmpty()) {
            return true;
        }
        String foldedHaystack = fold(haystack);
        for (String token : foldedQuery.split("\\s+")) {
            if (!foldedHaystack.contains(token)) {
                return false;
            }
        }
        return true;
    }

    private static void appendSearchField(StringBuilder target, String value) {
        if (value != null && !value.isEmpty()) {
            target.append(' ').append(value);
        }
    }

    private static String paletteHaystack(JSONObject item) {
        StringBuilder haystack = new StringBuilder();
        appendSearchField(haystack, Ui.str(item, "title"));
        appendSearchField(haystack, Ui.str(item, "abstract_text"));
        appendSearchField(haystack, Ui.str(item, "creators"));
        appendSearchField(haystack, Ui.str(item, "container_title"));
        appendSearchField(haystack, Ui.str(item, "doi"));
        appendSearchField(haystack, Ui.str(item, "url"));
        appendSearchField(haystack, Ui.str(item, "isbn"));
        appendSearchField(haystack, Ui.str(item, "pmid"));
        appendSearchField(haystack, Ui.str(item, "arxiv_id"));
        appendSearchField(haystack, Ui.str(item, "arxiv"));
        appendSearchField(haystack, Ui.str(item, "eprint"));
        appendSearchField(haystack, Ui.typeLabel(Ui.str(item, "item_type")));
        if (!item.isNull("year")) {
            appendSearchField(haystack, String.valueOf(item.optInt("year")));
        }
        JSONArray tags = Ui.array(item, "tags");
        for (int i = 0; i < tags.length(); i++) {
            appendSearchField(haystack, tags.optString(i));
        }
        return haystack.toString();
    }

    private static boolean showError(TextView error, String message) {
        error.setText(message);
        error.setVisibility(View.VISIBLE);
        return false;
    }

    private static void clearErrorOnChange(TextView error, EditText... fields) {
        for (EditText field : fields) {
            field.addTextChangedListener(new TextWatcher() {
                @Override
                public void beforeTextChanged(CharSequence s, int start, int count, int after) {
                }

                @Override
                public void onTextChanged(CharSequence s, int start, int before, int count) {
                    error.setVisibility(View.GONE);
                }

                @Override
                public void afterTextChanged(Editable s) {
                }
            });
        }
    }

    private static void addLabeledField(LinearLayout column, Activity activity,
                                        Theme theme, String label, EditText field) {
        column.addView(Ui.sectionLabel(activity, theme, label), Ui.stacked(activity, 10));
        column.addView(field, Ui.stacked(activity, 4));
    }

    private static Dialog showScrollPanel(Activity activity, Theme theme,
                                          LinearLayout column) {
        ScrollView scroll = new ScrollView(activity);
        scroll.setVerticalScrollBarEnabled(false);
        scroll.addView(column);
        return Ui.showPanel(activity, theme, scroll);
    }

    private static void setEnabledWithAlpha(View view, boolean enabled) {
        view.setEnabled(enabled);
        view.setAlpha(enabled ? 1f : 0.5f);
    }

    private static boolean validYearInput(String value) {
        if (value == null || value.trim().isEmpty()) {
            return true;
        }
        try {
            int year = Integer.parseInt(value.trim());
            return year >= 1 && year <= 2100;
        } catch (NumberFormatException e) {
            return false;
        }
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
        addLabeledField(column, activity, theme, "Identifier", field);

        TextView error = Ui.text(activity, "", 13, theme.accent, false);
        error.setVisibility(View.GONE);
        column.addView(error, Ui.stacked(activity, 8));
        clearErrorOnChange(error, field);

        // Shown only after a failed fetch: saving the bare identifier
        // stays possible offline, but it is the user's explicit call.
        TextView saveOnly = Ui.button(activity, theme,
                "Save identifier only (no metadata)", null);
        saveOnly.setVisibility(View.GONE);
        column.addView(saveOnly, Ui.stacked(activity, 10));

        Ui.FlowLayout buttons = new Ui.FlowLayout(activity);
        column.addView(buttons, Ui.stacked(activity, 16));
        TextView addButton = Ui.button(activity, theme, "Add", true, false, null);
        TextView manual = Ui.text(activity, "Add manually instead", 15,
                theme.accent, false);
        manual.setMinHeight(Ui.dp(activity, 48));
        manual.setGravity(Gravity.CENTER_VERTICAL);
        manual.setClickable(true);

        final int[] generation = {0};
        final Metadata.FetchHandle[] fetchHandle = {null};
        Dialog dialog = showScrollPanel(activity, theme, column);
        dialog.setOnDismissListener(d -> {
            generation[0]++;
            if (fetchHandle[0] != null) {
                fetchHandle[0].cancel();
            }
        });
        saveOnly.setOnClickListener(v -> {
            String value = MobileLogic.normaliseIdentifier(
                    field.getText().toString());
            String kind = MobileLogic.identifierKind(value);
            if (kind == null) {
                showError(error, "That does not look like a DOI, arXiv ID, ISBN or "
                        + "PMID. Check it and try again, or add the paper manually.");
                return;
            }
            JSONObject duplicate = findDuplicateMulti(activity,
                    MobileLogic.identifierKeys(kind, value), null);
            if (duplicate != null) {
                showError(error, duplicateMessage(duplicate));
                return;
            }
            String id = addByIdentifier(activity, kind, value);
            if (id == null) {
                showError(error, "This identifier could not be saved. Check it and try again.");
                return;
            }
            dialog.dismiss();
            Ui.toast(activity, kind + " saved. Edit it to add the "
                    + "title and authors.");
            host.manualAdded(id);
        });
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        addButton.setOnClickListener(v -> {
            String value = MobileLogic.normaliseIdentifier(
                    field.getText().toString());
            String kind = MobileLogic.identifierKind(value);
            if (kind == null) {
                showError(error, "That does not look like a DOI, arXiv ID, ISBN or "
                        + "PMID. Check it and try again, or add the paper manually.");
                return;
            }
            JSONObject duplicate = findDuplicateMulti(activity,
                    MobileLogic.identifierKeys(kind, value), null);
            if (duplicate != null) {
                showError(error, duplicateMessage(duplicate));
                saveOnly.setVisibility(View.GONE);
                return;
            }
            error.setVisibility(View.GONE);
            saveOnly.setVisibility(View.GONE);
            final int request = generation[0];
            addButton.setText("Fetching\u2026");
            setEnabledWithAlpha(addButton, false);
            setEnabledWithAlpha(field, false);
            setEnabledWithAlpha(saveOnly, false);
            setEnabledWithAlpha(manual, false);
            fetchHandle[0] = Metadata.fetchCancellable(activity, kind, value,
                    new Metadata.Callback() {
                        @Override
                        public void onFetched(MobileLogic.FetchedPaper paper) {
                            if (generation[0] != request || !dialog.isShowing()
                                    || activity.isFinishing() || activity.isDestroyed()) {
                                return;
                            }
                            JSONObject existing = findDuplicateMulti(activity,
                                    fetchedKeys(paper), null);
                            if (existing != null) {
                                addButton.setText("Add");
                                setEnabledWithAlpha(addButton, true);
                                setEnabledWithAlpha(field, true);
                                setEnabledWithAlpha(saveOnly, true);
                                setEnabledWithAlpha(manual, true);
                                saveOnly.setVisibility(View.VISIBLE);
                                showError(error, duplicateMessage(existing));
                                return;
                            }
                            String id = addFetched(activity, paper);
                            if (id == null) {
                                showError(error, "The fetched paper could not be saved.");
                                return;
                            }
                            dialog.dismiss();
                            Ui.toast(activity, "Added: " + paper.title
                                    + " (via " + paper.source + ")");
                            host.manualAdded(id);
                        }

                        @Override
                        public void onError(String message) {
                            if (generation[0] != request || !dialog.isShowing()
                                    || activity.isFinishing() || activity.isDestroyed()) {
                                return;
                            }
                            addButton.setText("Add");
                            setEnabledWithAlpha(addButton, true);
                            setEnabledWithAlpha(field, true);
                            setEnabledWithAlpha(saveOnly, true);
                            setEnabledWithAlpha(manual, true);
                            showError(error, message == null || message.trim().isEmpty()
                                    ? "Metadata fetch failed." : message);
                            saveOnly.setVisibility(View.VISIBLE);
                        }
                    });
        });
        buttons.addView(addButton);

        manual.setOnClickListener(v -> {
            generation[0]++;
            if (fetchHandle[0] != null) {
                fetchHandle[0].cancel();
            }
            dialog.dismiss();
            showManualAdd(activity, theme, host);
        });
        column.addView(manual);
    }

    /**
     * Insert a fetched record after checking every identifier it returned.
     * If another row already owns one of those keys (including Trash), return
     * that row's id instead of inserting a second copy; MainActivity's
     * screenshot route can then open the existing paper.
     */
    static String addFetched(Activity activity, MobileLogic.FetchedPaper paper) {
        if (paper == null) {
            return null;
        }
        JSONObject duplicate = findDuplicateMulti(activity, fetchedKeys(paper), null);
        if (duplicate != null) {
            return duplicate.optString("id");
        }
        return LocalDb.get(activity).insert(Metadata.fetchedRecord(paper));
    }

    /**
     * Local create for a recognised identifier with no metadata —
     * only the explicit offline fallback now. The canonical doi/url
     * pair is stored so duplicate detection still recognises it.
     */
    static String addByIdentifier(Activity activity, String kind, String value) {
        String normalised = MobileLogic.normaliseIdentifier(value);
        String actualKind = MobileLogic.identifierKind(normalised);
        if (actualKind == null || !actualKind.equals(kind)
                || findDuplicateMulti(activity,
                        MobileLogic.identifierKeys(kind, normalised), null) != null) {
            return null;
        }
        String[] doiAndUrl = MobileLogic.storedDoiAndUrl(kind, normalised);
        JSONObject item = manualRecord(kind + ": " + normalised, "", "", "",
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
        addLabeledField(column, activity, theme, "Title", title);
        addLabeledField(column, activity, theme, "Authors", authors);
        addLabeledField(column, activity, theme, "Year", year);
        addLabeledField(column, activity, theme, "Venue", venue);
        addLabeledField(column, activity, theme, "DOI", doi);
        addLabeledField(column, activity, theme, "Tags", tags);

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
        clearErrorOnChange(error, title, authors, year, venue, doi, tags);

        Ui.FlowLayout buttons = new Ui.FlowLayout(activity);
        column.addView(buttons, Ui.stacked(activity, 14));
        Dialog dialog = showScrollPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, "Add paper", true, false, v -> {
            String titleText = title.getText().toString().trim();
            if (titleText.isEmpty()) {
                showError(error, "A title is required.");
                return;
            }
            String yearText = year.getText().toString().trim();
            if (!validYearInput(yearText)) {
                showError(error, "Year must be between 1 and 2100.");
                return;
            }
            String rawDoi = doi.getText().toString().trim();
            String doiText = MobileLogic.normaliseDoi(rawDoi);
            if (!rawDoi.isEmpty() && doiText.isEmpty()) {
                showError(error, "That does not look like a valid DOI.");
                return;
            }
            if (!doiText.isEmpty()) {
                JSONObject duplicate = findDuplicateMulti(activity,
                        MobileLogic.storedIdentifierKeys(doiText, "", null, null, null),
                        null);
                if (duplicate != null) {
                    showError(error, duplicateMessage(duplicate));
                    return;
                }
            }
            JSONObject item = manualRecord(
                    titleText,
                    authors.getText().toString().trim(),
                    yearText,
                    venue.getText().toString().trim(),
                    doiText,
                    tags.getText().toString().trim(),
                    MANUAL_TYPES[typeIndex[0]]);
            String id = LocalDb.get(activity).insert(item);
            dialog.dismiss();
            Ui.toast(activity, "Added to this device's library.");
            host.manualAdded(id);
        }));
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
            item.put("doi", MobileLogic.normaliseDoi(doi));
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
        showEdit(activity, theme, current, Ui.str(current, "id"), callback);
    }

    /** Edit with an explicit id to exclude from duplicate checking. */
    public static void showEdit(Activity activity, Theme theme, JSONObject current,
                                String excludeId, EditCallback callback) {
        String selfId = excludeId == null || excludeId.isEmpty()
                ? findMatchingEditId(activity, current) : excludeId;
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
        addLabeledField(column, activity, theme, "Title", title);
        addLabeledField(column, activity, theme, "Authors", authors);
        addLabeledField(column, activity, theme, "Year", year);
        addLabeledField(column, activity, theme, "Venue", venue);
        addLabeledField(column, activity, theme, "DOI", doi);
        addLabeledField(column, activity, theme, "Tags", tags);

        TextView error = Ui.text(activity, "", 13, theme.accent, false);
        error.setVisibility(View.GONE);
        column.addView(error, Ui.stacked(activity, 8));
        clearErrorOnChange(error, title, authors, year, venue, doi, tags);

        Ui.FlowLayout buttons = new Ui.FlowLayout(activity);
        column.addView(buttons, Ui.stacked(activity, 14));
        Dialog dialog = showScrollPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, "Save", true, false, v -> {
            String titleText = title.getText().toString().trim();
            if (titleText.isEmpty()) {
                showError(error, "A title is required.");
                return;
            }
            String yearText = year.getText().toString().trim();
            if (!validYearInput(yearText)) {
                showError(error, "Year must be between 1 and 2100.");
                return;
            }
            String rawDoi = doi.getText().toString().trim();
            String doiText = MobileLogic.normaliseDoi(rawDoi);
            if (!rawDoi.isEmpty() && doiText.isEmpty()) {
                showError(error, "That does not look like a valid DOI.");
                return;
            }
            if (!doiText.isEmpty()) {
                JSONObject duplicate = findDuplicateMulti(activity,
                        MobileLogic.storedIdentifierKeys(doiText, "", null, null, null),
                        selfId);
                if (duplicate != null) {
                    showError(error, duplicateMessage(duplicate));
                    return;
                }
            }
            JSONObject fields = new JSONObject();
            try {
                fields.put("title", titleText);
                fields.put("creators", authors.getText().toString().trim());
                fields.put("creator_list",
                        parseCreators(authors.getText().toString().trim()));
                Integer parsedYear = parseYear(yearText);
                fields.put("year", parsedYear == null ? JSONObject.NULL : parsedYear);
                fields.put("container_title", venue.getText().toString().trim());
                fields.put("doi", doiText);
                fields.put("tags", parseTags(tags.getText().toString()));
            } catch (JSONException ignored) {
                // Plain values cannot fail to serialise.
            }
            dialog.dismiss();
            callback.onSave(fields);
        }));
    }

    /** DetailActivity's legacy call omits id; match its unchanged snapshot. */
    private static String findMatchingEditId(Activity activity, JSONObject current) {
        String title = Ui.str(current, "title");
        if (title.isEmpty()) {
            return "";
        }
        String creators = Ui.str(current, "creators");
        String venue = Ui.str(current, "container_title");
        String doi = MobileLogic.normaliseDoi(Ui.str(current, "doi"));
        String year = current.isNull("year") ? "" : String.valueOf(current.optInt("year"));
        for (JSONObject item : LocalDb.get(activity).allItems()) {
            String itemYear = item.isNull("year") ? "" : String.valueOf(item.optInt("year"));
            if (title.equals(Ui.str(item, "title"))
                    && creators.equals(Ui.str(item, "creators"))
                    && venue.equals(Ui.str(item, "container_title"))
                    && doi.equals(MobileLogic.normaliseDoi(Ui.str(item, "doi")))
                    && year.equals(itemYear)) {
                return item.optString("id");
            }
        }
        return "";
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
        addLabeledField(column, activity, theme, "BibTeX / RIS", paste);

        Ui.FlowLayout buttons = new Ui.FlowLayout(activity);
        column.addView(buttons, Ui.stacked(activity, 16));
        Dialog dialog = showScrollPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, "Choose file", v -> {
            dialog.dismiss();
            host.importFile();
        }));
        buttons.addView(Ui.button(activity, theme, "Import pasted", true, false, v -> {
            List<Map<String, String>> skipped = new ArrayList<>();
            int added = importText(activity, paste.getText().toString(), skipped);
            if (added == 0 && skipped.isEmpty()) {
                Ui.toast(activity, "No BibTeX/RIS entries with a title found — "
                        + "nothing was imported.");
                return;
            }
            dialog.dismiss();
            String message = "Imported " + added
                    + (added == 1 ? " paper" : " papers");
            if (!skipped.isEmpty()) {
                message += ", skipped " + skipped.size() + " duplicate"
                        + (skipped.size() == 1 ? "" : "s");
            }
            Ui.toast(activity, message + ".");
            if (added > 0) {
                host.manualAdded("");
            }
        }));
    }

    /** Parse + insert BibTeX/RIS text; returns how many papers were added. */
    public static int importText(Activity activity, String text) {
        return importText(activity, text, null);
    }

    /**
     * Import with duplicate disclosure. The optional skipped list receives
     * entries colliding with live/trashed library rows or earlier entries in
     * the same batch; the return value is always the number inserted.
     */
    public static int importText(Activity activity, String text,
                                 List<Map<String, String>> skippedOut) {
        List<Map<String, String>> papers = MobileLogic.parseImport(text);
        List<Map<String, String>> skipped = skippedOut == null
                ? new ArrayList<>() : skippedOut;
        List<Map<String, String>> kept = MobileLogic.filterDuplicateImports(
                papers, Metadata.existingImportKeys(activity), skipped);
        LocalDb db = LocalDb.get(activity);
        for (Map<String, String> paper : kept) {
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
                putImportField(item, "url", paper.get("url"));
                putImportField(item, "isbn", paper.get("isbn"));
                putImportField(item, "pmid", paper.get("pmid"));
                putImportField(item, "arxiv_id", paper.get("arxiv"));
            } catch (JSONException ignored) {
                // A plain string cannot fail to serialise.
            }
            db.insert(item);
        }
        return kept.size();
    }

    private static void putImportField(JSONObject item, String name, String value)
            throws JSONException {
        if (value != null && !value.trim().isEmpty()) {
            item.put(name, value.trim());
        }
    }

    // ------------------------------------------------------------ sync

    public static void showSync(Activity activity, Theme theme) {
        info(activity, theme, "Sync (not available yet)",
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
        Ui.FlowLayout buttons = new Ui.FlowLayout(activity);
        column.addView(buttons, Ui.stacked(activity, 16));
        Dialog dialog = showScrollPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Close", v -> dialog.dismiss()));
    }

    public static void confirm(Activity activity, Theme theme, String title, String body,
                               String confirmLabel, Runnable onConfirm) {
        confirm(activity, theme, title, body, confirmLabel,
                isDestructiveLabel(confirmLabel), onConfirm);
    }

    /** Explicit destructive variant for callers that do not want label inference. */
    public static void confirm(Activity activity, Theme theme, String title, String body,
                               String confirmLabel, boolean destructive,
                               Runnable onConfirm) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, title, 19, theme.text, true));
        column.addView(Ui.text(activity, body, 14, theme.textMuted, false),
                Ui.stacked(activity, 8));
        Ui.FlowLayout buttons = new Ui.FlowLayout(activity);
        column.addView(buttons, Ui.stacked(activity, 16));
        Dialog dialog = showScrollPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        View.OnClickListener confirm = v -> {
            dialog.dismiss();
            onConfirm.run();
        };
        buttons.addView(destructive
                ? Ui.destructiveButton(activity, theme, confirmLabel, confirm)
                : Ui.button(activity, theme, confirmLabel, true, false, confirm));
    }

    private static boolean isDestructiveLabel(String label) {
        String value = label == null ? "" : label.toLowerCase(Locale.ROOT);
        return value.contains("delete") || value.contains("trash")
                || value.contains("empty") || value.contains("remove");
    }

    /** One-field prompt (new collection / saved search / tag). */
    public interface PromptCallback {
        void onValue(String value);
    }

    public static void prompt(Activity activity, Theme theme, String title,
                              String hint, String confirmLabel,
                              PromptCallback callback) {
        prompt(activity, theme, title, hint, confirmLabel, "", callback);
    }

    /** One-field prompt with an optional prefilled value. */
    public static void prompt(Activity activity, Theme theme, String title,
                              String hint, String confirmLabel, String initialValue,
                              PromptCallback callback) {
        LinearLayout column = Ui.panelColumn(activity);
        column.addView(Ui.text(activity, title, 19, theme.text, true));
        EditText field = Ui.input(activity, theme, hint, false);
        if (initialValue != null && !initialValue.isEmpty()) {
            field.setText(initialValue);
            field.setSelection(field.length());
        }
        addLabeledField(column, activity, theme, hint, field);
        TextView error = Ui.text(activity, "", 13, theme.accent, false);
        error.setVisibility(View.GONE);
        column.addView(error, Ui.stacked(activity, 8));
        clearErrorOnChange(error, field);
        Ui.FlowLayout buttons = new Ui.FlowLayout(activity);
        column.addView(buttons, Ui.stacked(activity, 16));
        Dialog dialog = showScrollPanel(activity, theme, column);
        buttons.addView(Ui.button(activity, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(activity, theme, confirmLabel, true, false, v -> {
            String value = field.getText().toString().trim();
            if (value.isEmpty()) {
                showError(error, "Type a name first.");
                return;
            }
            dialog.dismiss();
            callback.onValue(value);
        }));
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

        Dialog dialog = showScrollPanel(activity, theme, column);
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
        List<JSONObject> matches = new ArrayList<>();
        if (!query.isEmpty()) {
            for (JSONObject item : LocalDb.get(activity).allItems()) {
                if (!item.optBoolean("deleted", false)
                        && matchesQuery(paletteHaystack(item), query)) {
                    matches.add(item);
                }
            }
        }

        List<String[]> commands = new ArrayList<>();
        commands.add(new String[]{"Add by identifier…", "add"});
        commands.add(new String[]{"Add manually…", "manual"});
        commands.add(new String[]{"Import BibTeX / RIS…", "import"});
        commands.add(new String[]{"Backup…", "backup"});
        commands.add(new String[]{"Sync (not available yet)", "sync"});
        commands.add(new String[]{"Settings", "settings"});
        commands.add(new String[]{"New custom theme…", "theme-editor"});
        for (Theme builtin : Theme.builtins()) {
            commands.add(new String[]{"Theme: " + builtin.label, "theme:" + builtin.name});
        }
        for (MobileLogic.ThemeData custom : Theme.customThemes(activity)) {
            commands.add(new String[]{"Theme: " + custom.name,
                    "theme:" + Theme.CUSTOM_PREFIX + custom.name});
        }
        List<String[]> matchedCommands = new ArrayList<>();
        for (String[] command : commands) {
            if (matchesQuery(command[0], query)) {
                matchedCommands.add(command);
            }
        }

        if (!matches.isEmpty()) {
            results.addView(Ui.sectionLabel(activity, theme, "PAPERS"));
            int cap = Math.min(50, matches.size());
            for (int i = 0; i < cap; i++) {
                JSONObject item = matches.get(i);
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
                            theme.textMuted, false), 2), Ui.stacked(activity, 3));
                }
                card.setClickable(true);
                card.setOnClickListener(v -> {
                    dialog.dismiss();
                    host.openItem(id);
                });
                results.addView(card, Ui.stacked(activity, 8));
            }
            if (matches.size() > cap) {
                results.addView(Ui.text(activity,
                        "…and " + (matches.size() - cap) + " more",
                        14, theme.textFaint, false), Ui.stacked(activity, 8));
            }
        }

        if (!matchedCommands.isEmpty()) {
            results.addView(Ui.sectionLabel(activity, theme, "COMMANDS"),
                    Ui.stacked(activity, query.isEmpty() ? 0 : 16));
            for (String[] command : matchedCommands) {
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
        } else if (query.isEmpty()) {
            results.addView(Ui.sectionLabel(activity, theme, "COMMANDS"));
            results.addView(Ui.text(activity, "No commands.", 14, theme.textFaint, false),
                    Ui.stacked(activity, 8));
        }
        if (!query.isEmpty() && matches.isEmpty() && matchedCommands.isEmpty()) {
            results.addView(Ui.text(activity,
                    "No papers or commands match “" + query + "”.",
                    14, theme.textFaint, false), Ui.stacked(activity, 8));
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
