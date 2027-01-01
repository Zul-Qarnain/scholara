package org.scholara.android;

import android.app.Activity;
import android.content.pm.ApplicationInfo;
import android.app.Dialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.style.LeadingMarginSpan;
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
import java.util.Set;
import java.util.TreeSet;

/**
 * The Details screen, mobile v3 bars around the inspector sections —
 * title/authors/venue/DOI, Star, ABSTRACT, READING, TAGS, RELATED,
 * CITATION, NOTES, ATTACHMENTS, Delete. Papers live in the writable
 * local library ({@link LocalDb}); edits, stars, reading state and
 * delete/trash/restore really mutate it.
 */
public class DetailActivity extends Activity
        implements Ui.TopBarHost, Dialogs.Host {

    private static final int REQUEST_ATTACH_PDF = 41;
    private static final String STATE_NOTE_DRAFT = "noteDraft";
    private static final String STATE_SCROLL_Y = "scrollY";
    private static final String STATE_NOTE_FOCUS = "noteFocus";
    private static final String STATE_NOTE_SELECTION = "noteSelection";
    private static final String STATE_NOTE_SELECTION_END = "noteSelectionEnd";

    private Theme theme;
    private String paletteHash;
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

    private ScrollView scroll;
    private LinearLayout column;
    private EditText noteField;
    /** A non-null draft is unsaved text; null means follow the stored note. */
    private String noteDraft;
    private String savedNote = "";
    private boolean skipNextNoteCapture;
    private int pendingScrollY = -1;
    private boolean pendingNoteFocus;
    private int pendingNoteSelection = -1;
    private int pendingNoteSelectionEnd = -1;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        theme = Theme.load(this);
        paletteHash = theme.paletteHash();
        itemId = getIntent().getStringExtra("itemId");
        if (savedInstanceState != null) {
            noteDraft = savedInstanceState.getString(STATE_NOTE_DRAFT);
            pendingScrollY = savedInstanceState.getInt(STATE_SCROLL_Y, -1);
            pendingNoteFocus = savedInstanceState.getBoolean(STATE_NOTE_FOCUS, false);
            pendingNoteSelection = savedInstanceState.getInt(STATE_NOTE_SELECTION, -1);
            pendingNoteSelectionEnd = savedInstanceState.getInt(
                    STATE_NOTE_SELECTION_END, -1);
        }
        loadItem();
        buildUi();
        // CI screenshot routing is never available from a release build.
        if (isDebuggable() && "1".equals(getIntent().getStringExtra("confirmDelete"))
                && loadError.isEmpty()) {
            confirmDelete();
        }
    }

    private boolean isDebuggable() {
        return (getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0;
    }

    @Override
    protected void onResume() {
        super.onResume();
        Theme loaded = Theme.load(this);
        if (!loaded.paletteHash().equals(paletteHash)) {
            recreate();
            return;
        }
        if (firstResume) {
            firstResume = false;
            return;
        }
        reloadAndRender();
    }

    @Override
    protected void onSaveInstanceState(Bundle outState) {
        captureNoteDraft();
        outState.putString(STATE_NOTE_DRAFT, noteDraft);
        outState.putInt(STATE_SCROLL_Y, scroll == null ? pendingScrollY : scroll.getScrollY());
        outState.putBoolean(STATE_NOTE_FOCUS,
                noteField != null && noteField.hasFocus());
        outState.putInt(STATE_NOTE_SELECTION, noteField == null ? -1
                : Math.max(0, noteField.getSelectionStart()));
        outState.putInt(STATE_NOTE_SELECTION_END, noteField == null ? -1
                : Math.max(0, noteField.getSelectionEnd()));
        super.onSaveInstanceState(outState);
    }

    // -------------------------------------------------------------- data

    private void loadItem() {
        loadError = "";
        related = new JSONArray();
        libraryAttachments = new JSONArray();
        libraryNote = "";
        JSONObject stored = itemId == null ? null : LocalDb.get(this).item(itemId);
        if (stored == null) {
            loadError = "This paper is no longer in the library.";
            item = new JSONObject();
            favorite = false;
            readingStatus = "unread";
            priority = 0;
            savedNote = "";
            return;
        }
        item = Store.applyLocal(this, stored);
        favorite = item.optBoolean("is_favorite", false);
        readingStatus = item.optString("reading_status", "unread");
        priority = item.optInt("priority", 0);
        String note = Store.note(this, itemId);
        savedNote = note == null ? "" : note;
        libraryNote = savedNote;
        // Related: other live papers sharing a tag.
        Set<String> myTags = new java.util.HashSet<>();
        JSONArray tags = Ui.array(item, "tags");
        for (int i = 0; i < tags.length(); i++) {
            myTags.add(tags.optString(i).toLowerCase(Locale.ROOT));
        }
        for (JSONObject other : LocalDb.get(this).allItems()) {
            if (other.optString("id").equals(itemId)
                    || other.optBoolean("deleted", false)) {
                continue;
            }
            JSONArray otherTags = Ui.array(other, "tags");
            for (int i = 0; i < otherTags.length(); i++) {
                if (myTags.contains(otherTags.optString(i).toLowerCase(Locale.ROOT))) {
                    related.put(Store.applyLocal(this, other));
                    break;
                }
            }
        }
    }

    /** Capture a draft before a reload changes the saved-note baseline. */
    private void captureNoteDraft() {
        if (noteField == null) {
            return;
        }
        String current = noteField.getText().toString();
        noteDraft = current.equals(savedNote) ? null : current;
    }

    private void reloadAndRender() {
        captureNoteDraft();
        loadItem();
        // loadItem installed a new saved-note baseline; do not reinterpret
        // the old field as a draft a second time in render().
        skipNextNoteCapture = true;
        render();
    }

    private boolean missingRow() {
        loadError = "This paper is no longer in the library.";
        Ui.toast(this, "Could not save: " + loadError);
        return false;
    }

    /**
     * Write only the requested logical fields onto a freshly re-read row.
     * In particular, deleted is never accepted here: trash/restore has its
     * own setDeleted path. Tag writes first merge the complete overlay into
     * the fresh row, because both added_tags and edits.tags can re-apply.
     */
    private boolean persistFields(String... fields) {
        if (itemId == null) {
            return missingRow();
        }
        boolean mergeForTags = false;
        if (fields != null) {
            for (String field : fields) {
                if ("tags".equals(field)) {
                    mergeForTags = true;
                }
            }
        }
        if (mergeForTags && !Store.mergeOverlayIntoLibrary(this, itemId)) {
            return missingRow();
        }
        // Re-read after any overlay merge and immediately before the write.
        JSONObject stored = LocalDb.get(this).item(itemId);
        if (stored == null) {
            return missingRow();
        }
        if (fields != null) {
            for (String field : fields) {
                if ("deleted".equals(field)) {
                    continue;
                }
                try {
                    Object value;
                    if ("is_favorite".equals(field)) {
                        value = favorite;
                    } else if ("reading_status".equals(field)) {
                        value = readingStatus;
                    } else if ("priority".equals(field)) {
                        value = priority;
                    } else {
                        value = item.has(field) ? item.opt(field) : stored.opt(field);
                    }
                    if (value == null) {
                        stored.remove(field);
                    } else {
                        stored.put(field, value);
                    }
                } catch (JSONException ignored) {
                    // Copied JSON values always serialise.
                }
            }
            boolean hasCreators = false;
            boolean hasCreatorList = false;
            for (String field : fields) {
                hasCreators |= "creators".equals(field);
                hasCreatorList |= "creator_list".equals(field);
            }
            if (hasCreators && !hasCreatorList) {
                try {
                    stored.put("creator_list", Store.creatorList(Ui.str(item, "creators")));
                } catch (JSONException ignored) {
                    // A JSON array cannot fail to serialise.
                }
            }
        }
        try {
            LocalDb.get(this).update(itemId, stored);
        } catch (Exception e) {
            loadError = Ui.errorMessage(e);
            Ui.toastError(this, "Could not save: ", e);
            return false;
        }
        if (!mergeForTags && fields != null) {
            Store.clearOverlayFields(this, itemId, fields);
        }
        return true;
    }

    /** Reading and priority share one overlay entry, so write both fresh. */
    private boolean persistReading() {
        if (itemId == null) {
            return missingRow();
        }
        JSONObject stored = LocalDb.get(this).item(itemId);
        if (stored == null) {
            return missingRow();
        }
        try {
            stored.put("reading_status", readingStatus);
            stored.put("priority", priority);
            LocalDb.get(this).update(itemId, stored);
        } catch (Exception e) {
            loadError = Ui.errorMessage(e);
            Ui.toastError(this, "Could not save: ", e);
            return false;
        }
        Store.clearOverlayFields(this, itemId, "reading_status", "priority");
        return true;
    }

    // ------------------------------------------------------------ layout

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
        column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setPadding(Ui.dp(this, 16), Ui.dp(this, 14),
                Ui.dp(this, 16), Ui.dp(this, 48));
        scroll.addView(column);
        shell.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        shell.addView(Ui.bottomNav(this, theme, this, ""));
        setContentView(root);
        Ui.applyWindow(this, theme, shell, null);
        render();
    }

    private void render() {
        int oldScroll = scroll == null ? 0 : scroll.getScrollY();
        boolean restoreFocus = noteField != null && noteField.hasFocus();
        int selection = noteField == null ? 0
                : Math.max(0, noteField.getSelectionStart());
        int selectionEnd = noteField == null ? 0
                : Math.max(0, noteField.getSelectionEnd());
        if (!skipNextNoteCapture) {
            captureNoteDraft();
        }
        skipNextNoteCapture = false;
        noteField = null;
        column.removeAllViews();

        LinearLayout headingRow = new LinearLayout(this);
        headingRow.setOrientation(LinearLayout.HORIZONTAL);
        headingRow.setGravity(Gravity.CENTER_VERTICAL);
        headingRow.addView(Ui.iconButton(this, theme, "‹", "Back to library",
                v -> goLibrary()));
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
            finishRender(oldScroll, restoreFocus, selection, selectionEnd);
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

        // FILED IN is present even when the paper has no collection.
        column.addView(Ui.sectionLabel(this, theme, "FILED IN"), Ui.stacked(this, 18));
        JSONArray collectionNames = Ui.array(item, "collections");
        if (collectionNames.length() == 0) {
            column.addView(Ui.text(this, "Not filed in any collection", 14,
                    theme.textFaint, false), Ui.stacked(this, 6));
        } else {
            Ui.FlowLayout collectionFlow = new Ui.FlowLayout(this);
            for (int i = 0; i < collectionNames.length(); i++) {
                String name = collectionNames.optString(i);
                TextView chip = Ui.tagPill(this, theme, name + " ✕",
                        v -> removeCollection(name));
                chip.setMinHeight(Ui.dp(this, 48));
                chip.setMaxLines(2);
                chip.setEllipsize(null);
                chip.setContentDescription("Remove from collection " + name);
                collectionFlow.addView(chip);
            }
            column.addView(collectionFlow, Ui.stacked(this, 6));
        }
        column.addView(Ui.button(this, theme, "+ Add to collection",
                v -> showCollectionPicker()), Ui.stacked(this, 8));

        if (item.optBoolean("deleted", false)) {
            column.addView(Ui.text(this, "In Trash", 13, theme.accent, true),
                    Ui.stacked(this, 6));
        }

        TextView star = Ui.button(this, theme,
                favorite ? "★ Starred" : "☆ Star", false, favorite, v -> {
                    favorite = !favorite;
                    try {
                        item.put("is_favorite", favorite);
                    } catch (JSONException ignored) {
                        // A boolean cannot fail to serialise.
                    }
                    persistFields("is_favorite");
                    reloadAndRender();
                });
        star.setContentDescription(favorite
                ? "Starred, selected. Tap to unstar." : "Not starred. Tap to star.");
        Ui.markSelected(star, favorite, favorite ? "selected" : "not selected");
        column.addView(star, Ui.stacked(this, 14));

        // ABSTRACT
        column.addView(Ui.sectionLabel(this, theme, "ABSTRACT"), Ui.stacked(this, 20));
        String abstractText = Ui.str(item, "abstract_text");
        column.addView(Ui.text(this,
                abstractText.isEmpty() ? "No abstract recorded." : abstractText,
                14.5f, abstractText.isEmpty() ? theme.textFaint : theme.textMuted, false),
                Ui.stacked(this, 6));

        // READING: all controls, including Priority, wrap at narrow widths.
        column.addView(Ui.sectionLabel(this, theme, "READING"), Ui.stacked(this, 20));
        Ui.FlowLayout readingRow = new Ui.FlowLayout(this);
        String[][] states = {{"unread", "Unread"}, {"reading", "Reading"}, {"read", "Read"}};
        for (String[] state : states) {
            String value = state[0];
            boolean selected = value.equals(readingStatus);
            TextView button = Ui.button(this, theme, state[1],
                    false, selected, v -> {
                        readingStatus = value;
                        try {
                            item.put("reading_status", readingStatus);
                            item.put("priority", priority);
                        } catch (JSONException ignored) {
                            // Plain values cannot fail to serialise.
                        }
                        persistReading();
                        reloadAndRender();
                    });
            button.setContentDescription("Reading status: " + state[1]
                    + (selected ? ", selected" : ""));
            Ui.markSelected(button, selected, selected ? "selected" : "not selected");
            readingRow.addView(button);
        }
        String priorityLabel = priority <= 0 ? "Priority: none" : "Priority: P" + priority;
        boolean prioritySelected = priority > 0;
        TextView priorityView = Ui.button(this, theme, priorityLabel,
                false, prioritySelected, v -> {
                    priority = (priority + 1) % 4;
                    try {
                        item.put("reading_status", readingStatus);
                        item.put("priority", priority);
                    } catch (JSONException ignored) {
                        // Plain values cannot fail to serialise.
                    }
                    persistReading();
                    reloadAndRender();
                });
        priorityView.setContentDescription("Reading priority: "
                + (priority <= 0 ? "none" : "P" + priority)
                + (prioritySelected ? ", selected" : ""));
        Ui.markSelected(priorityView, prioritySelected,
                prioritySelected ? "selected" : "not selected");
        readingRow.addView(priorityView);
        column.addView(readingRow, Ui.stacked(this, 8));

        // TAGS
        column.addView(Ui.sectionLabel(this, theme, "TAGS"), Ui.stacked(this, 20));
        Ui.FlowLayout tagFlow = new Ui.FlowLayout(this);
        JSONArray tags = Ui.array(item, "tags");
        for (int i = 0; i < tags.length(); i++) {
            String tag = tags.optString(i);
            TextView pill = Ui.tagPill(this, theme, tag + " ✕",
                    v -> removeTag(tag));
            pill.setMinHeight(Ui.dp(this, 48));
            pill.setMaxLines(2);
            pill.setEllipsize(null);
            pill.setContentDescription("Remove tag " + tag);
            tagFlow.addView(pill);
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
                card.setMinimumHeight(Ui.dp(this, 48));
                card.setContentDescription("Open " + Ui.str(rel, "title"));
                card.addView(Ui.text(this, Ui.str(rel, "title"), 15, theme.text, true));
                String relMeta = Ui.join(" · ", Ui.str(rel, "creators"),
                        rel.isNull("year") ? "" : String.valueOf(rel.optInt("year")));
                if (!relMeta.isEmpty()) {
                    card.addView(Ui.text(this, relMeta, 13, theme.textMuted, false),
                            Ui.stacked(this, 3));
                }
                card.setClickable(true);
                card.setFocusable(true);
                card.setOnClickListener(v -> openItem(relId));
                column.addView(card, Ui.stacked(this, 8));
            }
        }

        // CITATION: short author-date; BIBLIOGRAPHY: full hanging reference;
        // BIBLATEX remains available as a separate, explicit format.
        column.addView(Ui.sectionLabel(this, theme, "CITATION"), Ui.stacked(this, 20));
        column.addView(referenceBlock(citationText(), false), Ui.stacked(this, 8));
        column.addView(Ui.sectionLabel(this, theme, "BIBLIOGRAPHY"), Ui.stacked(this, 16));
        column.addView(referenceBlock(bibliographyText(), true), Ui.stacked(this, 8));
        column.addView(Ui.sectionLabel(this, theme, "BIBLATEX"), Ui.stacked(this, 16));
        TextView biblatexView = referenceBlock(biblatex(), false);
        biblatexView.setTypeface(Typeface.MONOSPACE);
        column.addView(biblatexView, Ui.stacked(this, 8));
        Ui.FlowLayout copyRow = new Ui.FlowLayout(this);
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
            button.setTextSize(13);
            button.setSingleLine(false);
            button.setPadding(Ui.dp(this, 10), Ui.dp(this, 8),
                    Ui.dp(this, 10), Ui.dp(this, 8));
            copyRow.addView(button);
        }
        column.addView(copyRow, Ui.stacked(this, 10));

        // NOTES
        column.addView(Ui.sectionLabel(this, theme, "NOTES"), Ui.stacked(this, 20));
        column.addView(Ui.text(this, "Note", 13, theme.textMuted, true),
                Ui.stacked(this, 4));
        noteField = Ui.input(this, theme, "Write a note…", true);
        noteField.setContentDescription("Note");
        noteField.setText(noteDraft != null ? noteDraft : savedNote);
        column.addView(noteField, Ui.stacked(this, 8));
        LinearLayout noteRow = new LinearLayout(this);
        noteRow.setOrientation(LinearLayout.HORIZONTAL);
        noteRow.setGravity(Gravity.END);
        noteRow.addView(Ui.button(this, theme, "Save note", v -> saveNote()));
        column.addView(noteRow, Ui.stacked(this, 8));

        // ATTACHMENTS
        column.addView(Ui.sectionLabel(this, theme, "ATTACHMENTS"), Ui.stacked(this, 20));
        boolean anyAttachments = libraryAttachments.length() > 0
                || Store.attachments(this, itemId).length() > 0;
        if (!anyAttachments) {
            column.addView(Ui.text(this, "No attachments yet", 14,
                    theme.textFaint, false), Ui.stacked(this, 6));
        }
        for (int i = 0; i < libraryAttachments.length(); i++) {
            JSONObject attachment = libraryAttachments.optJSONObject(i);
            if (attachment == null) {
                continue;
            }
            String name = attachment.optString("filename", "attachment.pdf");
            column.addView(attachmentRow(name, true), Ui.stacked(this, 8));
        }
        JSONArray localAttachments = Store.attachments(this, itemId);
        for (int i = 0; i < localAttachments.length(); i++) {
            column.addView(attachmentRow(localAttachments.optString(i), false),
                    Ui.stacked(this, 8));
        }
        LinearLayout attachRow = new LinearLayout(this);
        attachRow.setOrientation(LinearLayout.HORIZONTAL);
        attachRow.setGravity(Gravity.END);
        attachRow.addView(Ui.button(this, theme, "+ Attach PDF", v -> pickPdf()));
        column.addView(attachRow, Ui.stacked(this, 10));

        // Delete / restore, on its own row below attachments.
        Ui.FlowLayout deleteRow = new Ui.FlowLayout(this);
        if (item.optBoolean("deleted", false)) {
            deleteRow.addView(Ui.button(this, theme, "Restore from Trash", v -> {
                LocalDb.get(this).setDeleted(
                        java.util.Collections.singletonList(itemId), false);
                Ui.toast(this, "Restored to the library.");
                launchLibrary();
            }));
            deleteRow.addView(Ui.destructiveButton(this, theme, "Delete forever",
                    v -> confirmPermanent()));
        } else {
            deleteRow.addView(Ui.destructiveButton(this, theme, "Delete",
                    v -> confirmDelete()));
        }
        column.addView(deleteRow, Ui.stacked(this, 26));
        finishRender(oldScroll, restoreFocus, selection, selectionEnd);
    }

    private void finishRender(int oldScroll, boolean restoreFocus, int selection,
                              int selectionEnd) {
        int targetScroll = pendingScrollY >= 0 ? pendingScrollY : oldScroll;
        pendingScrollY = -1;
        boolean focusNote = pendingNoteFocus || restoreFocus;
        int targetSelection = pendingNoteSelection >= 0 ? pendingNoteSelection : selection;
        int targetSelectionEnd = pendingNoteSelectionEnd >= 0
                ? pendingNoteSelectionEnd : selectionEnd;
        pendingNoteFocus = false;
        pendingNoteSelection = -1;
        pendingNoteSelectionEnd = -1;
        if (scroll == null) {
            return;
        }
        scroll.post(() -> {
            scroll.scrollTo(0, targetScroll);
            if (focusNote && noteField != null) {
                noteField.requestFocus();
                int end = noteField.length();
                int start = Math.max(0, Math.min(targetSelection, end));
                int endSelection = Math.max(start, Math.min(targetSelectionEnd, end));
                noteField.setSelection(start, endSelection);
            }
        });
    }

    private TextView referenceBlock(String value, boolean hangingIndent) {
        TextView view = Ui.text(this, value, 13, theme.text, false);
        view.setBackground(Ui.rounded(this, theme.codeBg, theme.border, 8));
        view.setPadding(Ui.dp(this, 14), Ui.dp(this, 12),
                Ui.dp(this, 14), Ui.dp(this, 12));
        if (hangingIndent && value.length() > 0) {
            SpannableString spanning = new SpannableString(value);
            spanning.setSpan(new LeadingMarginSpan.Standard(0, Ui.dp(this, 24)),
                    0, value.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            view.setText(spanning);
        }
        return view;
    }

    private LinearLayout attachmentRow(String name, boolean readOnly) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(Ui.dp(this, 48));
        row.setBackground(Ui.rounded(this, theme.cardBg, theme.border, 8));
        row.setPadding(Ui.dp(this, 14), Ui.dp(this, 8),
                Ui.dp(this, 8), Ui.dp(this, 8));
        TextView label = Ui.text(this, "▭  " + name + (readOnly
                ? " (backup, read-only)" : ""), 14, theme.textMuted, false);
        row.addView(label, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        if (!readOnly) {
            row.addView(Ui.button(this, theme, "Remove", v -> removeAttachment(name)));
        }
        return row;
    }

    // ------------------------------------------------------------ actions

    private boolean saveNote() {
        if (noteField == null || itemId == null
                || LocalDb.get(this).item(itemId) == null) {
            missingRow();
            reloadAndRender();
            return false;
        }
        String body = noteField.getText().toString();
        Store.setNote(this, itemId, body);
        savedNote = body;
        libraryNote = body;
        noteDraft = null;
        Ui.toast(this, "Note saved on this device.");
        return true;
    }

    private void showEdit() {
        JSONObject current = new JSONObject();
        try {
            current.put("id", itemId);
            current.put("title", Ui.str(item, "title"));
            current.put("creators", Ui.str(item, "creators"));
            current.put("year", item.isNull("year") ? JSONObject.NULL : item.optInt("year"));
            current.put("container_title", Ui.str(item, "container_title"));
            current.put("doi", Ui.str(item, "doi"));
            current.put("tags", Ui.array(item, "tags"));
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        Dialogs.showEdit(this, theme, current, itemId, fields -> {
            JSONArray names = fields.names();
            List<String> changed = new ArrayList<>();
            for (int i = 0; names != null && i < names.length(); i++) {
                String name = names.optString(i);
                Object oldValue = item.opt(name);
                Object newValue = fields.opt(name);
                if (!String.valueOf(oldValue).equals(String.valueOf(newValue))) {
                    changed.add(name);
                }
                try {
                    item.put(name, newValue);
                } catch (JSONException ignored) {
                    // Copied JSON values always serialise.
                }
            }
            boolean saved = persistFields(changed.toArray(new String[0]));
            reloadAndRender();
            if (saved) {
                Ui.toast(this, "Saved.");
            }
        });
    }

    private void showAddTag() {
        LinearLayout columnLayout = Ui.panelColumn(this);
        columnLayout.addView(Ui.text(this, "Add tag", 18, theme.text, true));
        EditText field = Ui.input(this, theme, "tag name", false);
        field.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                | android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        columnLayout.addView(field, Ui.stacked(this, 12));
        Ui.FlowLayout buttons = new Ui.FlowLayout(this);
        columnLayout.addView(buttons, Ui.stacked(this, 14));
        Dialog dialog = Ui.showPanel(this, theme, columnLayout);
        buttons.addView(Ui.button(this, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(this, theme, "Add tag", true, false, v -> {
            String tag = field.getText().toString().trim().replaceFirst("^#", "");
            if (tag.isEmpty()) {
                Ui.toast(this, "Type a tag name first.");
                return;
            }
            JSONArray tags = Ui.array(item, "tags");
            boolean present = false;
            for (int i = 0; i < tags.length(); i++) {
                if (tag.equalsIgnoreCase(tags.optString(i))) {
                    present = true;
                }
            }
            if (!present) {
                tags.put(tag);
                try {
                    item.put("tags", tags);
                } catch (JSONException ignored) {
                    // A string array cannot fail to serialise.
                }
                persistFields("tags");
            }
            dialog.dismiss();
            reloadAndRender();
        }));
    }

    private void removeTag(String tag) {
        JSONArray current = Ui.array(item, "tags");
        JSONArray remaining = new JSONArray();
        for (int i = 0; i < current.length(); i++) {
            if (!tag.equalsIgnoreCase(current.optString(i))) {
                remaining.put(current.optString(i));
            }
        }
        try {
            item.put("tags", remaining);
        } catch (JSONException ignored) {
            // A string array cannot fail to serialise.
        }
        boolean saved = persistFields("tags");
        reloadAndRender();
        if (saved) {
            Ui.toast(this, "Tag removed.");
        }
    }

    private String collectionEntry(JSONArray collections, String name) {
        for (int i = 0; i < collections.length(); i++) {
            if (name.equalsIgnoreCase(collections.optString(i))) {
                return collections.optString(i);
            }
        }
        return null;
    }

    private String existingCollection(String name) {
        for (String collection : Store.collections(this)) {
            if (name.equalsIgnoreCase(collection)) {
                return collection;
            }
        }
        return name.trim();
    }

    private void removeCollection(String name) {
        if (Store.setCollectionMembership(this, itemId, name, false)) {
            reloadAndRender();
            Ui.toast(this, "Removed from collection " + name + ".");
        } else {
            missingRow();
            reloadAndRender();
        }
    }

    private void showCollectionPicker() {
        LinearLayout content = Ui.panelColumn(this);
        content.addView(Ui.text(this, "Filed in collections", 18, theme.text, true));
        ScrollView choiceScroll = new ScrollView(this);
        LinearLayout choices = new LinearLayout(this);
        choices.setOrientation(LinearLayout.VERTICAL);
        choiceScroll.addView(choices);
        content.addView(choiceScroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(this, 300)));
        Ui.FlowLayout buttons = new Ui.FlowLayout(this);
        content.addView(buttons, Ui.stacked(this, 12));
        Dialog dialog = Ui.showPanel(this, theme, content);
        addCollectionChoices(choices, dialog);
        buttons.addView(Ui.button(this, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(this, theme, "New collection…", v -> {
            dialog.dismiss();
            Dialogs.prompt(this, theme, "New collection", "collection name", "Create",
                    value -> {
                        String name = existingCollection(value);
                        Store.addCollection(this, name);
                        if (Store.setCollectionMembership(this, itemId, name, true)) {
                            reloadAndRender();
                            Ui.toast(this, "Added to collection " + name + ".");
                        } else {
                            missingRow();
                            reloadAndRender();
                        }
                    });
        }));
    }

    private void addCollectionChoices(LinearLayout choices, Dialog dialog) {
        choices.removeAllViews();
        Set<String> names = new TreeSet<>(String.CASE_INSENSITIVE_ORDER);
        names.addAll(Store.collections(this));
        JSONArray current = Ui.array(item, "collections");
        for (int i = 0; i < current.length(); i++) {
            names.add(current.optString(i));
        }
        if (names.isEmpty()) {
            choices.addView(Ui.text(this, "No collections yet.", 14,
                    theme.textFaint, false));
            return;
        }
        for (String name : names) {
            String target = collectionEntry(current, name);
            boolean member = target != null;
            if (target == null) {
                target = name;
            }
            String collection = target;
            TextView row = Ui.button(this, theme, (member ? "✓  " : "") + name,
                    false, member, v -> {
                        if (Store.setCollectionMembership(this, itemId, collection, !member)) {
                            reloadAndRender();
                            addCollectionChoices(choices, dialog);
                            Ui.toast(this, (member ? "Removed from " : "Added to ")
                                    + collection + ".");
                        } else {
                            missingRow();
                            reloadAndRender();
                        }
                    });
            row.setContentDescription(name + (member ? ", filed" : ", not filed")
                    + ". Tap to toggle.");
            Ui.markSelected(row, member, member ? "selected" : "not selected");
            choices.addView(row, Ui.stacked(this, 6));
        }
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
        if (itemId == null || LocalDb.get(this).item(itemId) == null) {
            missingRow();
            reloadAndRender();
            return;
        }
        if (attachmentExists(name)) {
            Ui.toast(this, name + " is already attached.");
            return;
        }
        Store.addAttachment(this, itemId, name);
        reloadAndRender();
        Ui.toast(this, "Attached on this device only — the PDF is not copied "
                + "into the library yet.");
    }

    private boolean attachmentExists(String name) {
        JSONArray local = Store.attachments(this, itemId);
        for (int i = 0; i < local.length(); i++) {
            if (name.equals(local.optString(i))) {
                return true;
            }
        }
        for (int i = 0; i < libraryAttachments.length(); i++) {
            JSONObject attachment = libraryAttachments.optJSONObject(i);
            if (attachment != null && name.equals(
                    attachment.optString("filename", "attachment.pdf"))) {
                return true;
            }
        }
        return false;
    }

    private void removeAttachment(String name) {
        JSONObject all = Store.allAttachments(this);
        JSONArray names = all.optJSONArray(itemId);
        if (names == null) {
            return;
        }
        JSONArray remaining = new JSONArray();
        for (int i = 0; i < names.length(); i++) {
            if (!name.equals(names.optString(i))) {
                remaining.put(names.optString(i));
            }
        }
        try {
            if (remaining.length() == 0) {
                all.remove(itemId);
            } else {
                all.put(itemId, remaining);
            }
        } catch (JSONException ignored) {
            // A string array cannot fail to serialise.
        }
        Store.replaceAttachments(this, all);
        reloadAndRender();
        Ui.toast(this, "Attachment name removed.");
    }

    private void confirmDelete() {
        Dialogs.confirm(this, theme, "Move this paper to Trash?",
                "\u201c" + Ui.str(item, "title") + "\u201d will leave the library "
                        + "but stay in Trash on this device, where it can be "
                        + "restored or deleted forever.",
                "Move to Trash", true, () -> {
                    LocalDb.get(this).setDeleted(
                            java.util.Collections.singletonList(itemId), true);
                    Store.setPendingUndo(this,
                            java.util.Collections.singletonList(itemId));
                    launchLibrary();
                });
    }

    private void confirmPermanent() {
        Dialogs.confirm(this, theme, "Delete this paper forever?",
                "\u201c" + Ui.str(item, "title") + "\u201d will be permanently "
                        + "deleted from this device's library. This cannot be undone.",
                "Delete forever", true, () -> {
                    LocalDb.get(this).deletePermanently(
                            java.util.Collections.singletonList(itemId));
                    Ui.toast(this, "Permanently deleted.");
                    launchLibrary();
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

    /** Short citation: "Family, Given (Year). Title.". */
    private String citationText() {
        StringBuilder out = new StringBuilder();
        List<JSONObject> creators = creators();
        if (!creators.isEmpty()) {
            JSONObject creator = creators.get(0);
            String family = Ui.str(creator, "family_name");
            String given = Ui.str(creator, "given_name");
            out.append(family);
            if (!given.isEmpty()) {
                out.append(", ").append(given);
            }
            out.append(" ");
        }
        if (!item.isNull("year")) {
            out.append("(").append(item.optInt("year")).append("). ");
        }
        out.append(Ui.str(item, "title")).append(".");
        return out.toString();
    }

    /** Full bibliography: Authors (Year). Title. Venue. Type. DOI URL. */
    private String bibliographyText() {
        StringBuilder out = new StringBuilder();
        List<JSONObject> creators = creators();
        if (!creators.isEmpty()) {
            StringBuilder authors = new StringBuilder();
            for (JSONObject creator : creators) {
                if (authors.length() > 0) {
                    authors.append("; ");
                }
                authors.append(Ui.str(creator, "family_name"));
                String given = Ui.str(creator, "given_name");
                if (!given.isEmpty()) {
                    authors.append(", ").append(given);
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
        String type = Ui.typeLabel(Ui.str(item, "item_type"));
        if (!type.isEmpty()) {
            out.append(" ").append(type).append(".");
        }
        String doi = Ui.str(item, "doi");
        if (!doi.isEmpty()) {
            out.append(" ").append(doi.startsWith("http") ? doi
                    : "https://doi.org/" + doi);
        }
        return out.toString().trim();
    }

    // ------------------------------------------------------- dirty/nav

    private void withDirtyCheck(Runnable action) {
        if (noteField == null || loadError.length() > 0) {
            action.run();
            return;
        }
        String current = noteField.getText().toString();
        String stored = Store.note(this, itemId);
        String baseline = stored == null ? "" : stored;
        if (current.equals(baseline)) {
            noteDraft = null;
            action.run();
            return;
        }
        LinearLayout content = Ui.panelColumn(this);
        content.addView(Ui.text(this, "Discard unsaved note?", 19, theme.text, true));
        content.addView(Ui.text(this,
                "Your note has changes that have not been saved on this device.",
                14, theme.textMuted, false), Ui.stacked(this, 8));
        Ui.FlowLayout buttons = new Ui.FlowLayout(this);
        content.addView(buttons, Ui.stacked(this, 16));
        Dialog dialog = Ui.showPanel(this, theme, content);
        buttons.addView(Ui.button(this, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(this, theme, "Save note", true, false, v -> {
            if (saveNote()) {
                dialog.dismiss();
                action.run();
            }
        }));
        buttons.addView(Ui.destructiveButton(this, theme, "Discard", v -> {
            noteDraft = null;
            savedNote = baseline;
            if (noteField != null) {
                noteField.setText(baseline);
            }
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
        Dialogs.showPalette(this, theme, this);
    }

    @Override
    public void onAdd() {
        Dialogs.showAdd(this, theme, this);
    }

    @Override
    public void onImport() {
        Dialogs.showImport(this, theme, this);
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
        captureNoteDraft();
        if (scroll != null) {
            pendingScrollY = scroll.getScrollY();
        }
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
