package org.scholara.android;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;

/**
 * The Library screen: the desktop centre pane full-width, with the
 * desktop sidebar as a slide-over drawer (tap the logo badge). Data
 * comes from the Rust core read-only; device-local state (stars,
 * reading state, manual papers, deletions) is merged over it from
 * {@link Store}, which is why filtering/sorting/searching happen
 * here over the loaded page instead of per-keystroke JNI calls.
 */
public class MainActivity extends Activity
        implements Ui.TopBarHost, Dialogs.Host {

    private final Library library = new Library();
    private Theme theme;
    private String dbPath;
    private String loadError = "";

    /** Live papers (library + manual), local overlay applied. */
    private final List<JSONObject> items = new ArrayList<>();
    private final List<JSONObject> trashItems = new ArrayList<>();
    private JSONObject sidebar = new JSONObject();

    private String scopeKind = "all";
    private String scopeId = "";
    private String scopeTitle = "Library";
    private String sort = "newest";
    private String query = "";

    private TextView heading;
    private EditText searchBox;
    private LinearLayout listColumn;
    private final Map<String, TextView> sortButtons = new HashMap<>();
    private FrameLayout drawerLayer;
    private LinearLayout drawerColumn;
    private boolean drawerOpen = false;
    private boolean firstResume = true;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        theme = Theme.load(this);
        Ui.applyWindow(this, theme);
        dbPath = ensureSeedDatabase();
        buildUi();
        loadData();
        renderList();
        String initialQuery = getIntent().getStringExtra("query");
        if (initialQuery != null && !initialQuery.isEmpty()) {
            query = initialQuery;
            renderList();
        }
        // Screenshot/CI routing: `adb shell am start -n
        // org.scholara.android/.MainActivity --es screen sidebar`
        // (library|sidebar|details|add|palette|settings).
        String screen = getIntent().getStringExtra("screen");
        if (screen != null) {
            switch (screen) {
                case "sidebar":
                    openDrawer();
                    break;
                case "details":
                    if (!items.isEmpty()) {
                        openItem(items.get(0).optString("id"));
                    }
                    break;
                case "add":
                    onAdd();
                    break;
                case "palette":
                    onPalette();
                    break;
                case "settings":
                    openSettings();
                    break;
                default:
                    break;
            }
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        String newQuery = intent.getStringExtra("query");
        if (newQuery != null) {
            query = newQuery;
            renderList();
        }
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
            return;
        }
        // Returning from Details/Settings: stars, notes, manual
        // papers and deletions made there show up immediately.
        loadData();
        renderList();
    }

    @Override
    public void onBackPressed() {
        if (drawerOpen) {
            closeDrawer();
        } else {
            super.onBackPressed();
        }
    }

    // ------------------------------------------------------------ layout

    private void buildUi() {
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(theme.appBg);

        LinearLayout content = new LinearLayout(this);
        content.setOrientation(LinearLayout.VERTICAL);

        searchBox = Ui.input(this, theme,
                "Search all papers, authors, tags...", false);
        searchBox.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {
            }

            @Override
            public void onTextChanged(CharSequence s, int start, int before, int count) {
                query = s.toString().trim();
                renderList();
            }

            @Override
            public void afterTextChanged(Editable s) {
            }
        });
        content.addView(Ui.topBar(this, theme, this, searchBox));

        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.VERTICAL);
        header.setPadding(Ui.dp(this, 14), Ui.dp(this, 10), Ui.dp(this, 14), Ui.dp(this, 4));

        TextView tab = Ui.text(this, "Library", 13, theme.text, false);
        tab.setBackground(Ui.rounded(this, theme.cardActiveBg, 0, 6));
        tab.setPadding(Ui.dp(this, 12), Ui.dp(this, 6), Ui.dp(this, 12), Ui.dp(this, 6));
        tab.setClickable(true);
        tab.setOnClickListener(v -> setScope("all", "", "Library"));
        LinearLayout tabRow = new LinearLayout(this);
        tabRow.setOrientation(LinearLayout.HORIZONTAL);
        tabRow.addView(tab);
        header.addView(tabRow);

        LinearLayout titleRow = new LinearLayout(this);
        titleRow.setOrientation(LinearLayout.HORIZONTAL);
        titleRow.setGravity(Gravity.CENTER_VERTICAL);
        heading = Ui.text(this, "Library", 20, theme.text, true);
        titleRow.addView(heading, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        header.addView(titleRow, Ui.stacked(this, 10));

        LinearLayout sortRow = new LinearLayout(this);
        sortRow.setOrientation(LinearLayout.HORIZONTAL);
        sortRow.setGravity(Gravity.CENTER_VERTICAL);
        sortRow.addView(Ui.text(this, "Sort", 13, theme.textFaint, false));
        String[][] sorts = {
                {"newest", "Newest"}, {"oldest", "Oldest"},
                {"year", "Year ↓"}, {"az", "A–Z"}};
        for (String[] entry : sorts) {
            String key = entry[0];
            TextView button = Ui.button(this, theme, entry[1],
                    false, key.equals(sort), v -> {
                        sort = key;
                        refreshSortButtons();
                        renderList();
                    });
            button.setTextSize(12.5f);
            button.setPadding(Ui.dp(this, 6), Ui.dp(this, 7),
                    Ui.dp(this, 6), Ui.dp(this, 7));
            sortButtons.put(key, button);
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                    0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            params.leftMargin = Ui.dp(this, 6);
            sortRow.addView(button, params);
        }
        header.addView(sortRow, Ui.stacked(this, 8));
        content.addView(header);

        ScrollView scroll = new ScrollView(this);
        listColumn = new LinearLayout(this);
        listColumn.setOrientation(LinearLayout.VERTICAL);
        listColumn.setPadding(Ui.dp(this, 14), Ui.dp(this, 8),
                Ui.dp(this, 14), Ui.dp(this, 24));
        scroll.addView(listColumn);
        content.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        root.addView(content, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Drawer layer: dimmed scrim + the desktop sidebar.
        drawerLayer = new FrameLayout(this);
        drawerLayer.setVisibility(View.GONE);
        View scrim = new View(this);
        scrim.setBackgroundColor(0x99000000);
        scrim.setOnClickListener(v -> closeDrawer());
        drawerLayer.addView(scrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        ScrollView drawerScroll = new ScrollView(this);
        drawerScroll.setBackgroundColor(theme.panelBg);
        drawerColumn = new LinearLayout(this);
        drawerColumn.setOrientation(LinearLayout.VERTICAL);
        drawerColumn.setPadding(Ui.dp(this, 14), Ui.dp(this, 14),
                Ui.dp(this, 14), Ui.dp(this, 24));
        drawerScroll.addView(drawerColumn);
        int drawerWidth = Math.min(Ui.dp(this, 330),
                (int) (getResources().getDisplayMetrics().widthPixels * 0.86f));
        drawerLayer.addView(drawerScroll, new FrameLayout.LayoutParams(
                drawerWidth, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.START));
        root.addView(drawerLayer, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        setContentView(root);
    }

    private void refreshSortButtons() {
        for (Map.Entry<String, TextView> entry : sortButtons.entrySet()) {
            boolean selected = entry.getKey().equals(sort);
            entry.getValue().setBackground(Ui.rounded(this,
                    selected ? theme.cardActiveBg : theme.buttonBg,
                    selected ? theme.accent : 0, 7));
        }
    }

    // -------------------------------------------------------------- data

    /**
     * Copy the bundled seed library into internal storage. The file
     * is versioned ({@code library-v2.sqlite}) so installs holding
     * the alpha.7 seed get the enriched one instead of keeping the
     * old three-paper file forever.
     */
    private String ensureSeedDatabase() {
        File db = new File(getFilesDir(), "library-v2.sqlite");
        if (!db.exists()) {
            try (InputStream in = getAssets().open("seed/library.sqlite");
                 FileOutputStream out = new FileOutputStream(db)) {
                byte[] buffer = new byte[8192];
                int read;
                while ((read = in.read(buffer)) > 0) {
                    out.write(buffer, 0, read);
                }
            } catch (Exception e) {
                // The JNI query below surfaces the missing file as an error.
            }
        }
        return db.getAbsolutePath();
    }

    private void loadData() {
        items.clear();
        trashItems.clear();
        loadError = "";
        Set<String> hidden = Store.hidden(this);
        try {
            JSONObject all = new JSONObject(library.nativeQueryItems(dbPath,
                    "{\"scope\":\"all\",\"sort\":\"oldest\",\"limit\":200}"));
            if (all.has("error")) {
                loadError = all.optString("error");
            } else {
                JSONArray array = Ui.array(all, "items");
                for (int i = 0; i < array.length(); i++) {
                    JSONObject item = array.optJSONObject(i);
                    if (item == null || hidden.contains(item.optString("id"))) {
                        continue;
                    }
                    item.put("_seq", i);
                    items.add(Store.applyLocal(this, item));
                }
            }
            JSONObject trash = new JSONObject(library.nativeQueryItems(dbPath,
                    "{\"scope\":\"trash\",\"sort\":\"newest\",\"limit\":200}"));
            JSONArray trashArray = Ui.array(trash, "items");
            for (int i = 0; i < trashArray.length(); i++) {
                JSONObject item = trashArray.optJSONObject(i);
                if (item == null || hidden.contains(item.optString("id"))) {
                    continue;
                }
                item.put("_seq", i);
                trashItems.add(Store.applyLocal(this, item));
            }
            JSONObject parsedSidebar = new JSONObject(library.nativeSidebar(dbPath));
            if (!parsedSidebar.has("error")) {
                sidebar = parsedSidebar;
            }
        } catch (Exception e) {
            loadError = String.valueOf(e);
        }
        JSONArray manual = Store.manualItems(this);
        for (int i = 0; i < manual.length(); i++) {
            JSONObject item = manual.optJSONObject(i);
            if (item == null || hidden.contains(item.optString("id"))) {
                continue;
            }
            items.add(Store.applyLocal(this, item));
        }
    }

    // ------------------------------------------------------------- scopes

    private void setScope(String kind, String id, String title) {
        scopeKind = kind;
        scopeId = id;
        scopeTitle = title;
        closeDrawer();
        renderList();
    }

    /** Collection ids that count as "in" {@code rootId} (itself + descendants). */
    private Set<String> collectionSubtree(String rootId) {
        Map<String, String> parent = new HashMap<>();
        JSONArray collections = Ui.array(sidebar, "collections");
        for (int i = 0; i < collections.length(); i++) {
            JSONObject col = collections.optJSONObject(i);
            if (col != null) {
                parent.put(col.optString("id"), Ui.str(col, "parent_id"));
            }
        }
        Set<String> subtree = new HashSet<>();
        subtree.add(rootId);
        boolean grew = true;
        while (grew) {
            grew = false;
            for (Map.Entry<String, String> entry : parent.entrySet()) {
                if (subtree.contains(entry.getValue()) && subtree.add(entry.getKey())) {
                    grew = true;
                }
            }
        }
        return subtree;
    }

    private boolean inCollections(JSONObject item, Set<String> collectionIds) {
        JSONArray collections = Ui.array(item, "collections");
        for (int i = 0; i < collections.length(); i++) {
            if (collectionIds.contains(collections.optString(i))) {
                return true;
            }
        }
        return false;
    }

    private Set<String> idSet(JSONArray array) {
        Set<String> ids = new HashSet<>();
        for (int i = 0; i < array.length(); i++) {
            ids.add(array.optString(i));
        }
        return ids;
    }

    private List<JSONObject> scopedItems() {
        List<JSONObject> out = new ArrayList<>();
        switch (scopeKind) {
            case "trash":
                out.addAll(trashItems);
                break;
            case "favorites":
                for (JSONObject item : items) {
                    if (item.optBoolean("is_favorite", false)) {
                        out.add(item);
                    }
                }
                break;
            case "unfiled":
                for (JSONObject item : items) {
                    if (Ui.array(item, "collections").length() == 0) {
                        out.add(item);
                    }
                }
                break;
            case "queue":
                for (JSONObject item : items) {
                    String status = item.optString("reading_status", "unread");
                    if ("unread".equals(status) || "reading".equals(status)) {
                        out.add(item);
                    }
                }
                break;
            case "duplicates": {
                JSONObject duplicates = sidebar.optJSONObject("duplicates");
                Set<String> ids = duplicates == null
                        ? new HashSet<>() : idSet(Ui.array(duplicates, "item_ids"));
                for (JSONObject item : items) {
                    if (ids.contains(item.optString("id"))) {
                        out.add(item);
                    }
                }
                break;
            }
            case "collection":
            case "feed": {
                Set<String> subtree = collectionSubtree(scopeId);
                for (JSONObject item : items) {
                    if (inCollections(item, subtree)) {
                        out.add(item);
                    }
                }
                break;
            }
            case "tag":
                for (JSONObject item : items) {
                    JSONArray tags = Ui.array(item, "tags");
                    for (int i = 0; i < tags.length(); i++) {
                        if (scopeId.equalsIgnoreCase(tags.optString(i))) {
                            out.add(item);
                            break;
                        }
                    }
                }
                break;
            case "saved_search": {
                Set<String> ids = new HashSet<>();
                JSONArray searches = Ui.array(sidebar, "saved_searches");
                for (int i = 0; i < searches.length(); i++) {
                    JSONObject search = searches.optJSONObject(i);
                    if (search != null && scopeId.equals(search.optString("id"))) {
                        ids = idSet(Ui.array(search, "item_ids"));
                    }
                }
                for (JSONObject item : items) {
                    if (ids.contains(item.optString("id"))) {
                        out.add(item);
                    }
                }
                break;
            }
            default:
                out.addAll(items);
                break;
        }
        if (!query.isEmpty()) {
            String needle = query.toLowerCase(Locale.ROOT);
            List<JSONObject> filtered = new ArrayList<>();
            for (JSONObject item : out) {
                if (matches(item, needle)) {
                    filtered.add(item);
                }
            }
            out = filtered;
        }
        Collections.sort(out, comparator());
        return out;
    }

    private boolean matches(JSONObject item, String needle) {
        if (Ui.str(item, "title").toLowerCase(Locale.ROOT).contains(needle)
                || Ui.str(item, "creators").toLowerCase(Locale.ROOT).contains(needle)
                || Ui.str(item, "container_title").toLowerCase(Locale.ROOT).contains(needle)
                || Ui.typeLabel(Ui.str(item, "item_type")).contains(needle)) {
            return true;
        }
        if (!item.isNull("year") && String.valueOf(item.optInt("year")).contains(needle)) {
            return true;
        }
        JSONArray tags = Ui.array(item, "tags");
        for (int i = 0; i < tags.length(); i++) {
            if (tags.optString(i).toLowerCase(Locale.ROOT).contains(needle)) {
                return true;
            }
        }
        return false;
    }

    private Comparator<JSONObject> comparator() {
        return (a, b) -> {
            switch (sort) {
                case "oldest":
                    return Integer.compare(a.optInt("_seq"), b.optInt("_seq"));
                case "year": {
                    int byYear = Integer.compare(
                            b.isNull("year") ? 0 : b.optInt("year"),
                            a.isNull("year") ? 0 : a.optInt("year"));
                    return byYear != 0 ? byYear
                            : Integer.compare(b.optInt("_seq"), a.optInt("_seq"));
                }
                case "az":
                    return Ui.str(a, "title").toLowerCase(Locale.ROOT)
                            .compareTo(Ui.str(b, "title").toLowerCase(Locale.ROOT));
                default: // newest
                    return Integer.compare(b.optInt("_seq"), a.optInt("_seq"));
            }
        };
    }

    // -------------------------------------------------------------- list

    private void renderList() {
        if (listColumn == null) {
            return;
        }
        List<JSONObject> visible = scopedItems();
        heading.setText(scopeTitle + " · " + visible.size()
                + (visible.size() == 1 ? " paper" : " papers"));
        listColumn.removeAllViews();

        if (!loadError.isEmpty() && items.isEmpty()) {
            listColumn.addView(emptyState("Could not read the library.\n" + loadError));
            return;
        }
        if (visible.isEmpty()) {
            listColumn.addView(emptyState(emptyMessage()));
            return;
        }
        String selected = Store.selectedId(this);
        for (JSONObject item : visible) {
            listColumn.addView(card(item, item.optString("id").equals(selected)),
                    Ui.stacked(this, 10));
        }
    }

    private String emptyMessage() {
        if (!query.isEmpty()) {
            return "No papers match “" + query + "” in " + scopeTitle + ".";
        }
        switch (scopeKind) {
            case "favorites":
                return "No favorites yet. Tap ☆ on a paper to star it.";
            case "unfiled":
                return "Nothing unfiled — every paper is in a collection.";
            case "trash":
                return "The trash is empty.";
            case "queue":
                return "Reading queue is clear — everything is read.";
            case "duplicates":
                return "No duplicates found. Records sharing a DOI, ISBN or "
                        + "normalised title would appear here.";
            case "collection":
            case "feed":
                return "No papers filed here yet.";
            case "tag":
                return "No papers carry #" + scopeId + " yet.";
            case "saved_search":
                return "This saved search matches nothing right now.";
            default:
                return "No papers yet. Add one with + Add.";
        }
    }

    private TextView emptyState(String message) {
        TextView view = Ui.text(this, message, 15, theme.textMuted, false);
        view.setGravity(Gravity.CENTER);
        view.setPadding(Ui.dp(this, 20), Ui.dp(this, 48), Ui.dp(this, 20), Ui.dp(this, 20));
        return view;
    }

    /** One desktop paper card. */
    private View card(JSONObject item, boolean selected) {
        String id = item.optString("id");
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setBackground(Ui.rounded(this,
                selected ? theme.cardActiveBg : theme.cardBg,
                selected ? theme.accent : theme.border, 9));
        card.setPadding(Ui.dp(this, 14), Ui.dp(this, 12), Ui.dp(this, 14), Ui.dp(this, 12));
        card.setClickable(true);
        card.setOnClickListener(v -> openItem(id));

        LinearLayout titleRow = new LinearLayout(this);
        titleRow.setOrientation(LinearLayout.HORIZONTAL);
        titleRow.setGravity(Gravity.TOP);
        TextView title = Ui.text(this, Ui.str(item, "title"), 15.5f, theme.text, true);
        titleRow.addView(title, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        boolean favorite = item.optBoolean("is_favorite", false);
        TextView star = Ui.text(this, favorite ? "★" : "☆", 18,
                favorite ? theme.accent : theme.textFaint, false);
        star.setPadding(Ui.dp(this, 10), 0, 0, 0);
        star.setClickable(true);
        star.setContentDescription(favorite ? "Unstar" : "Star");
        star.setOnClickListener(v -> {
            Store.setFavorite(this, id, !favorite);
            loadData();
            renderList();
        });
        titleRow.addView(star);
        card.addView(titleRow);

        String meta = Ui.join(" · ",
                Ui.str(item, "creators"),
                item.isNull("year") ? "" : String.valueOf(item.optInt("year")),
                Ui.typeLabel(Ui.str(item, "item_type")));
        if (!meta.isEmpty()) {
            card.addView(Ui.text(this, meta, 13, theme.textMuted, false),
                    Ui.stacked(this, 4));
        }
        String venue = Ui.str(item, "container_title");
        if (!venue.isEmpty()) {
            card.addView(Ui.text(this, venue, 13, theme.textFaint, false),
                    Ui.stacked(this, 2));
        }

        LinearLayout bottom = new LinearLayout(this);
        bottom.setOrientation(LinearLayout.HORIZONTAL);
        bottom.setGravity(Gravity.CENTER_VERTICAL);
        Ui.FlowLayout tags = new Ui.FlowLayout(this);
        JSONArray tagArray = Ui.array(item, "tags");
        for (int i = 0; i < tagArray.length(); i++) {
            String tag = tagArray.optString(i);
            tags.addView(Ui.tagPill(this, theme, tag,
                    v -> setScope("tag", tag, "#" + tag)));
        }
        bottom.addView(tags, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        String status = Ui.capitalise(item.optString("reading_status", "unread"));
        int priority = item.optInt("priority", 0);
        String reading = priority > 0 ? status + " · P" + priority : status;
        TextView readingView = Ui.text(this, reading, 12,
                "read".equalsIgnoreCase(status) ? theme.textFaint : theme.tagText, false);
        readingView.setPadding(Ui.dp(this, 8), 0, 0, 0);
        bottom.addView(readingView);
        card.addView(bottom, Ui.stacked(this, 9));
        return card;
    }

    // ------------------------------------------------------------ drawer

    private void openDrawer() {
        buildDrawer();
        drawerLayer.setVisibility(View.VISIBLE);
        drawerOpen = true;
    }

    private void closeDrawer() {
        if (drawerLayer != null) {
            drawerLayer.setVisibility(View.GONE);
        }
        drawerOpen = false;
    }

    private int countFavorites() {
        int count = 0;
        for (JSONObject item : items) {
            if (item.optBoolean("is_favorite", false)) {
                count++;
            }
        }
        return count;
    }

    private int countUnfiled() {
        int count = 0;
        for (JSONObject item : items) {
            if (Ui.array(item, "collections").length() == 0) {
                count++;
            }
        }
        return count;
    }

    private int countQueue() {
        int count = 0;
        for (JSONObject item : items) {
            String status = item.optString("reading_status", "unread");
            if ("unread".equals(status) || "reading".equals(status)) {
                count++;
            }
        }
        return count;
    }

    private int countDuplicates() {
        JSONObject duplicates = sidebar.optJSONObject("duplicates");
        if (duplicates == null) {
            return 0;
        }
        Set<String> ids = idSet(Ui.array(duplicates, "item_ids"));
        int count = 0;
        for (JSONObject item : items) {
            if (ids.contains(item.optString("id"))) {
                count++;
            }
        }
        return count;
    }

    private void buildDrawer() {
        drawerColumn.removeAllViews();

        LinearLayout brand = new LinearLayout(this);
        brand.setOrientation(LinearLayout.HORIZONTAL);
        brand.setGravity(Gravity.CENTER_VERTICAL);
        brand.addView(Ui.logoBadge(this, theme, 38, v -> closeDrawer()),
                new LinearLayout.LayoutParams(Ui.dp(this, 38), Ui.dp(this, 38)));
        LinearLayout titles = new LinearLayout(this);
        titles.setOrientation(LinearLayout.VERTICAL);
        titles.setPadding(Ui.dp(this, 9), 0, 0, 0);
        titles.addView(Ui.text(this, "Scholara", 17, theme.text, true));
        titles.addView(Ui.text(this,
                "v" + Theme.VERSION + "\nlocal-first · " + theme.label,
                10, theme.textFaint, false));
        brand.addView(titles);
        drawerColumn.addView(brand);

        drawerColumn.addView(Ui.sectionLabel(this, theme, "LIBRARY"),
                Ui.stacked(this, 20));
        int duplicates = countDuplicates();
        drawerColumn.addView(drawerRow("≡", "All Papers", String.valueOf(items.size()),
                "all".equals(scopeKind), v -> setScope("all", "", "Library")),
                Ui.stacked(this, 8));
        drawerColumn.addView(drawerRow("☆", "Favorites", String.valueOf(countFavorites()),
                "favorites".equals(scopeKind),
                v -> setScope("favorites", "", "Favorites")), Ui.stacked(this, 2));
        drawerColumn.addView(drawerRow("▭", "Unfiled", String.valueOf(countUnfiled()),
                "unfiled".equals(scopeKind),
                v -> setScope("unfiled", "", "Unfiled")), Ui.stacked(this, 2));
        drawerColumn.addView(drawerRow("✕", "Trash", String.valueOf(trashItems.size()),
                "trash".equals(scopeKind),
                v -> setScope("trash", "", "Trash")), Ui.stacked(this, 2));
        drawerColumn.addView(drawerRow("☰", "Reading Queue", String.valueOf(countQueue()),
                "queue".equals(scopeKind),
                v -> setScope("queue", "", "Reading Queue")), Ui.stacked(this, 2));
        drawerColumn.addView(drawerRow("▦", "Duplicates",
                duplicates == 0 ? "—" : String.valueOf(duplicates),
                "duplicates".equals(scopeKind),
                v -> setScope("duplicates", "", "Duplicates")), Ui.stacked(this, 2));

        drawerColumn.addView(sectionHeader("COLLECTIONS",
                "Creating collections needs the writable Scholara core, "
                        + "which this Android alpha does not bundle yet."),
                Ui.stacked(this, 20));
        JSONArray collections = Ui.array(sidebar, "collections");
        if (collections.length() == 0) {
            drawerColumn.addView(drawerNote("No collections yet."), Ui.stacked(this, 6));
        }
        for (int i = 0; i < collections.length(); i++) {
            JSONObject col = collections.optJSONObject(i);
            if (col == null) {
                continue;
            }
            String colId = col.optString("id");
            String name = col.optString("name");
            Set<String> subtree = collectionSubtree(colId);
            int count = 0;
            for (JSONObject item : items) {
                if (inCollections(item, subtree)) {
                    count++;
                }
            }
            boolean nested = !Ui.str(col, "parent_id").isEmpty();
            drawerColumn.addView(drawerRow("›", (nested ? "    " : "") + name,
                    String.valueOf(count),
                    "collection".equals(scopeKind) && colId.equals(scopeId),
                    v -> setScope("collection", colId, name)), Ui.stacked(this, 2));
        }

        drawerColumn.addView(sectionHeader("SAVED SEARCHES",
                "Creating saved searches needs the writable Scholara core, "
                        + "which this Android alpha does not bundle yet."),
                Ui.stacked(this, 20));
        JSONArray searches = Ui.array(sidebar, "saved_searches");
        if (searches.length() == 0) {
            drawerColumn.addView(drawerNote("No saved searches yet."), Ui.stacked(this, 6));
        }
        for (int i = 0; i < searches.length(); i++) {
            JSONObject search = searches.optJSONObject(i);
            if (search == null) {
                continue;
            }
            String searchId = search.optString("id");
            String name = search.optString("name");
            Set<String> ids = idSet(Ui.array(search, "item_ids"));
            int count = 0;
            for (JSONObject item : items) {
                if (ids.contains(item.optString("id"))) {
                    count++;
                }
            }
            drawerColumn.addView(drawerRow("◎", name, String.valueOf(count),
                    "saved_search".equals(scopeKind) && searchId.equals(scopeId),
                    v -> setScope("saved_search", searchId, name)), Ui.stacked(this, 2));
        }

        drawerColumn.addView(sectionHeader("FEEDS",
                "Subscribing to a feed needs the writable Scholara core and "
                        + "network access, which this Android alpha does not "
                        + "bundle yet."),
                Ui.stacked(this, 20));
        JSONArray feeds = Ui.array(sidebar, "feeds");
        if (feeds.length() == 0) {
            drawerColumn.addView(drawerNote("No feeds yet."), Ui.stacked(this, 6));
        }
        for (int i = 0; i < feeds.length(); i++) {
            JSONObject feed = feeds.optJSONObject(i);
            if (feed == null) {
                continue;
            }
            String collectionId = feed.optString("collection_id");
            String name = feed.optString("name");
            Set<String> subtree = collectionSubtree(collectionId);
            int count = 0;
            for (JSONObject item : items) {
                if (inCollections(item, subtree)) {
                    count++;
                }
            }
            drawerColumn.addView(drawerRow("◉", name, String.valueOf(count),
                    "feed".equals(scopeKind) && collectionId.equals(scopeId),
                    v -> setScope("feed", collectionId, name)), Ui.stacked(this, 2));
        }

        drawerColumn.addView(Ui.sectionLabel(this, theme, "TAGS"), Ui.stacked(this, 20));
        Map<String, Integer> tagCounts = new HashMap<>();
        for (JSONObject item : items) {
            JSONArray tags = Ui.array(item, "tags");
            for (int i = 0; i < tags.length(); i++) {
                String tag = tags.optString(i);
                Integer count = tagCounts.get(tag);
                tagCounts.put(tag, count == null ? 1 : count + 1);
            }
        }
        if (tagCounts.isEmpty()) {
            drawerColumn.addView(drawerNote("No tags yet."), Ui.stacked(this, 6));
        } else {
            Ui.FlowLayout tagFlow = new Ui.FlowLayout(this);
            List<String> tagNames = new ArrayList<>(tagCounts.keySet());
            Collections.sort(tagNames, String.CASE_INSENSITIVE_ORDER);
            for (String tag : tagNames) {
                tagFlow.addView(Ui.tagPill(this, theme, tag,
                        v -> setScope("tag", tag, "#" + tag)));
            }
            drawerColumn.addView(tagFlow, Ui.stacked(this, 8));
        }

        drawerColumn.addView(Ui.sectionLabel(this, theme, "GROUP"), Ui.stacked(this, 20));
        LinearLayout group = new LinearLayout(this);
        group.setOrientation(LinearLayout.VERTICAL);
        group.setBackground(Ui.rounded(this, theme.cardBg, theme.border, 9));
        group.setPadding(Ui.dp(this, 14), Ui.dp(this, 12), Ui.dp(this, 14), Ui.dp(this, 12));
        group.addView(Ui.text(this, "Not set up", 15, theme.text, true));
        group.addView(Ui.text(this, "Open Sync to join a group", 13,
                theme.textMuted, false), Ui.stacked(this, 3));
        group.setClickable(true);
        group.setOnClickListener(v -> {
            closeDrawer();
            Dialogs.showSync(this, theme);
        });
        drawerColumn.addView(group, Ui.stacked(this, 8));
    }

    private View sectionHeader(String label, String plusMessage) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.addView(Ui.sectionLabel(this, theme, label), new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        TextView plus = Ui.text(this, "+", 18, theme.textMuted, false);
        plus.setPadding(Ui.dp(this, 10), 0, Ui.dp(this, 2), 0);
        plus.setClickable(true);
        plus.setContentDescription("Add " + label.toLowerCase(Locale.ROOT));
        plus.setOnClickListener(v -> Ui.toast(this, plusMessage));
        row.addView(plus);
        return row;
    }

    private TextView drawerNote(String message) {
        return Ui.text(this, message, 14, theme.textFaint, false);
    }

    private View drawerRow(String icon, String label, String count, boolean selected,
                           View.OnClickListener onClick) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        if (selected) {
            row.setBackground(Ui.rounded(this, theme.cardActiveBg, 0, 7));
        }
        row.setPadding(Ui.dp(this, 10), Ui.dp(this, 10), Ui.dp(this, 10), Ui.dp(this, 10));
        TextView iconView = Ui.text(this, icon, 15,
                selected ? theme.text : theme.textMuted, false);
        iconView.setGravity(Gravity.CENTER);
        row.addView(iconView, new LinearLayout.LayoutParams(
                Ui.dp(this, 26), ViewGroup.LayoutParams.WRAP_CONTENT));
        row.addView(Ui.text(this, label, 15,
                selected ? theme.text : theme.textMuted, selected),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        row.addView(Ui.text(this, count, 13, theme.textFaint, false));
        row.setClickable(true);
        row.setOnClickListener(onClick);
        return row;
    }

    // ------------------------------------------------------- host events

    @Override
    public void onLogo() {
        if (drawerOpen) {
            closeDrawer();
        } else {
            openDrawer();
        }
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
        // The library search field is already on this screen.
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
        scopeKind = "all";
        scopeId = "";
        scopeTitle = "Library";
        query = "";
        if (searchBox != null) {
            searchBox.setText("");
        }
        Store.setSelectedId(this, id);
        loadData();
        renderList();
    }

    @Override
    public void themeChanged() {
        recreate();
    }
}
