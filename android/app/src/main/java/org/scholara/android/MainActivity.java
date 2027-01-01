package org.scholara.android;

import android.app.Activity;
import android.content.pm.ApplicationInfo;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.text.Normalizer;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * The Library screen, mobile v3: hamburger + edge-swipe drawer
 * (Library / Collections / Saved Searches / Feeds / Tags / Group,
 * Settings in the footer), bottom navigation
 * (Library / Search / centre ＋ / Queue / Settings), and an empty
 * library on first launch — no example papers unless the labelled
 * demo action in Settings loads them.
 *
 * <p>Data is the phone's own writable SQLite library ({@link LocalDb});
 * delete really moves rows to Trash, restore/permanent-delete/empty
 * trash really mutate it, with confirmation and Undo. Tablet widths
 * get a permanent drawer (≥600dp) and a details pane (≥840dp) from
 * the same components.
 */
public class MainActivity extends Activity
        implements Ui.TopBarHost, Dialogs.Host {

    private static final int REQUEST_IMPORT_FILE = 51;
    private static final int LIST_RENDER_CAP = 200;
    private static final long SEARCH_DEBOUNCE_MS = 150;

    private static final String STATE_SCOPE_KIND = "scopeKind";
    private static final String STATE_SCOPE_ID = "scopeId";
    private static final String STATE_SCOPE_TITLE = "scopeTitle";
    private static final String STATE_QUERY = "query";
    private static final String STATE_SEARCH_ACTIVE = "searchActive";
    private static final String STATE_SORT = "sort";
    private static final String STATE_SELECTED = "selectedIds";
    private static final String STATE_DRAWER_OPEN = "drawerOpen";
    private static final String STATE_PERMANENT_DRAWER_VISIBLE = "permanentDrawerVisible";

    private Theme theme;
    private Ui.EdgeSwipeLayout root;
    private final List<JSONObject> items = new ArrayList<>();
    private final List<JSONObject> trashItems = new ArrayList<>();

    private String scopeKind = "all";
    private String scopeId = "";
    private String scopeTitle = "Library";
    private String sort = "newest";
    private String query = "";
    private boolean searchActive = false;
    private boolean drawerOpen = false;
    private boolean permanentDrawerVisible = true;
    private boolean firstResume = true;
    private boolean restoringSearchText = false;
    private final Set<String> selected = new LinkedHashSet<>();

    private Handler searchHandler;
    private final ExecutorService importExecutor = Executors.newSingleThreadExecutor();
    private TextView heading;
    private EditText searchBox;
    private LinearLayout searchRow;
    private LinearLayout topBar;
    private LinearLayout headerColumn;
    private LinearLayout listColumn;
    private LinearLayout detailPane;
    private LinearLayout bottomNavHost;
    private LinearLayout shell;
    private ScrollView drawerScroll;
    private FrameLayout drawerLayer;
    private LinearLayout drawerColumn;
    private final Map<String, TextView> sortButtons = new HashMap<>();

    private boolean permanentDrawer() {
        return Ui.widthDp(this) >= 600;
    }

    private boolean widePanes() {
        return Ui.widthDp(this) >= 840;
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        searchHandler = new Handler(Looper.getMainLooper());
        theme = Theme.load(this);
        restoreInstanceState(savedInstanceState);
        if (isDebuggable()) {
            // CI screenshot routing may pin a built-in theme for one launch.
            // Release builds never honour this external-intent extra.
            String themeExtra = getIntent().getStringExtra("theme");
            if ("parchment".equals(themeExtra)) {
                theme = Theme.parchment();
            } else if ("midnight".equals(themeExtra)) {
                theme = Theme.midnight();
            } else if ("ink".equals(themeExtra)) {
                theme = Theme.ink();
            }
        }
        Store.migrateManualItems(this);
        if (isDebuggable() && "1".equals(getIntent().getStringExtra("demo"))) {
            // Demo seeding is deliberately debug/CI-only.
            ExampleLibrary.load(this);
        }
        buildUi();
        loadData();
        renderAll();
        if (drawerOpen && !permanentDrawer()) {
            openDrawer();
        }
        String initialQuery = getIntent().getStringExtra("query");
        if (initialQuery != null) {
            showIntentQuery(initialQuery);
        }
        if ("import".equals(getIntent().getStringExtra("action"))) {
            onImport();
        }
        routeScreen(getIntent().getStringExtra("screen"));
        Updates.autoCheck(this, theme);
    }

    /**
     * Search tab from Detail/Settings: reset to Library scope, clear any
     * stale search text, then show the search box focused with keyboard.
     */
    private void showIntentQuery(String intentQuery) {
        scopeKind = "all";
        scopeId = "";
        scopeTitle = "Library";
        selected.clear();
        query = intentQuery == null ? "" : intentQuery.trim();
        searchActive = true;
        setSearchBoxTextSilently(query);
        closeDrawer();
        renderAll();
        focusSearch();
    }

    private boolean isDebuggable() {
        return (getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0;
    }

    private void restoreInstanceState(Bundle state) {
        if (state == null) {
            return;
        }
        scopeKind = state.getString(STATE_SCOPE_KIND, "all");
        scopeId = state.getString(STATE_SCOPE_ID, "");
        scopeTitle = state.getString(STATE_SCOPE_TITLE, "Library");
        query = state.getString(STATE_QUERY, "");
        searchActive = state.getBoolean(STATE_SEARCH_ACTIVE, false);
        sort = state.getString(STATE_SORT, "newest");
        drawerOpen = state.getBoolean(STATE_DRAWER_OPEN, false);
        permanentDrawerVisible = state.getBoolean(
                STATE_PERMANENT_DRAWER_VISIBLE, true);
        ArrayList<String> ids = state.getStringArrayList(STATE_SELECTED);
        if (ids != null) {
            selected.addAll(ids);
        }
    }

    @Override
    protected void onSaveInstanceState(Bundle outState) {
        outState.putString(STATE_SCOPE_KIND, scopeKind);
        outState.putString(STATE_SCOPE_ID, scopeId);
        outState.putString(STATE_SCOPE_TITLE, scopeTitle);
        outState.putString(STATE_QUERY, query);
        outState.putBoolean(STATE_SEARCH_ACTIVE, searchActive);
        outState.putString(STATE_SORT, sort);
        outState.putStringArrayList(STATE_SELECTED, new ArrayList<>(selected));
        outState.putBoolean(STATE_DRAWER_OPEN, drawerOpen);
        outState.putBoolean(STATE_PERMANENT_DRAWER_VISIBLE, permanentDrawerVisible);
        super.onSaveInstanceState(outState);
    }

    @Override
    protected void onDestroy() {
        if (searchHandler != null) {
            searchHandler.removeCallbacksAndMessages(null);
        }
        importExecutor.shutdownNow();
        super.onDestroy();
    }

    private void routeScreen(String screen) {
        if (screen == null) {
            return;
        }
        // Only library/queue are harmless internal navigation in release.
        // query and action=import are handled separately below. Every other
        // screen extra can trigger network, insertion, navigation, or demo UI
        // and is therefore restricted to debuggable CI/screenshot builds;
        // an external app can target this exported activity directly.
        if (!isDebuggable() && !"library".equals(screen) && !"queue".equals(screen)) {
            return;
        }
        switch (screen) {
            case "library":
                onLibrary();
                break;
            case "sidebar":
            case "drawer":
                openDrawer();
                break;
            case "details":
                if (!items.isEmpty()) {
                    openItem(items.get(0).optString("id"));
                }
                break;
            case "delete":
                if (!items.isEmpty()) {
                    Intent intent = new Intent(this, DetailActivity.class);
                    intent.putExtra("itemId", items.get(0).optString("id"));
                    intent.putExtra("confirmDelete", "1");
                    startActivity(intent);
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
            case "backup":
                showBackup();
                break;
            case "settings-updates": {
                Intent intent = new Intent(this, SettingsActivity.class);
                intent.putExtra("focus", "updates");
                startActivity(intent);
                break;
            }
            case "theme-editor":
                showThemeEditor(null);
                break;
            case "search":
                onSearch();
                break;
            case "queue":
                onQueue();
                break;
            case "trash":
                setScope("trash", "", "Trash");
                break;
            case "select-all":
                // CI screenshot routing: every visible paper ticked, so
                // the Select all / Deselect all row is on screen.
                for (JSONObject item : scopedItems()) {
                    selected.add(item.optString("id"));
                }
                renderAll();
                break;
            case "doi":
                fetchDoiForScreenshot();
                break;
            default:
                break;
        }
    }

    /**
     * CI screenshot routing only: really fetch the Attention Is All You
     * Need DOI through the same Metadata path the Add dialog uses,
     * insert it (or open the existing copy), and show its details.
     */
    private void fetchDoiForScreenshot() {
        String doi = "10.48550/arXiv.1706.03762";
        JSONObject duplicate = Metadata.findDuplicate(this, "DOI", doi);
        if (duplicate != null) {
            openItem(duplicate.optString("id"));
            return;
        }
        Metadata.fetch("DOI", doi, new Metadata.Callback() {
            @Override
            public void onFetched(MobileLogic.FetchedPaper paper) {
                if (isFinishing() || isDestroyed()) {
                    return;
                }
                String id = Dialogs.addFetched(MainActivity.this, paper);
                loadData();
                renderAll();
                openItem(id);
            }

            @Override
            public void onError(String message) {
                if (!isFinishing() && !isDestroyed()) {
                    Ui.toast(MainActivity.this, Ui.errorMessage(
                            new Exception(message == null ? "Metadata fetch failed" : message)));
                }
            }
        });
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        String newQuery = intent.getStringExtra("query");
        if (newQuery != null) {
            showIntentQuery(newQuery);
        }
        // This is navigation only, not a data mutation, so it remains safe
        // in release even though it can also arrive from an external intent.
        if ("import".equals(intent.getStringExtra("action"))) {
            onImport();
        }
        String screen = intent.getStringExtra("screen");
        if ("library".equals(screen)) {
            onLibrary();
        } else if ("queue".equals(screen)) {
            onQueue();
        } else if (screen != null) {
            // routeScreen applies the debuggable gate to every dangerous
            // screen value, including screenshot/demo actions.
            routeScreen(screen);
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (firstResume) {
            // Skip the palette check on first resume: a debuggable
            // screenshot theme pin intentionally differs from the saved
            // theme and must not recreate-loop.
            firstResume = false;
            return;
        }
        Theme loadedTheme = Theme.load(this);
        if (!loadedTheme.paletteHash().equals(theme.paletteHash())) {
            // Compare colours as well as identity: a same-name custom theme
            // edit must refresh an existing MainActivity.
            recreate();
            return;
        }
        loadData();
        renderAll();
        List<String> undoIds = Store.takePendingUndo(this);
        if (!undoIds.isEmpty()) {
            showUndo(undoIds, "Moved to Trash.");
        }
    }

    @Override
    public void onBackPressed() {
        if (drawerOpen && !permanentDrawer()) {
            closeDrawer();
        } else if (!selected.isEmpty()) {
            selected.clear();
            renderAll();
        } else if (searchActive || !"all".equals(scopeKind)) {
            // Back from Queue/Trash/a collection/search goes home
            // (Library) first; only home itself exits.
            onLibrary();
        } else {
            super.onBackPressed();
        }
    }

    // ------------------------------------------------------------ layout

    private void buildUi() {
        root = new Ui.EdgeSwipeLayout(this);
        // Bar colour behind the system bars; the shell (app colour)
        // is padded inside the safe area by Ui.applyWindow, while
        // the drawer overlay paints full-height over both.
        root.setBackgroundColor(theme.barBg);
        root.setOnEdgeSwipe(() -> {
            if (!permanentDrawer()) {
                openDrawer();
            }
        });
        root.setOnSwipeClose(this::closeDrawer);
        root.setDrawerOpen(drawerOpen && !permanentDrawer());

        shell = new LinearLayout(this);
        shell.setOrientation(LinearLayout.VERTICAL);
        shell.setBackgroundColor(theme.appBg);
        topBar = Ui.topBar(this, theme, this);
        shell.addView(topBar);

        searchRow = new LinearLayout(this);
        searchRow.setOrientation(LinearLayout.HORIZONTAL);
        searchRow.setBackgroundColor(theme.barBg);
        searchRow.setPadding(Ui.dp(this, 14), Ui.dp(this, 2),
                Ui.dp(this, 14), Ui.dp(this, 10));
        searchBox = Ui.input(this, theme,
                "Search title, authors, tags, DOI…", false);
        // Restore before installing the watcher, so rotation cannot trigger
        // a render loop or overwrite the saved query with an empty string.
        setSearchBoxTextSilently(query);
        searchBox.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {
            }

            @Override
            public void onTextChanged(CharSequence s, int start, int before, int count) {
                if (restoringSearchText) {
                    return;
                }
                query = s.toString().trim();
                pruneSelectionToVisible();
                if (searchHandler != null) {
                    searchHandler.removeCallbacksAndMessages(null);
                    searchHandler.postDelayed(MainActivity.this::renderAfterSearchChange,
                            SEARCH_DEBOUNCE_MS);
                }
            }

            @Override
            public void afterTextChanged(Editable s) {
            }
        });
        searchRow.addView(searchBox, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        shell.addView(searchRow);

        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.HORIZONTAL);

        drawerColumn = new LinearLayout(this);
        drawerColumn.setOrientation(LinearLayout.VERTICAL);
        drawerColumn.setPadding(Ui.dp(this, 14), Ui.dp(this, 14),
                Ui.dp(this, 14), Ui.dp(this, 20));
        drawerScroll = new ScrollView(this);
        drawerScroll.setBackground(Ui.drawerBackground(this, theme));
        drawerScroll.setElevation(Ui.dp(this, 16));
        drawerScroll.setVerticalScrollBarEnabled(false);
        drawerScroll.addView(drawerColumn);
        if (permanentDrawer()) {
            drawerScroll.setVisibility(permanentDrawerVisible
                    ? View.VISIBLE : View.GONE);
            body.addView(drawerScroll, new LinearLayout.LayoutParams(
                    Ui.dp(this, 240), ViewGroup.LayoutParams.MATCH_PARENT));
        }

        LinearLayout centre = new LinearLayout(this);
        centre.setOrientation(LinearLayout.VERTICAL);
        headerColumn = new LinearLayout(this);
        headerColumn.setOrientation(LinearLayout.VERTICAL);
        headerColumn.setPadding(Ui.dp(this, 16), Ui.dp(this, 10),
                Ui.dp(this, 16), Ui.dp(this, 4));
        centre.addView(headerColumn);
        ScrollView scroll = new ScrollView(this);
        scroll.setVerticalScrollBarEnabled(false);
        listColumn = new LinearLayout(this);
        listColumn.setOrientation(LinearLayout.VERTICAL);
        listColumn.setPadding(Ui.dp(this, 16), Ui.dp(this, 8),
                Ui.dp(this, 16), Ui.dp(this, 24));
        scroll.addView(listColumn);
        centre.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        body.addView(centre, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.MATCH_PARENT, 1f));

        if (widePanes()) {
            ScrollView detailScroll = new ScrollView(this);
            detailScroll.setVerticalScrollBarEnabled(false);
            detailScroll.setBackgroundColor(theme.panelBg);
            detailPane = new LinearLayout(this);
            detailPane.setOrientation(LinearLayout.VERTICAL);
            detailPane.setPadding(Ui.dp(this, 16), Ui.dp(this, 14),
                    Ui.dp(this, 16), Ui.dp(this, 24));
            detailScroll.addView(detailPane);
            body.addView(detailScroll, new LinearLayout.LayoutParams(
                    Ui.dp(this, 320), ViewGroup.LayoutParams.MATCH_PARENT));
        }
        shell.addView(body, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        bottomNavHost = new LinearLayout(this);
        bottomNavHost.setOrientation(LinearLayout.VERTICAL);
        shell.addView(bottomNavHost);

        root.addView(shell, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        if (!permanentDrawer()) {
            drawerLayer = new FrameLayout(this);
            drawerLayer.setVisibility(View.GONE);
            View scrim = new View(this);
            scrim.setBackgroundColor(0x99000000);
            scrim.setContentDescription("Close navigation drawer");
            scrim.setOnClickListener(v -> closeDrawer());
            drawerLayer.addView(scrim, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT));
            int drawerWidth = Math.min(Ui.dp(this, 320),
                    (int) (getResources().getDisplayMetrics().widthPixels * 0.85f));
            drawerLayer.addView(drawerScroll, new FrameLayout.LayoutParams(
                    drawerWidth, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.START));
            root.addView(drawerLayer, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT));
        }

        setContentView(root);
        Ui.applyWindow(this, theme, shell, (left, top, right, bottom) -> {
            // The overlay drawer is full-height; pad only its content
            // clear of the status/navigation bars. The permanent
            // tablet drawer already sits inside the padded shell.
            if (drawerScroll != null) {
                if (permanentDrawer()) {
                    drawerScroll.setPadding(0, 0, 0, 0);
                } else {
                    drawerScroll.setPadding(0, top, 0, bottom);
                }
            }
        });
    }

    private void renderAll() {
        pruneSelectionToVisible();
        searchRow.setVisibility(searchActive ? View.VISIBLE : View.GONE);
        renderHeader();
        renderList();
        renderDrawer();
        renderDetailPane();
        bottomNavHost.removeAllViews();
        String active = searchActive ? "search"
                : "queue".equals(scopeKind) ? "queue"
                : "all".equals(scopeKind) ? "library" : "";
        bottomNavHost.addView(Ui.bottomNav(this, theme, this, active));
    }

    private void renderHeader() {
        updateTopBarActions();
        headerColumn.removeAllViews();
        sortButtons.clear();
        if (!selected.isEmpty()) {
            LinearLayout bar = new LinearLayout(this);
            bar.setOrientation(LinearLayout.HORIZONTAL);
            bar.setGravity(Gravity.CENTER_VERTICAL);
            bar.addView(Ui.iconButton(this, theme, "✕", "Clear selection", v -> {
                selected.clear();
                renderAll();
            }));
            TextView count = Ui.oneLine(Ui.text(this, selected.size() + " selected",
                    16, theme.text, true), 1);
            bar.addView(count, new LinearLayout.LayoutParams(
                    0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            if ("trash".equals(scopeKind)) {
                bar.addView(Ui.button(this, theme, "Restore", v -> restoreSelected()));
                bar.addView(Ui.destructiveButton(this, theme, "Delete forever",
                        v -> confirmPermanent(new ArrayList<>(selected))),
                        Ui.wrap(this, 8, 0));
            } else {
                bar.addView(Ui.destructiveButton(this, theme, "Move to Trash",
                        v -> confirmTrash(new ArrayList<>(selected))));
            }
            headerColumn.addView(bar);
            LinearLayout selectRow = new LinearLayout(this);
            selectRow.setOrientation(LinearLayout.HORIZONTAL);
            selectRow.setGravity(Gravity.CENTER_VERTICAL);
            List<JSONObject> visible = scopedItems();
            boolean allSelected = !visible.isEmpty();
            for (JSONObject item : visible) {
                if (!selected.contains(item.optString("id"))) {
                    allSelected = false;
                    break;
                }
            }
            selectRow.addView(Ui.button(this, theme, "Select all",
                    false, allSelected, v -> {
                        for (JSONObject item : scopedItems()) {
                            selected.add(item.optString("id"));
                        }
                        renderAll();
                    }), new LinearLayout.LayoutParams(0,
                    ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            TextView deselect = Ui.button(this, theme, "Deselect all", v -> {
                selected.clear();
                renderAll();
            });
            LinearLayout.LayoutParams deselectParams = new LinearLayout.LayoutParams(
                    0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            deselectParams.leftMargin = Ui.dp(this, 8);
            selectRow.addView(deselect, deselectParams);
            headerColumn.addView(selectRow, Ui.stacked(this, 8));
            return;
        }

        heading = Ui.oneLine(Ui.text(this, scopeTitle, 20, theme.text, true), 1);
        headerColumn.addView(heading);

        HorizontalScrollView sortScroll = new HorizontalScrollView(this);
        sortScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout sortRow = new LinearLayout(this);
        sortRow.setOrientation(LinearLayout.HORIZONTAL);
        sortRow.setGravity(Gravity.CENTER_VERTICAL);
        TextView sortLabel = Ui.text(this, "Sort", 13, theme.textFaint, false);
        sortLabel.setIncludeFontPadding(true);
        sortLabel.setGravity(Gravity.CENTER_VERTICAL);
        sortLabel.setMinHeight(Ui.dp(this, 48));
        sortRow.addView(sortLabel, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT));
        String[][] sorts = {
                {"newest", "Newest"}, {"oldest", "Oldest"},
                {"year", "Year ↓"}, {"az", "A–Z"}};
        for (String[] entry : sorts) {
            String key = entry[0];
            TextView button = Ui.sortChip(this, theme, entry[1],
                    key.equals(sort), v -> {
                        sort = key;
                        renderAll();
                    });
            sortButtons.put(key, button);
            LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT);
            params.leftMargin = Ui.dp(this, 8);
            sortRow.addView(button, params);
        }
        sortScroll.addView(sortRow);
        headerColumn.addView(sortScroll, Ui.stacked(this, 8));

        if ("trash".equals(scopeKind) && !trashItems.isEmpty()) {
            LinearLayout trashRow = new LinearLayout(this);
            trashRow.setOrientation(LinearLayout.HORIZONTAL);
            trashRow.setGravity(Gravity.END);
            trashRow.addView(Ui.destructiveButton(this, theme, "Empty Trash", v ->
                    Dialogs.confirm(this, theme, "Empty Trash?",
                            "Every paper in Trash will be permanently deleted "
                                    + "from this device. This cannot be undone.",
                            "Empty Trash", () -> {
                                int removed = LocalDb.get(this).emptyTrash();
                                selected.clear();
                                loadData();
                                renderAll();
                                Ui.toast(this, "Permanently deleted " + removed
                                        + (removed == 1 ? " paper." : " papers."));
                            })));
            headerColumn.addView(trashRow, Ui.stacked(this, 8));
        }
    }

    // -------------------------------------------------------------- data

    private void loadData() {
        items.clear();
        trashItems.clear();
        for (JSONObject item : LocalDb.get(this).allItems()) {
            JSONObject merged = Store.applyLocal(this, item);
            if (merged.optBoolean("deleted", false)) {
                trashItems.add(merged);
            } else {
                items.add(merged);
            }
        }
        selected.retainAll(allIds());
    }

    private Set<String> allIds() {
        Set<String> ids = new HashSet<>();
        for (JSONObject item : items) {
            ids.add(item.optString("id"));
        }
        for (JSONObject item : trashItems) {
            ids.add(item.optString("id"));
        }
        return ids;
    }

    // ------------------------------------------------------------- scopes

    private void setScope(String kind, String id, String title) {
        setScope(kind, id, title, false);
    }

    private void setScope(String kind, String id, String title, boolean searchChange) {
        if (!searchChange) {
            // A scope change must never leave an invisible query filtering
            // Queue, Trash, collections, tags, or saved searches.
            query = "";
            searchActive = false;
            setSearchBoxTextSilently("");
            if (searchHandler != null) {
                searchHandler.removeCallbacksAndMessages(null);
            }
        }
        scopeKind = kind;
        scopeId = id;
        scopeTitle = title;
        selected.clear();
        closeDrawer();
        renderAll();
    }

    private void setSearchBoxTextSilently(String value) {
        if (searchBox == null) {
            return;
        }
        restoringSearchText = true;
        searchBox.setText(value == null ? "" : value);
        restoringSearchText = false;
    }

    private void renderAfterSearchChange() {
        if (isFinishing() || isDestroyed() || listColumn == null) {
            return;
        }
        pruneSelectionToVisible();
        renderHeader();
        renderList();
    }

    private void focusSearch() {
        if (searchBox == null) {
            return;
        }
        searchBox.requestFocus();
        searchBox.post(() -> {
            if (isFinishing() || isDestroyed()) {
                return;
            }
            InputMethodManager keyboard = (InputMethodManager)
                    getSystemService(INPUT_METHOD_SERVICE);
            if (keyboard != null) {
                keyboard.showSoftInput(searchBox, InputMethodManager.SHOW_IMPLICIT);
            }
        });
    }

    private void pruneSelectionToVisible() {
        if (selected.isEmpty()) {
            return;
        }
        Set<String> visibleIds = new HashSet<>();
        for (JSONObject item : scopedItems()) {
            visibleIds.add(item.optString("id"));
        }
        selected.retainAll(visibleIds);
    }

    private void updateTopBarActions() {
        if (topBar == null) {
            return;
        }
        boolean selecting = !selected.isEmpty();
        setTopBarActionVisibility(topBar, "Add paper", !selecting);
        setTopBarActionVisibility(topBar, "Search", !selecting);
        setTopBarActionVisibility(topBar, "More actions", !selecting);
    }

    private void setTopBarActionVisibility(View view, String description,
                                           boolean visible) {
        CharSequence contentDescription = view.getContentDescription();
        if (contentDescription != null
                && description.contentEquals(contentDescription)) {
            view.setVisibility(visible ? View.VISIBLE : View.GONE);
        }
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) {
                setTopBarActionVisibility(group.getChildAt(i), description, visible);
            }
        }
    }

    private List<String> collectionNames() {
        Set<String> names = new LinkedHashSet<>(Store.collections(this));
        for (JSONObject item : items) {
            JSONArray collections = Ui.array(item, "collections");
            for (int i = 0; i < collections.length(); i++) {
                names.add(collections.optString(i));
            }
        }
        List<String> sorted = new ArrayList<>(names);
        Collections.sort(sorted, String.CASE_INSENSITIVE_ORDER);
        return sorted;
    }

    private boolean inCollection(JSONObject item, String name) {
        JSONArray collections = Ui.array(item, "collections");
        for (int i = 0; i < collections.length(); i++) {
            if (name.equals(collections.optString(i))) {
                return true;
            }
        }
        return false;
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
                // Scope the list to live items; Trash has its own scope.
                // Dialogs' duplicate blocking still checks trashed rows too.
                Set<String> duplicateIds = duplicateIds(items);
                for (JSONObject item : items) {
                    if (duplicateIds.contains(item.optString("id"))) {
                        out.add(item);
                    }
                }
                break;
            }
            case "collection":
                for (JSONObject item : items) {
                    if (inCollection(item, scopeId)) {
                        out.add(item);
                    }
                }
                break;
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
                JSONObject savedSearch = null;
                JSONArray searches = Store.savedSearches(this);
                for (int i = 0; i < searches.length(); i++) {
                    JSONObject search = searches.optJSONObject(i);
                    if (search != null && scopeId.equals(search.optString("name"))) {
                        savedSearch = search;
                        break;
                    }
                }
                String savedQuery = savedSearch == null
                        ? "" : savedSearch.optString("query", "");
                boolean recentFlag = false;
                boolean flagPresent = false;
                if (savedSearch != null) {
                    for (String flag : new String[]{"recent", "is_recent", "isRecent"}) {
                        if (savedSearch.has(flag)) {
                            flagPresent = true;
                            recentFlag |= savedSearch.optBoolean(flag, false);
                        }
                    }
                }
                // Legacy demo libraries called an empty-query search
                // "Recent PDFs" without a flag. An explicit false flag wins.
                boolean recent = recentFlag
                        || (!flagPresent && "Recent PDFs".equals(scopeId));
                if (savedQuery.isEmpty() && recent) {
                    List<JSONObject> recentItems = new ArrayList<>(items);
                    recentItems.sort((a, b) -> Integer.compare(
                            b.optInt("_seq"), a.optInt("_seq")));
                    out.addAll(recentItems.subList(0, Math.min(3, recentItems.size())));
                } else {
                    // An empty, non-recent saved query is an empty filter and
                    // therefore matches every live paper, not an implicit top 3.
                    for (JSONObject item : items) {
                        if (matches(item, savedQuery)) {
                            out.add(item);
                        }
                    }
                }
                break;
            }
            default:
                out.addAll(items);
                break;
        }
        if (!query.isEmpty()) {
            List<JSONObject> filtered = new ArrayList<>();
            for (JSONObject item : out) {
                if (matches(item, query)) {
                    filtered.add(item);
                }
            }
            out = filtered;
        }
        Collections.sort(out, comparator());
        return out;
    }

    private boolean matches(JSONObject item, String needle) {
        StringBuilder haystack = new StringBuilder();
        appendSearchField(haystack, Ui.str(item, "title"));
        appendSearchField(haystack, Ui.str(item, "creators"));
        appendSearchField(haystack, Ui.str(item, "container_title"));
        appendSearchField(haystack, Ui.str(item, "abstract_text"));
        appendSearchField(haystack, Ui.typeLabel(Ui.str(item, "item_type")));
        appendSearchField(haystack, Ui.str(item, "doi"));
        appendSearchField(haystack, Ui.str(item, "url"));
        appendSearchField(haystack, Ui.str(item, "isbn"));
        appendSearchField(haystack, Ui.str(item, "pmid"));
        appendSearchField(haystack, Ui.str(item, "arxiv_id"));
        appendSearchField(haystack, Ui.str(item, "arxiv"));
        appendSearchField(haystack, Ui.str(item, "eprint"));
        if (!item.isNull("year")) {
            appendSearchField(haystack, String.valueOf(item.optInt("year")));
        }
        JSONArray tags = Ui.array(item, "tags");
        for (int i = 0; i < tags.length(); i++) {
            appendSearchField(haystack, tags.optString(i));
        }
        String foldedQuery = fold(needle).trim();
        if (foldedQuery.isEmpty()) {
            return true;
        }
        String foldedHaystack = fold(haystack.toString());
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

    private static String fold(String value) {
        if (value == null) {
            return "";
        }
        return Normalizer.normalize(value, Normalizer.Form.NFD)
                .replaceAll("\\p{M}", "")
                .toLowerCase(Locale.ROOT);
    }

    private Set<String> duplicateIds(List<JSONObject> source) {
        Map<String, Set<String>> keyToIds = new HashMap<>();
        for (JSONObject item : source) {
            String id = item.optString("id");
            for (String key : Dialogs.duplicateKeys(item)) {
                Set<String> ids = keyToIds.get(key);
                if (ids == null) {
                    ids = new HashSet<>();
                    keyToIds.put(key, ids);
                }
                ids.add(id);
            }
        }
        Set<String> duplicateIds = new HashSet<>();
        for (Set<String> ids : keyToIds.values()) {
            if (ids.size() > 1) {
                duplicateIds.addAll(ids);
            }
        }
        return duplicateIds;
    }

    private Comparator<JSONObject> comparator() {
        return (a, b) -> {
            if ("queue".equals(scopeKind)) {
                // Queue order is priority first (1 highest, 0 unset
                // last), then the chosen sort, matching iOS.
                int pa = a.optInt("priority", 0);
                int pb = b.optInt("priority", 0);
                int byPriority = Integer.compare(
                        pa > 0 ? pa : 4, pb > 0 ? pb : 4);
                if (byPriority != 0) {
                    return byPriority;
                }
            }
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
                default:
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
        if (heading != null) {
            heading.setText(scopeTitle + " · " + visible.size()
                    + (visible.size() == 1 ? " paper" : " papers"));
        }
        listColumn.removeAllViews();
        if (visible.isEmpty()) {
            listColumn.addView(emptyState());
            return;
        }
        String selectedId = Store.selectedId(this);
        int count = Math.min(LIST_RENDER_CAP, visible.size());
        for (int i = 0; i < count; i++) {
            JSONObject item = visible.get(i);
            listColumn.addView(card(item, widePanes()
                            && item.optString("id").equals(selectedId)),
                    Ui.stacked(this, 10));
        }
        if (visible.size() > count) {
            listColumn.addView(Ui.text(this,
                    "Showing first " + count + " — refine your search",
                    14, theme.textFaint, false), Ui.stacked(this, 10));
        }
    }

    private View emptyState() {
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setGravity(Gravity.CENTER_HORIZONTAL);
        column.setPadding(Ui.dp(this, 12), Ui.dp(this, 36),
                Ui.dp(this, 12), Ui.dp(this, 12));

        boolean emptyLibrary = items.isEmpty() && trashItems.isEmpty()
                && query.isEmpty() && "all".equals(scopeKind);
        if (emptyLibrary) {
            FrameLayout badge = Ui.logoBadge(this, theme, 84, null);
            column.addView(badge, new LinearLayout.LayoutParams(
                    Ui.dp(this, 84), Ui.dp(this, 84)));
            TextView title = Ui.text(this, "Your library is empty", 24,
                    theme.text, true);
            title.setGravity(Gravity.CENTER);
            column.addView(title, Ui.stacked(this, 20));
            TextView body = Ui.text(this,
                    "Scholara is local-first. No account needed — your papers "
                            + "stay on your devices, sync is optional.",
                    15, theme.textMuted, false);
            body.setGravity(Gravity.CENTER);
            column.addView(body, Ui.stacked(this, 10));
            column.addView(Ui.button(this, theme, "＋  Add by identifier",
                    true, false, v -> onAdd()), Ui.stacked(this, 22));
            column.addView(Ui.button(this, theme,
                    "Import library (BibTeX / RIS)", v -> onImport()),
                    Ui.stacked(this, 10));
            column.addView(Ui.button(this, theme, "Sync (not available yet)",
                    v -> onSync()), Ui.stacked(this, 10));
            TextView hint = Ui.text(this,
                    "Tap ☰ any time for Collections, Tags and Reading Queue.",
                    13, theme.textFaint, false);
            hint.setGravity(Gravity.CENTER);
            column.addView(hint, Ui.stacked(this, 18));
            return column;
        }

        TextView message = Ui.text(this, emptyMessage(), 15, theme.textMuted, false);
        message.setGravity(Gravity.CENTER);
        message.setPadding(Ui.dp(this, 8), Ui.dp(this, 32), Ui.dp(this, 8), 0);
        column.addView(message);
        return column;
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
                return "Trash is empty. Deleted papers land here and can be restored.";
            case "queue":
                return "Reading queue is clear — everything is read.";
            case "duplicates":
                return "No duplicates found. Records sharing a DOI would appear here.";
            case "collection":
                return "No papers filed here yet.";
            case "tag":
                return "No papers carry #" + scopeId + " yet.";
            case "saved_search":
                return "This saved search matches nothing right now.";
            default:
                return "No papers yet. Add one with ＋.";
        }
    }

    /** One paper card; long-press starts multi-select. */
    private View card(JSONObject item, boolean isSelected) {
        String id = item.optString("id");
        boolean inSelection = selected.contains(id);
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        boolean highlighted = inSelection || isSelected;
        card.setBackground(Ui.rounded(this,
                highlighted ? theme.cardActiveBg : theme.cardBg,
                highlighted ? theme.accent : theme.border, 10));
        card.setPadding(Ui.dp(this, 14), Ui.dp(this, 12),
                Ui.dp(this, 14), Ui.dp(this, 12));
        String titleText = Ui.str(item, "title");
        String cardState = !selected.isEmpty()
                ? (inSelection ? "selected" : "not selected") : "not selected";
        card.setContentDescription(titleText + (selected.isEmpty()
                ? "" : ", " + cardState));
        Ui.markSelected(card, inSelection, cardState);
        card.setClickable(true);
        card.setOnClickListener(v -> {
            if (!selected.isEmpty()) {
                toggleSelected(id);
            } else if (widePanes()) {
                Store.setSelectedId(this, id);
                renderAll();
            } else {
                openItem(id);
            }
        });
        card.setOnLongClickListener(v -> {
            toggleSelected(id);
            return true;
        });

        LinearLayout titleRow = new LinearLayout(this);
        titleRow.setOrientation(LinearLayout.HORIZONTAL);
        titleRow.setGravity(Gravity.TOP);
        if (!selected.isEmpty()) {
            TextView check = Ui.text(this, inSelection ? "☑" : "☐", 20,
                    inSelection ? theme.accent : theme.textFaint, false);
            check.setPadding(0, 0, Ui.dp(this, 10), 0);
            check.setContentDescription(titleText + ", " + cardState);
            Ui.markSelected(check, inSelection, cardState);
            titleRow.addView(check);
        }
        TextView title = Ui.oneLine(
                Ui.text(this, titleText, 16, theme.text, true), 2);
        title.setIncludeFontPadding(true);
        title.setPadding(0, 0, 0, Ui.dp(this, 4));
        // A weighted maxLines=2 title in a horizontal row can be
        // measured short and clip its second line. Reserve the
        // two-line height up front when the title will wrap.
        int titleWidthPx = getResources().getDisplayMetrics().widthPixels
                - Ui.dp(this, 14 + 14 + 48 + 10);
        if (title.getPaint().measureText(titleText) > titleWidthPx) {
            title.setMinLines(2);
            title.setMinimumHeight(
                    (int) (title.getTextSize() * 2.75f) + Ui.dp(this, 4));
        }
        titleRow.addView(title, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        boolean favorite = item.optBoolean("is_favorite", false);
        TextView star = Ui.iconButton(this, theme, favorite ? "★" : "☆",
                (favorite ? "Unstar " : "Star ") + titleText, v -> {
                    if (!selected.isEmpty()) {
                        toggleSelected(id);
                        return;
                    }
                    JSONObject stored = LocalDb.get(this).item(id);
                    if (stored != null) {
                        try {
                            stored.put("is_favorite", !favorite);
                        } catch (Exception ignored) {
                            // A boolean cannot fail to serialise.
                        }
                        LocalDb.get(this).update(id, stored);
                        // Only the star was written; overlay title/DOI/
                        // reading/tags must survive (audit B10).
                        Store.clearOverlayFields(this, id, "is_favorite");
                    }
                    loadData();
                    renderAll();
                });
        star.setTextColor(favorite ? theme.accent : theme.textFaint);
        Ui.markSelected(star, favorite, favorite ? "selected" : "not selected");
        titleRow.addView(star);
        card.addView(titleRow);

        String creators = Ui.str(item, "creators");
        if (!creators.isEmpty()) {
            card.addView(Ui.oneLine(Ui.text(this, creators, 13,
                    theme.textMuted, false), 2), Ui.stacked(this, 4));
        }
        String meta = Ui.join(" · ",
                item.isNull("year") ? "" : String.valueOf(item.optInt("year")),
                Ui.typeLabel(Ui.str(item, "item_type")),
                Ui.str(item, "container_title"));
        if (!meta.isEmpty()) {
            // Year and type lead the line, so they remain visible even when
            // a long venue has to be ellipsised.
            card.addView(Ui.oneLine(Ui.text(this, meta, 13,
                    theme.textFaint, false), 1), Ui.stacked(this, 2));
        }

        LinearLayout bottom = new LinearLayout(this);
        bottom.setOrientation(LinearLayout.HORIZONTAL);
        bottom.setGravity(Gravity.CENTER_VERTICAL);
        HorizontalScrollView tagScroll = new HorizontalScrollView(this);
        tagScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout tagRow = new LinearLayout(this);
        tagRow.setOrientation(LinearLayout.HORIZONTAL);
        JSONArray tagArray = Ui.array(item, "tags");
        for (int i = 0; i < tagArray.length(); i++) {
            String tag = tagArray.optString(i);
            TextView pill = Ui.tagPill(this, theme, tag, v -> {
                if (!selected.isEmpty()) {
                    toggleSelected(id);
                } else {
                    setScope("tag", tag, "#" + tag);
                }
            });
            LinearLayout.LayoutParams pillParams = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT);
            pillParams.rightMargin = Ui.dp(this, 6);
            tagRow.addView(pill, pillParams);
        }
        tagScroll.addView(tagRow);
        bottom.addView(tagScroll, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        String status = Ui.capitalise(item.optString("reading_status", "unread"));
        int priority = item.optInt("priority", 0);
        String reading = priority > 0 ? status + " · P" + priority : status;
        TextView readingView = Ui.oneLine(Ui.text(this, reading, 12,
                "Read".equalsIgnoreCase(status) ? theme.textFaint : theme.tagText,
                false), 1);
        readingView.setPadding(Ui.dp(this, 8), 0, 0, 0);
        bottom.addView(readingView);
        card.addView(bottom, Ui.stacked(this, 8));
        return card;
    }

    private void toggleSelected(String id) {
        if (!selected.remove(id)) {
            selected.add(id);
        }
        renderAll();
    }

    // ------------------------------------------------------ delete flows

    private void confirmTrash(List<String> ids) {
        if (ids.isEmpty()) {
            return;
        }
        Dialogs.confirm(this, theme,
                ids.size() == 1 ? "Move this paper to Trash?"
                        : "Move " + ids.size() + " papers to Trash?",
                "They leave the library but stay in Trash on this device, "
                        + "where they can be restored or deleted forever.",
                "Move to Trash", () -> {
                    LocalDb.get(this).setDeleted(ids, true);
                    selected.clear();
                    loadData();
                    renderAll();
                    showUndo(ids, ids.size() == 1 ? "Moved to Trash."
                            : ids.size() + " papers moved to Trash.");
                });
    }

    private void restoreSelected() {
        List<String> ids = new ArrayList<>(selected);
        LocalDb.get(this).setDeleted(ids, false);
        selected.clear();
        loadData();
        renderAll();
        Ui.toast(this, "Restored " + ids.size()
                + (ids.size() == 1 ? " paper." : " papers."));
    }

    private void confirmPermanent(List<String> ids) {
        if (ids.isEmpty()) {
            return;
        }
        Dialogs.confirm(this, theme,
                ids.size() == 1 ? "Delete this paper forever?"
                        : "Delete " + ids.size() + " papers forever?",
                "This permanently deletes them from this device's library. "
                        + "This cannot be undone.",
                "Delete forever", () -> {
                    LocalDb.get(this).deletePermanently(ids);
                    selected.clear();
                    loadData();
                    renderAll();
                    Ui.toast(this, "Permanently deleted.");
                });
    }

    private void showUndo(List<String> ids, String message) {
        Ui.showUndoSnackbar(this, theme, root, message, () -> {
            LocalDb.get(this).setDeleted(ids, false);
            loadData();
            renderAll();
            Ui.toast(this, "Restored.");
        });
    }

    // ------------------------------------------------------------ drawer

    private void openDrawer() {
        if (permanentDrawer()) {
            return;
        }
        renderDrawer();
        drawerLayer.setVisibility(View.VISIBLE);
        drawerOpen = true;
        if (root != null) {
            root.setDrawerOpen(true);
        }
    }

    private void closeDrawer() {
        if (drawerLayer != null) {
            drawerLayer.setVisibility(View.GONE);
        }
        drawerOpen = false;
        if (root != null) {
            root.setDrawerOpen(false);
        }
    }

    private void togglePermanentDrawer() {
        permanentDrawerVisible = !permanentDrawerVisible;
        if (drawerScroll != null) {
            drawerScroll.setVisibility(permanentDrawerVisible
                    ? View.VISIBLE : View.GONE);
        }
        if (root != null) {
            root.setDrawerOpen(false);
        }
    }

    private int countWhere(String kind) {
        int count = 0;
        for (JSONObject item : items) {
            switch (kind) {
                case "favorites":
                    if (item.optBoolean("is_favorite", false)) {
                        count++;
                    }
                    break;
                case "unfiled":
                    if (Ui.array(item, "collections").length() == 0) {
                        count++;
                    }
                    break;
                case "queue": {
                    String status = item.optString("reading_status", "unread");
                    if ("unread".equals(status) || "reading".equals(status)) {
                        count++;
                    }
                    break;
                }
                default:
                    break;
            }
        }
        return count;
    }

    private void renderDrawer() {
        if (drawerColumn == null) {
            return;
        }
        drawerColumn.removeAllViews();

        LinearLayout brand = new LinearLayout(this);
        brand.setOrientation(LinearLayout.HORIZONTAL);
        brand.setGravity(Gravity.CENTER_VERTICAL);
        brand.addView(Ui.logoBadge(this, theme, 38, null),
                new LinearLayout.LayoutParams(Ui.dp(this, 38), Ui.dp(this, 38)));
        LinearLayout titles = new LinearLayout(this);
        titles.setOrientation(LinearLayout.VERTICAL);
        titles.setPadding(Ui.dp(this, 10), 0, 0, 0);
        titles.addView(Ui.oneLine(Ui.text(this, "Scholara", 17, theme.text, true), 1));
        titles.addView(Ui.oneLine(Ui.text(this, "My Library · local-first",
                12, theme.textMuted, false), 1));
        brand.addView(titles, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        if (!permanentDrawer()) {
            brand.addView(Ui.iconButton(this, theme, "✕", "Close drawer",
                    v -> closeDrawer()));
        }
        drawerColumn.addView(brand);

        drawerColumn.addView(Ui.sectionLabel(this, theme, "LIBRARY"),
                Ui.stacked(this, 20));
        drawerColumn.addView(drawerRow("▤", "All Papers", String.valueOf(items.size()),
                "all".equals(scopeKind), v -> setScope("all", "", "Library")),
                Ui.stacked(this, 8));
        drawerColumn.addView(drawerRow("☆", "Favorites",
                String.valueOf(countWhere("favorites")),
                "favorites".equals(scopeKind),
                v -> setScope("favorites", "", "Favorites")), Ui.stacked(this, 2));
        drawerColumn.addView(drawerRow("▭", "Unfiled",
                String.valueOf(countWhere("unfiled")),
                "unfiled".equals(scopeKind),
                v -> setScope("unfiled", "", "Unfiled")), Ui.stacked(this, 2));
        drawerColumn.addView(drawerRow("☰", "Reading Queue",
                String.valueOf(countWhere("queue")),
                "queue".equals(scopeKind),
                v -> setScope("queue", "", "Reading Queue")), Ui.stacked(this, 2));
        drawerColumn.addView(drawerRow("⌫", "Trash",
                String.valueOf(trashItems.size()),
                "trash".equals(scopeKind),
                v -> setScope("trash", "", "Trash")), Ui.stacked(this, 2));
        int duplicates = duplicateIds(items).size();
        drawerColumn.addView(drawerRow("▦", "Duplicates",
                duplicates == 0 ? "—" : String.valueOf(duplicates),
                "duplicates".equals(scopeKind),
                v -> setScope("duplicates", "", "Duplicates")), Ui.stacked(this, 2));

        drawerColumn.addView(sectionHeader("COLLECTIONS", v ->
                Dialogs.prompt(this, theme, "New collection", "Collection name",
                        "Add", name -> {
                            Store.addCollection(this, name);
                            renderDrawer();
                        })), Ui.stacked(this, 20));
        List<String> collections = collectionNames();
        if (collections.isEmpty()) {
            drawerColumn.addView(drawerNote("No collections yet."),
                    Ui.stacked(this, 6));
        }
        for (String name : collections) {
            int count = 0;
            for (JSONObject item : items) {
                if (inCollection(item, name)) {
                    count++;
                }
            }
            drawerColumn.addView(drawerRow("›", name, String.valueOf(count),
                    "collection".equals(scopeKind) && name.equals(scopeId),
                    v -> setScope("collection", name, name),
                    v -> { showCollectionActions(name); return true; }), Ui.stacked(this, 2));
        }

        drawerColumn.addView(sectionHeader("SAVED SEARCHES", v ->
                Dialogs.prompt(this, theme, "Save search", "Search name",
                        "Save", name -> {
                            Store.addSavedSearch(this, name, query);
                            renderDrawer();
                        })), Ui.stacked(this, 20));
        JSONArray searches = Store.savedSearches(this);
        if (searches.length() == 0) {
            drawerColumn.addView(drawerNote("No saved searches yet."),
                    Ui.stacked(this, 6));
        }
        for (int i = 0; i < searches.length(); i++) {
            JSONObject search = searches.optJSONObject(i);
            if (search == null) {
                continue;
            }
            String name = search.optString("name");
            drawerColumn.addView(drawerRow("◎", name, "",
                    "saved_search".equals(scopeKind) && name.equals(scopeId),
                    v -> setScope("saved_search", name, name),
                    v -> { showSavedSearchActions(name); return true; }), Ui.stacked(this, 2));
        }

        drawerColumn.addView(sectionHeader("FEEDS", v -> Ui.toast(this,
                "Subscribing to a feed needs the desktop core and network "
                        + "access, which this phone build does not bundle yet.")),
                Ui.stacked(this, 20));
        drawerColumn.addView(drawerNote("No feeds yet."), Ui.stacked(this, 6));

        drawerColumn.addView(Ui.sectionLabel(this, theme, "TAGS"),
                Ui.stacked(this, 20));
        Map<String, Integer> tagCounts = new HashMap<>();
        Map<String, String> tagDisplayNames = new HashMap<>();
        for (JSONObject item : items) {
            Set<String> perPaper = new HashSet<>();
            JSONArray tags = Ui.array(item, "tags");
            for (int i = 0; i < tags.length(); i++) {
                String tag = tags.optString(i);
                String key = fold(tag).trim();
                if (key.isEmpty() || !perPaper.add(key)) {
                    continue;
                }
                Integer count = tagCounts.get(key);
                tagCounts.put(key, count == null ? 1 : count + 1);
                if (!tagDisplayNames.containsKey(key)) {
                    tagDisplayNames.put(key, tag);
                }
            }
        }
        if (tagCounts.isEmpty()) {
            drawerColumn.addView(drawerNote("No tags yet."), Ui.stacked(this, 6));
        } else {
            Ui.FlowLayout tagFlow = new Ui.FlowLayout(this);
            List<String> tagKeys = new ArrayList<>(tagCounts.keySet());
            Collections.sort(tagKeys, (a, b) ->
                    tagDisplayNames.get(a).compareToIgnoreCase(tagDisplayNames.get(b)));
            for (String key : tagKeys) {
                String tag = tagDisplayNames.get(key);
                tagFlow.addView(Ui.tagPill(this, theme, tag,
                        v -> setScope("tag", tag, "#" + tag)));
            }
            drawerColumn.addView(tagFlow, Ui.stacked(this, 8));
        }

        drawerColumn.addView(Ui.sectionLabel(this, theme, "GROUP"),
                Ui.stacked(this, 20));
        LinearLayout group = new LinearLayout(this);
        group.setOrientation(LinearLayout.VERTICAL);
        group.setBackground(Ui.rounded(this, theme.cardBg, theme.border, 10));
        group.setPadding(Ui.dp(this, 14), Ui.dp(this, 12),
                Ui.dp(this, 14), Ui.dp(this, 12));
        group.setMinimumHeight(Ui.dp(this, 48));
        group.addView(Ui.text(this, "Not set up", 15, theme.text, true));
        group.addView(Ui.text(this, "Sync is not available yet on this device", 13,
                theme.textMuted, false), Ui.stacked(this, 3));
        group.setClickable(true);
        group.setOnClickListener(v -> {
            closeDrawer();
            Dialogs.showSync(this, theme);
        });
        drawerColumn.addView(group, Ui.stacked(this, 8));

        // Drawer footer: Settings + version.
        LinearLayout footer = new LinearLayout(this);
        footer.setOrientation(LinearLayout.HORIZONTAL);
        footer.setGravity(Gravity.CENTER_VERTICAL);
        footer.setMinimumHeight(Ui.dp(this, 52));
        footer.addView(Ui.text(this, "⚙  Settings", 15, theme.text, false),
                new LinearLayout.LayoutParams(0,
                        ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        footer.addView(Ui.text(this, "v" + Theme.VERSION, 12,
                theme.textFaint, false));
        footer.setClickable(true);
        footer.setOnClickListener(v -> {
            closeDrawer();
            openSettings();
        });
        drawerColumn.addView(footer, Ui.stacked(this, 24));
    }

    private void showCollectionActions(String name) {
        showDrawerItemActions("Collection", name, true);
    }

    private void showSavedSearchActions(String name) {
        showDrawerItemActions("Saved search", name, false);
    }

    private void showDrawerItemActions(String kind, String name, boolean collection) {
        LinearLayout column = Ui.panelColumn(this);
        column.addView(Ui.text(this, kind, 19, theme.text, true));
        column.addView(Ui.text(this, name, 14, theme.textMuted, false),
                Ui.stacked(this, 6));
        Ui.FlowLayout buttons = new Ui.FlowLayout(this);
        column.addView(buttons, Ui.stacked(this, 14));
        android.app.Dialog dialog = Ui.showPanel(this, theme, column);
        buttons.addView(Ui.button(this, theme, "Cancel", v -> dialog.dismiss()));
        buttons.addView(Ui.button(this, theme, "Rename", v -> {
            dialog.dismiss();
            Dialogs.prompt(this, theme, "Rename " + kind.toLowerCase(Locale.ROOT),
                    kind + " name", "Rename", name, value -> {
                        boolean renamed = collection
                                ? Store.renameCollection(this, name, value)
                                : Store.renameSavedSearch(this, name, value);
                        if (!renamed) {
                            Ui.toast(this, "Could not rename " + kind.toLowerCase(Locale.ROOT)
                                    + ". The name may already be in use.");
                            return;
                        }
                        if ((collection && "collection".equals(scopeKind)
                                || !collection && "saved_search".equals(scopeKind))
                                && name.equals(scopeId)) {
                            scopeId = value;
                            scopeTitle = value;
                        }
                        loadData();
                        renderAll();
                        Ui.toast(this, kind + " renamed.");
                    });
        }));
        buttons.addView(Ui.destructiveButton(this, theme, "Delete", v -> {
            dialog.dismiss();
            Dialogs.confirm(this, theme, "Delete " + kind.toLowerCase(Locale.ROOT) + "?",
                    collection
                            ? "The collection will be removed from papers. The papers themselves are not deleted."
                            : "The saved search will be removed. The papers themselves are not deleted.",
                    "Delete", () -> {
                        boolean deleted = collection
                                ? Store.deleteCollection(this, name)
                                : Store.deleteSavedSearch(this, name);
                        if (!deleted) {
                            Ui.toast(this, "Could not delete " + kind.toLowerCase(Locale.ROOT) + ".");
                            return;
                        }
                        loadData();
                        if ((collection && "collection".equals(scopeKind)
                                || !collection && "saved_search".equals(scopeKind))
                                && name.equals(scopeId)) {
                            onLibrary();
                        } else {
                            renderAll();
                        }
                        Ui.toast(this, kind + " deleted; papers were kept.");
                    });
        }));
    }

    private View sectionHeader(String label, View.OnClickListener onPlus) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.addView(Ui.sectionLabel(this, theme, label),
                new LinearLayout.LayoutParams(0,
                        ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        row.addView(Ui.iconButton(this, theme, "＋",
                "Add to " + label.toLowerCase(Locale.ROOT), onPlus));
        return row;
    }

    private TextView drawerNote(String message) {
        return Ui.text(this, message, 14, theme.textFaint, false);
    }

    private View drawerRow(String icon, String label, String count, boolean isSelected,
                           View.OnClickListener onClick) {
        return drawerRow(icon, label, count, isSelected, onClick, null);
    }

    private View drawerRow(String icon, String label, String count, boolean isSelected,
                           View.OnClickListener onClick,
                           View.OnLongClickListener onLongClick) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(Ui.dp(this, 52));
        if (isSelected) {
            row.setBackground(Ui.rounded(this, theme.cardActiveBg, 0, 8));
        }
        row.setPadding(Ui.dp(this, 10), Ui.dp(this, 6),
                Ui.dp(this, 10), Ui.dp(this, 6));
        TextView iconView = Ui.text(this, icon, 20,
                isSelected ? theme.text : theme.textMuted, false);
        iconView.setIncludeFontPadding(false);
        iconView.setGravity(Gravity.CENTER);
        row.addView(iconView, new LinearLayout.LayoutParams(
                Ui.dp(this, 28), Ui.dp(this, 28)));
        row.addView(Ui.oneLine(Ui.text(this, label, 15,
                        isSelected ? theme.text : theme.textMuted, isSelected), 1),
                new LinearLayout.LayoutParams(0,
                        ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        if (!count.isEmpty()) {
            row.addView(Ui.text(this, count, 13, theme.textFaint, false));
        }
        String description = label + (count.isEmpty() ? "" : " (" + count + ")")
                + (isSelected ? ", selected" : ", not selected");
        row.setContentDescription(description);
        Ui.markSelected(row, isSelected, isSelected ? "selected" : "not selected");
        row.setClickable(true);
        row.setOnClickListener(onClick);
        if (onLongClick != null) {
            row.setOnLongClickListener(onLongClick);
        }
        return row;
    }

    // ------------------------------------------------------- detail pane

    private void renderDetailPane() {
        if (detailPane == null) {
            return;
        }
        detailPane.removeAllViews();
        detailPane.addView(Ui.sectionLabel(this, theme, "DETAILS"));
        String id = Store.selectedId(this);
        JSONObject item = id == null || id.isEmpty() ? null
                : LocalDb.get(this).item(id);
        if (item == null) {
            detailPane.addView(Ui.text(this,
                    "Select a paper to see its details here.", 14,
                    theme.textMuted, false), Ui.stacked(this, 10));
            return;
        }
        JSONObject merged = Store.applyLocal(this, item);
        if (merged.optBoolean("deleted", false)) {
            detailPane.addView(Ui.text(this, Ui.str(merged, "title") + " is in Trash.",
                    18, theme.text, true), Ui.stacked(this, 10));
            detailPane.addView(Ui.text(this,
                    "Restore it from Trash before opening its details.", 14,
                    theme.textMuted, false), Ui.stacked(this, 10));
            detailPane.addView(Ui.button(this, theme, "Open Trash",
                    v -> setScope("trash", "", "Trash")), Ui.stacked(this, 10));
            return;
        }
        detailPane.addView(Ui.text(this, Ui.str(merged, "title"), 18,
                theme.text, true), Ui.stacked(this, 10));
        String meta = Ui.join(" · ", Ui.str(merged, "creators"),
                merged.isNull("year") ? "" : String.valueOf(merged.optInt("year")),
                Ui.str(merged, "container_title"));
        if (!meta.isEmpty()) {
            detailPane.addView(Ui.text(this, meta, 14, theme.textMuted, false),
                    Ui.stacked(this, 6));
        }
        String abstractText = Ui.str(merged, "abstract_text");
        detailPane.addView(Ui.sectionLabel(this, theme, "ABSTRACT"),
                Ui.stacked(this, 18));
        detailPane.addView(Ui.text(this,
                abstractText.isEmpty() ? "No abstract recorded." : abstractText,
                14, theme.textMuted, false), Ui.stacked(this, 6));
        detailPane.addView(Ui.button(this, theme, "Open details",
                v -> openItem(id)), Ui.stacked(this, 18));
    }

    // ------------------------------------------------------- host events

    @Override
    public void onLogo() {
        if (permanentDrawer()) {
            togglePermanentDrawer();
        } else if (drawerOpen) {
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
        searchActive = true;
        renderAll();
        focusSearch();
    }

    @Override
    public void onLibrary() {
        closeDrawer();
        searchActive = false;
        query = "";
        setSearchBoxTextSilently("");
        if (searchHandler != null) {
            searchHandler.removeCallbacksAndMessages(null);
        }
        setScope("all", "", "Library");
    }

    @Override
    public void onQueue() {
        setScope("queue", "", "Reading Queue");
    }

    @Override
    public void openItem(String id) {
        Store.setSelectedId(this, id);
        Intent intent = new Intent(this, DetailActivity.class);
        intent.putExtra("itemId", id);
        startActivity(intent);
    }

    @Override
    public void openSettings() {
        startActivity(new Intent(this, SettingsActivity.class));
    }

    @Override
    public void manualAdded(String id) {
        scopeKind = "all";
        scopeId = "";
        scopeTitle = "Library";
        query = "";
        searchActive = false;
        setSearchBoxTextSilently("");
        if (searchHandler != null) {
            searchHandler.removeCallbacksAndMessages(null);
        }
        if (id != null && !id.isEmpty() && widePanes()) {
            Store.setSelectedId(this, id);
        } else {
            // A phone card must not retain a stale accent highlight after add.
            Store.setSelectedId(this, "");
        }
        loadData();
        renderAll();
    }

    @Override
    public void themeChanged() {
        recreate();
    }

    @Override
    public void importFile() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("*/*");
        try {
            startActivityForResult(intent, REQUEST_IMPORT_FILE);
        } catch (Exception e) {
            Ui.toast(this, "No file picker found on this device.");
        }
    }

    @Override
    public void showBackup() {
        Intent intent = new Intent(this, SettingsActivity.class);
        intent.putExtra("focus", "backup");
        startActivity(intent);
    }

    @Override
    public void showThemeEditor(String themeName) {
        Intent intent = new Intent(this, ThemeEditorActivity.class);
        if (themeName != null) {
            intent.putExtra("themeName", themeName);
        }
        startActivity(intent);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != REQUEST_IMPORT_FILE || resultCode != RESULT_OK
                || data == null || data.getData() == null) {
            return;
        }
        Uri uri = data.getData();
        importExecutor.execute(() -> {
            List<Map<String, String>> skipped = new ArrayList<>();
            try (InputStream in = getContentResolver().openInputStream(uri);
                 ByteArrayOutputStream buffer = new ByteArrayOutputStream()) {
                if (in == null) {
                    throw new java.io.IOException("Could not open the file.");
                }
                byte[] chunk = new byte[8192];
                int read;
                while ((read = in.read(chunk)) > 0) {
                    buffer.write(chunk, 0, read);
                    if (buffer.size() > 16 * 1024 * 1024) {
                        throw new java.io.IOException("That file is larger than 16 MB.");
                    }
                }
                int added = Dialogs.importText(this,
                        buffer.toString(StandardCharsets.UTF_8.name()), skipped);
                runOnUiThread(() -> {
                    if (isFinishing() || isDestroyed()) {
                        return;
                    }
                    showImportResult(added, skipped.size());
                });
            } catch (Exception e) {
                String message = Ui.errorMessage(e);
                runOnUiThread(() -> {
                    if (!isFinishing() && !isDestroyed()) {
                        Ui.toast(MainActivity.this, "Import failed: " + message);
                    }
                });
            }
        });
    }

    private void showImportResult(int added, int skipped) {
        if (added == 0 && skipped == 0) {
            Ui.toast(this, "No BibTeX/RIS entries with a title found — "
                    + "nothing was imported.");
            return;
        }
        String message = "Imported " + added
                + (added == 1 ? " paper" : " papers");
        if (skipped > 0) {
            message += ", skipped " + skipped + " duplicate"
                    + (skipped == 1 ? "" : "s");
        }
        Ui.toast(this, message + ".");
        if (added > 0) {
            manualAdded("");
        }
    }
}
