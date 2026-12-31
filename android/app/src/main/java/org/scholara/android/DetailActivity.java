package org.scholara.android;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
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

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/**
 * The Details screen: the desktop right-hand inspector full-screen,
 * same sections in the same order — title/authors/venue/DOI, Star,
 * ABSTRACT, READING, TAGS, RELATED, CITATION, NOTES, ATTACHMENTS,
 * Delete. Library data is read-only from the Rust core; changes made
 * here are device-local (see {@link Store}) and say so.
 */
public class DetailActivity extends Activity
        implements Ui.TopBarHost, Dialogs.Host {

    private static final int REQUEST_ATTACH_PDF = 41;

    private Theme theme;
    private String dbPath;
    private String itemId;
    private boolean firstResume = true;

    /** Normalised paper fields, whichever source it came from. */
    private JSONObject item = new JSONObject();
    private boolean favorite;
    private String readingStatus = "unread";
    private int priority;
    private JSONArray related = new JSONArray();
    private JSONArray libraryAttachments = new JSONArray();
    private String libraryNote = "";
    private String loadError = "";

    private LinearLayout column;
    private EditText noteField;
    private String noteDraft;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        theme = Theme.load(this);
        Ui.applyWindow(this, theme);
        dbPath = getIntent().getStringExtra("dbPath");
        itemId = getIntent().getStringExtra("itemId");
        loadItem();
        buildUi();
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (firstResume) {
            firstResume = false;
            return;
        }
        if (!Theme.load(this).name.equals(theme.name)) {
            recreate();
        }
    }

    // -------------------------------------------------------------- data

    private void loadItem() {
        loadError = "";
        related = new JSONArray();
        libraryAttachments = new JSONArray();
        libraryNote = "";
        if (Store.isManual(itemId)) {
            JSONObject manual = Store.manualItem(this, itemId);
            if (manual == null) {
                loadError = "This paper is no longer on this device.";
                item = new JSONObject();
                return;
            }
            item = manual;
            favorite = manual.optBoolean("is_favorite", false);
            readingStatus = manual.optString("reading_status", "unread");
            priority = manual.optInt("priority", 0);
        } else {
            try {
                JSONObject details = new JSONObject(
                        new Library().nativeGetItemDetails(dbPath, itemId));
                if (details.has("error")) {
                    loadError = details.optString("error");
                    item = new JSONObject();
                    return;
                }
                JSONObject full = details.optJSONObject("item");
                item = normalise(full == null ? new JSONObject() : full);
                favorite = details.optBoolean("is_favorite", false);
                readingStatus = details.optString("reading_status", "unread");
                priority = details.optInt("priority", 0);
                related = Ui.array(details, "related");
                libraryAttachments = Ui.array(details, "attachments");
                JSONArray notes = Ui.array(details, "notes");
                if (notes.length() > 0 && notes.optJSONObject(0) != null) {
                    libraryNote = notes.optJSONObject(0).optString("body", "");
                }
                JSONArray collectionNames = Ui.array(details, "collection_names");
                item.put("collection_names", collectionNames);
            } catch (Exception e) {
                loadError = String.valueOf(e);
                item = new JSONObject();
                return;
            }
        }
        // Device-local overlay: edits, star, reading state, tags.
        JSONObject summary = Store.applyLocal(this, copyOf(item));
        item = mergeSummary(item, summary);
        favorite = item.optBoolean("is_favorite", favorite);
        readingStatus = item.optString("reading_status", readingStatus);
        priority = item.optInt("priority", priority);
    }

    /** Full library item → the field shape both sources share. */
    private JSONObject normalise(JSONObject full) throws JSONException {
        JSONObject out = new JSONObject(full.toString());
        JSONArray creators = Ui.array(full, "creators");
        out.put("creator_list", creators);
        StringBuilder joined = new StringBuilder();
        for (int i = 0; i < creators.length(); i++) {
            JSONObject creator = creators.optJSONObject(i);
            if (creator == null) {
                continue;
            }
            if (joined.length() > 0) {
                joined.append("; ");
            }
            joined.append(Ui.str(creator, "family_name"));
            String given = Ui.str(creator, "given_name");
            if (!given.isEmpty()) {
                joined.append(", ").append(given);
            }
        }
        out.put("creators", joined.toString());
        return out;
    }

    private JSONObject copyOf(JSONObject source) {
        try {
            JSONObject copy = new JSONObject(source.toString());
            copy.put("is_favorite", favorite);
            copy.put("reading_status", readingStatus);
            copy.put("priority", priority);
            return copy;
        } catch (JSONException e) {
            return source;
        }
    }

    private JSONObject mergeSummary(JSONObject base, JSONObject summary) {
        String[] fields = {"title", "creators", "container_title", "doi", "year",
                "tags", "is_favorite", "reading_status", "priority"};
        for (String field : fields) {
            if (summary.has(field)) {
                try {
                    base.put(field, summary.opt(field));
                } catch (JSONException ignored) {
                    // Copied JSON values always serialise.
                }
            }
        }
        // If authors were edited, the creator list follows the text.
        JSONObject edits = Store.edits(this, itemId);
        if (edits != null && edits.has("creator_list")) {
            try {
                base.put("creator_list", edits.optJSONArray("creator_list"));
            } catch (JSONException ignored) {
                // A JSON array always serialises.
            }
        }
        return base;
    }

    // ------------------------------------------------------------ layout

    private void buildUi() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(theme.appBg);
        root.addView(Ui.topBar(this, theme, this, null));

        ScrollView scroll = new ScrollView(this);
        column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(Ui.dp(this, 16), Ui.dp(this, 14),
                Ui.dp(this, 16), Ui.dp(this, 28));
        scroll.addView(column);
        root.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        setContentView(root);
        render();
    }

    private void render() {
        if (noteField != null) {
            // Re-rendering (star, reading state…) must not eat a typed note.
            noteDraft = noteField.getText().toString();
        }
        column.removeAllViews();
        LinearLayout headingRow = new LinearLayout(this);
        headingRow.setOrientation(LinearLayout.HORIZONTAL);
        headingRow.setGravity(Gravity.CENTER_VERTICAL);
        headingRow.addView(Ui.text(this, "Details", 20, theme.text, true),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        if (loadError.isEmpty()) {
            headingRow.addView(Ui.button(this, theme, "Edit", v -> showEdit()));
        }
        column.addView(headingRow);

        if (!loadError.isEmpty()) {
            TextView error = Ui.text(this,
                    "Could not load this paper.\n" + loadError,
                    15, theme.textMuted, false);
            column.addView(error, Ui.stacked(this, 16));
            return;
        }

        column.addView(Ui.text(this, Ui.str(item, "title"), 19, theme.text, true),
                Ui.stacked(this, 12));
        String authors = Ui.str(item, "creators");
        if (!authors.isEmpty()) {
            column.addView(Ui.text(this, authors, 14.5f, theme.textMuted, false),
                    Ui.stacked(this, 5));
        }
        String meta = Ui.join(" · ",
                item.isNull("year") ? Ui.str(item, "date")
                        : String.valueOf(item.optInt("year")),
                Ui.str(item, "container_title"),
                Ui.typeLabel(Ui.str(item, "item_type")));
        if (!meta.isEmpty()) {
            column.addView(Ui.text(this, meta, 14, theme.textMuted, false),
                    Ui.stacked(this, 3));
        }
        String doi = Ui.str(item, "doi");
        if (!doi.isEmpty()) {
            column.addView(Ui.text(this, "DOI: " + doi, 14, theme.textMuted, false),
                    Ui.stacked(this, 3));
        }
        String arxiv = Ui.str(item, "arxiv_id");
        if (!arxiv.isEmpty()) {
            column.addView(Ui.text(this, "arXiv: " + arxiv, 14, theme.textMuted, false),
                    Ui.stacked(this, 3));
        }
        String isbn = Ui.str(item, "isbn");
        if (!isbn.isEmpty()) {
            column.addView(Ui.text(this, "ISBN: " + isbn, 14, theme.textMuted, false),
                    Ui.stacked(this, 3));
        }
        JSONArray collectionNames = Ui.array(item, "collection_names");
        if (collectionNames.length() > 0) {
            StringBuilder filed = new StringBuilder("Filed in ");
            for (int i = 0; i < collectionNames.length(); i++) {
                if (i > 0) {
                    filed.append(", ");
                }
                filed.append(collectionNames.optString(i));
            }
            column.addView(Ui.text(this, filed.toString(), 13, theme.textFaint, false),
                    Ui.stacked(this, 3));
        }
        if (item.optBoolean("deleted", false)) {
            column.addView(Ui.text(this, "In Trash", 13, theme.accent, true),
                    Ui.stacked(this, 6));
        }

        LinearLayout starRow = new LinearLayout(this);
        starRow.setOrientation(LinearLayout.HORIZONTAL);
        starRow.addView(Ui.button(this, theme,
                favorite ? "★ Starred" : "☆ Star", false, favorite, v -> {
                    favorite = !favorite;
                    Store.setFavorite(this, itemId, favorite);
                    render();
                }));
        column.addView(starRow, Ui.stacked(this, 14));

        // ABSTRACT
        column.addView(Ui.sectionLabel(this, theme, "ABSTRACT"), Ui.stacked(this, 20));
        String abstractText = Ui.str(item, "abstract_text");
        column.addView(Ui.text(this,
                abstractText.isEmpty() ? "No abstract recorded." : abstractText,
                14.5f, abstractText.isEmpty() ? theme.textFaint : theme.textMuted, false),
                Ui.stacked(this, 6));

        // READING
        column.addView(Ui.sectionLabel(this, theme, "READING"), Ui.stacked(this, 20));
        LinearLayout readingRow = new LinearLayout(this);
        readingRow.setOrientation(LinearLayout.HORIZONTAL);
        readingRow.setGravity(Gravity.CENTER_VERTICAL);
        String[][] states = {{"unread", "Unread"}, {"reading", "Reading"}, {"read", "Read"}};
        for (String[] state : states) {
            String value = state[0];
            TextView button = Ui.button(this, theme, state[1],
                    false, value.equals(readingStatus), v -> {
                        readingStatus = value;
                        Store.setReading(this, itemId, readingStatus, priority);
                        render();
                    });
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            params.rightMargin = Ui.dp(this, 8);
            readingRow.addView(button, params);
        }
        TextView priorityView = Ui.text(this, "Priority " + priority, 14,
                theme.textMuted, false);
        priorityView.setPadding(Ui.dp(this, 6), Ui.dp(this, 8), Ui.dp(this, 6), Ui.dp(this, 8));
        priorityView.setClickable(true);
        priorityView.setContentDescription("Change reading priority");
        priorityView.setOnClickListener(v -> {
            priority = (priority + 1) % 4;
            Store.setReading(this, itemId, readingStatus, priority);
            render();
        });
        readingRow.addView(priorityView);
        column.addView(readingRow, Ui.stacked(this, 8));

        // TAGS
        column.addView(Ui.sectionLabel(this, theme, "TAGS"), Ui.stacked(this, 20));
        Ui.FlowLayout tagFlow = new Ui.FlowLayout(this);
        JSONArray tags = Ui.array(item, "tags");
        for (int i = 0; i < tags.length(); i++) {
            tagFlow.addView(Ui.tagPill(this, theme, tags.optString(i), null));
        }
        tagFlow.addView(Ui.tagPill(this, theme, "+ tag", v -> showAddTag()));
        column.addView(tagFlow, Ui.stacked(this, 8));

        // RELATED
        column.addView(Ui.sectionLabel(this, theme, "RELATED"), Ui.stacked(this, 20));
        if (related.length() == 0) {
            column.addView(Ui.text(this, "No related papers yet.", 14,
                    theme.textFaint, false), Ui.stacked(this, 6));
        } else {
            for (int i = 0; i < related.length(); i++) {
                JSONObject rel = related.optJSONObject(i);
                if (rel == null) {
                    continue;
                }
                String relId = rel.optString("id");
                LinearLayout card = new LinearLayout(this);
                card.setOrientation(LinearLayout.VERTICAL);
                card.setBackground(Ui.rounded(this, theme.cardBg, theme.border, 9));
                card.setPadding(Ui.dp(this, 14), Ui.dp(this, 11),
                        Ui.dp(this, 14), Ui.dp(this, 11));
                card.addView(Ui.text(this, Ui.str(rel, "title"), 15, theme.text, true));
                String relMeta = Ui.join(" · ", Ui.str(rel, "creators"),
                        rel.isNull("year") ? "" : String.valueOf(rel.optInt("year")));
                if (!relMeta.isEmpty()) {
                    card.addView(Ui.text(this, relMeta, 13, theme.textMuted, false),
                            Ui.stacked(this, 3));
                }
                card.setClickable(true);
                card.setOnClickListener(v -> openItem(relId));
                column.addView(card, Ui.stacked(this, 8));
            }
        }

        // CITATION
        column.addView(Ui.sectionLabel(this, theme, "CITATION"), Ui.stacked(this, 20));
        TextView citation = Ui.text(this, biblatex(), 13, theme.text, false);
        citation.setTypeface(Typeface.MONOSPACE);
        citation.setBackground(Ui.rounded(this, theme.codeBg, theme.border, 8));
        citation.setPadding(Ui.dp(this, 14), Ui.dp(this, 12),
                Ui.dp(this, 14), Ui.dp(this, 12));
        column.addView(citation, Ui.stacked(this, 8));
        LinearLayout copyRow = new LinearLayout(this);
        copyRow.setOrientation(LinearLayout.HORIZONTAL);
        String[][] copies = {
                {"Copy citation", "citation"},
                {"Copy bibliography", "bibliography"},
                {"Copy BibLaTeX", "BibLaTeX"}};
        for (String[] entry : copies) {
            String label = entry[1];
            TextView button = Ui.button(this, theme, entry[0], v -> copy(label,
                    "citation".equals(label) ? citationText()
                            : "bibliography".equals(label) ? bibliographyText()
                            : biblatex()));
            button.setTextSize(12);
            button.setSingleLine(true);
            button.setPadding(Ui.dp(this, 4), Ui.dp(this, 8),
                    Ui.dp(this, 4), Ui.dp(this, 8));
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                    0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            params.rightMargin = Ui.dp(this, 8);
            copyRow.addView(button, params);
        }
        column.addView(copyRow, Ui.stacked(this, 10));

        // NOTES
        column.addView(Ui.sectionLabel(this, theme, "NOTES"), Ui.stacked(this, 20));
        noteField = Ui.input(this, theme, "Write a note…", true);
        String savedNote = Store.note(this, itemId);
        noteField.setText(noteDraft != null ? noteDraft
                : savedNote != null ? savedNote : libraryNote);
        column.addView(noteField, Ui.stacked(this, 8));
        LinearLayout noteRow = new LinearLayout(this);
        noteRow.setOrientation(LinearLayout.HORIZONTAL);
        noteRow.setGravity(Gravity.END);
        noteRow.addView(Ui.button(this, theme, "Save note", v -> {
            Store.setNote(this, itemId, noteField.getText().toString());
            Ui.toast(this, "Note saved on this device.");
        }));
        column.addView(noteRow, Ui.stacked(this, 8));

        // ATTACHMENTS
        column.addView(Ui.sectionLabel(this, theme, "ATTACHMENTS"), Ui.stacked(this, 20));
        List<String> attachmentNames = new ArrayList<>();
        for (int i = 0; i < libraryAttachments.length(); i++) {
            JSONObject attachment = libraryAttachments.optJSONObject(i);
            if (attachment != null) {
                attachmentNames.add(attachment.optString("filename", "attachment.pdf"));
            }
        }
        JSONArray localAttachments = Store.attachments(this, itemId);
        for (int i = 0; i < localAttachments.length(); i++) {
            attachmentNames.add(localAttachments.optString(i));
        }
        if (attachmentNames.isEmpty()) {
            column.addView(Ui.text(this, "No attachments yet", 14,
                    theme.textFaint, false), Ui.stacked(this, 6));
        } else {
            for (String name : attachmentNames) {
                TextView row = Ui.text(this, "▭  " + name, 14, theme.textMuted, false);
                row.setBackground(Ui.rounded(this, theme.cardBg, theme.border, 8));
                row.setPadding(Ui.dp(this, 14), Ui.dp(this, 11),
                        Ui.dp(this, 14), Ui.dp(this, 11));
                column.addView(row, Ui.stacked(this, 8));
            }
        }
        LinearLayout attachRow = new LinearLayout(this);
        attachRow.setOrientation(LinearLayout.HORIZONTAL);
        attachRow.setGravity(Gravity.END);
        attachRow.addView(Ui.button(this, theme, "+ Attach PDF", v -> pickPdf()));
        column.addView(attachRow, Ui.stacked(this, 10));

        // Delete, on its own row below attachments (no overlap).
        LinearLayout deleteRow = new LinearLayout(this);
        deleteRow.setOrientation(LinearLayout.HORIZONTAL);
        deleteRow.addView(Ui.button(this, theme, "Delete", v -> confirmDelete()));
        column.addView(deleteRow, Ui.stacked(this, 26));
    }

    // ------------------------------------------------------------ actions

    private void showEdit() {
        JSONObject current = new JSONObject();
        try {
            current.put("title", Ui.str(item, "title"));
            current.put("creators", Ui.str(item, "creators"));
            current.put("year", item.isNull("year") ? JSONObject.NULL : item.optInt("year"));
            current.put("container_title", Ui.str(item, "container_title"));
            current.put("doi", Ui.str(item, "doi"));
            current.put("tags", Ui.array(item, "tags"));
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        Dialogs.showEdit(this, theme, current, fields -> {
            if (Store.isManual(itemId)) {
                Store.updateManualItem(this, itemId, fields);
            } else {
                Store.setEdits(this, itemId, fields);
            }
            loadItem();
            render();
            Ui.toast(this, "Saved on this device.");
        });
    }

    private void showAddTag() {
        LinearLayout columnLayout = Ui.panelColumn(this);
        columnLayout.addView(Ui.text(this, "Add tag", 18, theme.text, true));
        EditText field = Ui.input(this, theme, "tag name", false);
        field.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                | android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        columnLayout.addView(field, Ui.stacked(this, 12));
        LinearLayout buttons = new LinearLayout(this);
        buttons.setOrientation(LinearLayout.HORIZONTAL);
        buttons.setGravity(Gravity.END);
        columnLayout.addView(buttons, Ui.stacked(this, 14));
        android.app.Dialog dialog = Ui.showPanel(this, theme, columnLayout);
        buttons.addView(Ui.button(this, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(this, theme, "Add tag", true, false, v -> {
            String tag = field.getText().toString().trim().replaceFirst("^#", "");
            if (tag.isEmpty()) {
                Ui.toast(this, "Type a tag name first.");
                return;
            }
            Store.addTag(this, itemId, tag);
            dialog.dismiss();
            loadItem();
            render();
        }), Ui.wrap(this, 8, 0));
    }

    private void pickPdf() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("application/pdf");
        try {
            startActivityForResult(intent, REQUEST_ATTACH_PDF);
        } catch (Exception e) {
            Ui.toast(this, "No file picker found on this device.");
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != REQUEST_ATTACH_PDF || resultCode != RESULT_OK
                || data == null || data.getData() == null) {
            return;
        }
        Uri uri = data.getData();
        String name = "attachment.pdf";
        try (Cursor cursor = getContentResolver().query(uri,
                new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) {
                String displayName = cursor.getString(0);
                if (displayName != null && !displayName.isEmpty()) {
                    name = displayName;
                }
            }
        } catch (Exception ignored) {
            // The fallback name above is honest enough.
        }
        Store.addAttachment(this, itemId, name);
        render();
        Ui.toast(this, "Attached on this device only — the PDF is not copied "
                + "into the library yet.");
    }

    private void confirmDelete() {
        Dialogs.confirm(this, theme, "Delete this paper?",
                "“" + Ui.str(item, "title") + "” will be removed from view on "
                        + "this device. The library itself is read-only here, so "
                        + "nothing is deleted from it or from other devices.",
                "Delete", () -> {
                    Store.hide(this, itemId);
                    Ui.toast(this, "Removed from this device's view.");
                    finish();
                });
    }

    private void copy(String label, String value) {
        ClipboardManager clipboard =
                (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (clipboard != null) {
            clipboard.setPrimaryClip(ClipData.newPlainText("Scholara " + label, value));
            Ui.toast(this, "Copied " + label + ".");
        }
    }

    // ----------------------------------------------------------- citation

    private List<JSONObject> creators() {
        List<JSONObject> creators = new ArrayList<>();
        JSONArray list = Ui.array(item, "creator_list");
        for (int i = 0; i < list.length(); i++) {
            JSONObject creator = list.optJSONObject(i);
            if (creator != null) {
                creators.add(creator);
            }
        }
        return creators;
    }

    private String citationKey() {
        String family = "";
        List<JSONObject> creators = creators();
        if (!creators.isEmpty()) {
            family = Ui.str(creators.get(0), "family_name");
        }
        String year = item.isNull("year") ? "" : String.valueOf(item.optInt("year"));
        String firstWord = "";
        for (String word : Ui.str(item, "title").split("\\s+")) {
            String cleaned = word.replaceAll("[^A-Za-z0-9]", "");
            if (cleaned.length() > 2
                    && !cleaned.equalsIgnoreCase("the")
                    && !cleaned.equalsIgnoreCase("example")) {
                firstWord = cleaned;
                break;
            }
            if (firstWord.isEmpty() && !cleaned.isEmpty()) {
                firstWord = cleaned;
            }
        }
        String key = (family + year + firstWord)
                .replaceAll("[^A-Za-z0-9]", "")
                .toLowerCase(Locale.ROOT);
        return key.isEmpty() ? "scholara" : key;
    }

    private String biblatexType() {
        switch (Ui.str(item, "item_type")) {
            case "book":
                return "book";
            case "conference_paper":
                return "inproceedings";
            case "thesis":
                return "thesis";
            case "preprint":
            case "web_page":
            case "report":
                return "online";
            case "book_section":
                return "inbook";
            default:
                return "article";
        }
    }

    /** BibLaTeX generated from the paper's fields, as on desktop. */
    private String biblatex() {
        StringBuilder out = new StringBuilder();
        out.append("@").append(biblatexType()).append("{").append(citationKey()).append(",\n");
        List<JSONObject> creators = creators();
        if (!creators.isEmpty()) {
            StringBuilder authors = new StringBuilder();
            for (JSONObject creator : creators) {
                if (authors.length() > 0) {
                    authors.append(" and ");
                }
                authors.append(Ui.str(creator, "family_name"));
                String given = Ui.str(creator, "given_name");
                if (!given.isEmpty()) {
                    authors.append(", ").append(given);
                }
            }
            field(out, "author", authors.toString());
        }
        field(out, "title", Ui.str(item, "title"));
        String venue = Ui.str(item, "container_title");
        if (!venue.isEmpty()) {
            String venueField = "article".equals(biblatexType()) ? "journaltitle"
                    : "inproceedings".equals(biblatexType())
                    || "inbook".equals(biblatexType()) ? "booktitle" : "publisher";
            // A book's container is its publisher; do not print it twice.
            if (!("book".equals(biblatexType())
                    && venue.equals(Ui.str(item, "publisher")))) {
                field(out, venueField, venue);
            }
        }
        if (!item.isNull("year")) {
            field(out, "year", String.valueOf(item.optInt("year")));
        }
        field(out, "volume", Ui.str(item, "volume"));
        field(out, "number", Ui.str(item, "issue"));
        field(out, "pages", Ui.str(item, "pages"));
        field(out, "publisher", Ui.str(item, "publisher"));
        field(out, "doi", Ui.str(item, "doi"));
        field(out, "isbn", Ui.str(item, "isbn"));
        String arxiv = Ui.str(item, "arxiv_id");
        if (!arxiv.isEmpty()) {
            field(out, "eprint", arxiv);
            field(out, "eprinttype", "arxiv");
        }
        field(out, "url", Ui.str(item, "url"));
        // Drop the trailing comma of the last field, desktop style.
        int lastComma = out.lastIndexOf(",");
        if (lastComma > 0) {
            out.deleteCharAt(lastComma);
        }
        out.append("}\n");
        return out.toString();
    }

    private void field(StringBuilder out, String name, String value) {
        if (value == null || value.isEmpty()) {
            return;
        }
        out.append("  ").append(name).append(" = {")
                .append(value.replace("{", "").replace("}", ""))
                .append("},\n");
    }

    /** Plain author–date citation, e.g. for pasting into a document. */
    private String citationText() {
        StringBuilder out = new StringBuilder();
        List<JSONObject> creators = creators();
        if (!creators.isEmpty()) {
            StringBuilder authors = new StringBuilder();
            for (JSONObject creator : creators) {
                if (authors.length() > 0) {
                    authors.append(", ");
                }
                authors.append(Ui.str(creator, "family_name"));
                String given = Ui.str(creator, "given_name");
                if (!given.isEmpty()) {
                    authors.append(", ").append(given.charAt(0)).append(".");
                }
            }
            out.append(authors).append(" ");
        }
        if (!item.isNull("year")) {
            out.append("(").append(item.optInt("year")).append("). ");
        }
        out.append(Ui.str(item, "title")).append(".");
        String venue = Ui.str(item, "container_title");
        if (!venue.isEmpty()) {
            out.append(" ").append(venue).append(".");
        }
        String doi = Ui.str(item, "doi");
        if (!doi.isEmpty()) {
            out.append(" https://doi.org/").append(doi);
        }
        return out.toString();
    }

    private String bibliographyText() {
        return citationText();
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
        openSettings();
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
        Intent intent = new Intent(this, SettingsActivity.class);
        intent.putExtra("dbPath", dbPath);
        startActivity(intent);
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
