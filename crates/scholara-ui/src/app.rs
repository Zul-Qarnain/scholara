//! The Scholara desktop shell: top bar + three-pane library layout.
//!
//! Layout follows `docs/app-ui-mockup.png`:
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────┐
//! │ top bar: brand · global search · + Add · Sync · settings      │
//! ├───────────┬──────────────────────────────┬───────────────────┤
//! │ sidebar   │ library list (keyset pages)   │ inspector         │
//! │ library   │                              │ title · abstract   │
//! │ collect.  │                              │ citation · notes   │
//! │ tags      │                              │ attachments        │
//! └───────────┴──────────────────────────────┴───────────────────┘
//! ```
//!
//! The UI owns no database handle of its own: reads go through
//! [`LibraryStore`] (read-only) and every mutation is a daemon round trip.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, Focusable, FontWeight, ImageSource, KeyBinding, Render, RenderImage,
    SharedString, Stateful, Subscription, Task, Window, div, img, px,
};
use gpui_component::IndexPath;
use gpui_component::clipboard::Clipboard;
use gpui_component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::input::{Textarea, TextareaState};
use gpui_component::scroll::ScrollableElement;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, Sizable};

use scholara_models::{
    AddIdentifierOutcome, AddPdfOutcome, Annotation, Attachment, Collection, Creator, CustomTheme,
    DuplicateGroup, Feed, FullTextHit, ImportReport, Item, ItemFilter, ItemMetadataPatch, ItemSort,
    ItemSummary, ItemType, Note, PdfStatus, SavedSearch, SavedSearchSummary, SearchCondition,
    SearchField, SearchMatchMode, SearchOperator, SidebarCounts, THEME_ROLES, TagOutcome,
};

use crate::library::LibraryStore;
use crate::logo;
use crate::palette;
use crate::pdf::{PdfPane, now_millis, socket_path};
use crate::settings;
use crate::settings::SyncTransport;
use crate::theme::{self, ThemeId};

// The action that opens the command palette.
//
// It is declared exactly once: registering the same action name twice panics
// when the `App` is created.
gpui::actions!(
    scholara,
    [
        /// Open the command palette (Cmd+K / Ctrl+K).
        OpenCommandPalette
    ]
);

/// Rows fetched per keyset page. The list never loads the whole library.
const PAGE_SIZE: usize = 50;

/// Papers the command palette asks the database for (issue #14): the
/// whole live library is searched, but only this many rows come back.
const PALETTE_LIMIT: usize = 50;

/// Tag caps (issue #16). Anything past the cap is summarised as
/// "+N more" instead of silently vanishing: list cards and the sidebar
/// name the hidden tags in a tooltip / expand in place, the inspector
/// expands in place.
const CARD_TAG_CAP: usize = 5;
const INSPECTOR_TAG_CAP: usize = 12;
const SIDEBAR_TAG_CAP: usize = 24;

/// "+N more" for the tags past `cap`, or `None` when they all fit.
fn tag_overflow_label(total: usize, cap: usize) -> Option<String> {
    (total > cap).then(|| format!("+{} more", total - cap))
}

/// The hidden tag names past `cap`, for the "+N more" tooltip.
fn hidden_tag_names(tags: &[String], cap: usize) -> Option<String> {
    (tags.len() > cap).then(|| {
        tags[cap..]
            .iter()
            .map(|tag| format!("#{tag}"))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

/// The settings panel's width, in pixels. `scripts/smoke-test.sh` derives
/// its click coordinates from this and [`SETTINGS_PANEL_H`]; keep the two
/// in step.
const SETTINGS_PANEL_W: f32 = 520.;

/// The settings panel's height at the default 1440x900 window, in pixels.
///
/// The sections (appearance, about, updates) plus the header and footer
/// measure about 725px, so the old 560px cap cut the auto-install card
/// and hid Close below the fold with no visible scrollbar. 740px shows
/// everything at 900px tall; shorter windows shrink the panel (see
/// [`settings_panel_h`]) and the body scrolls between the fixed header
/// and footer instead.
const SETTINGS_PANEL_H: f32 = 740.;

/// The settings panel's height for a window `window_h` pixels tall: the
/// full [`SETTINGS_PANEL_H`] when it fits under the 56px top bar with the
/// dialog's 24px padding above and below, otherwise whatever is left, so
/// the footer (and its Close button) is never pushed off-screen.
fn settings_panel_h(window_h: f32) -> f32 {
    const TOP_BAR_H: f32 = 56.;
    const DIALOG_PADDING_H: f32 = 48.;
    (window_h - TOP_BAR_H - DIALOG_PADDING_H).clamp(0., SETTINGS_PANEL_H)
}

/// Which sidebar scope is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// Every non-trashed item.
    All,
    /// Starred items only.
    Favorites,
    /// Items that belong to no collection.
    Unfiled,
    /// Soft-deleted items, waiting to be restored or purged.
    Trash,
    /// A saved search (smart collection) by id; results are live.
    SavedSearch(String),
    /// Unread + reading papers, priority first.
    ReadingQueue,
    /// Papers with a recorded retraction notice.
    Retracted,
}

/// The dialog that takes over the workspace while it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Modal {
    /// Add a paper to the library.
    AddPaper,
    /// Show the application settings.
    Settings,
    /// Attach a PDF to the selected paper.
    AttachPdf,
    /// Choose the peer file to sync the op log with.
    Sync,
    /// Search the library and run a command.
    CommandPalette,
    /// Create a collection, or rename the one that is being renamed.
    Collection,
    /// Review the records that look like the same paper.
    Duplicates,
    /// Import a Zotero library.
    ImportZotero,
    /// Confirm moving one paper to the trash (issue #13).
    DeletePaper,
    /// Confirm permanently deleting one trashed paper.
    PurgePaper,
    /// Create or edit a saved search.
    SavedSearch,
    /// Edit or delete a tag.
    Tag,
    /// Edit the selected paper's metadata.
    EditItem,
    /// Add an RSS/Atom feed.
    Feed,
}

/// What a row of the command palette does.
///
/// The palette reports the *position* of the confirmed row, not the row
/// itself, so the shell keeps one action per row in
/// [`ScholaraApp::palette_actions`] — in the SAME order the rows were built —
/// and maps the reported position back to the action.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PaletteAction {
    /// Select the paper with this id in the library.
    SelectPaper(String),
    /// Open the add-by-identifier dialog.
    AddPaper,
    /// Open the add dialog in manual mode.
    AddPaperManual,
    /// Open the Zotero import dialog.
    ImportZotero,
    /// Open the sync dialog.
    Sync,
    /// Open the settings dialog.
    Settings,
    /// Switch to one of the schemes.
    Theme(ThemeId),
    /// Switch to a custom scheme by name.
    CustomTheme(String),
}

/// The orderings the library list can be shown in.
///
/// The label next to the control must describe what the query actually
/// does — the query sorts by `ItemSort`, so the two cannot drift.
const SORTS: [(ItemSort, &str); 4] = [
    (ItemSort::AddedNewest, "Newest"),
    (ItemSort::AddedOldest, "Oldest"),
    (ItemSort::YearNewest, "Year ↓"),
    (ItemSort::TitleAz, "A–Z"),
];

/// The fonts the shell draws with.
///
/// GPUI's `.SystemUIFont` and hard-coded families like `Sans` are resolved
/// against the fonts a machine actually has, and fail when none match — on a
/// bare container that leaves the window unpainted. The desktop app therefore
/// asks the text system which families exist and picks the first candidate
/// that does (see `resolve_fonts` in `main.rs`).
#[derive(Clone, Debug)]
pub struct AppFonts {
    /// UI family.
    pub ui: SharedString,
    /// Monospace family, for citations and notes.
    pub mono: SharedString,
}

/// What the centre workspace shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Workspace {
    /// The paper list.
    Library,
    /// An open PDF.
    Pdf,
}

/// The root window entity.
pub struct ScholaraApp {
    store: Option<LibraryStore>,
    db_path: PathBuf,
    /// Set when the library could not be opened or a query failed.
    error: Option<String>,
    counts: SidebarCounts,
    collections: Vec<Collection>,
    /// Collections whose subcollections are hidden in the sidebar tree.
    collapsed_collections: Vec<String>,
    /// Sidebar collection counts include subcollections (rollup, the
    /// default — it matches the recursive list) or show own papers only.
    rollup_counts: bool,
    saved_searches: Vec<SavedSearchSummary>,
    feeds: Vec<Feed>,
    /// Passage hits for the current global search query.
    full_text_hits: Vec<FullTextHit>,
    items: Vec<ItemSummary>,
    /// Keyset cursor for the next page, `None` when the end was reached.
    next_cursor: Option<String>,
    filter: ItemFilter,
    scope: Scope,
    selected: Option<Item>,
    notes: Vec<Note>,
    annotations: Vec<Annotation>,
    /// The global search field.
    search: Entity<InputState>,
    /// Transient status line shown under the top bar.
    status_message: String,
    /// Keeps the search-input subscription alive: dropping a `Subscription`
    /// unsubscribes it.
    _search_subscription: Option<Subscription>,
    /// The in-flight library query. Dropping a `Task` cancels it, so the app
    /// holds on to it; starting a new query replaces (and cancels) the old one.
    load_task: Option<Task<()>>,
    /// The in-flight detail (inspector) load. Separate from `load_task`
    /// so reload + select compose instead of cancelling each other.
    detail_task: Option<Task<()>>,
    /// The families that are actually installed on this machine.
    fonts: AppFonts,
    /// The open PDF, if any.
    pdf: Option<Entity<PdfPane>>,
    /// The document to open at start-up (`--pdf`).
    pdf_path: Option<PathBuf>,
    /// What the centre workspace shows.
    workspace: Workspace,
    /// The dialog that takes over the workspace, if any.
    modal: Option<Modal>,
    /// The magic-wand field: one DOI / arXiv ID / ISBN / PMID.
    add_identifier: Entity<InputState>,
    /// True while an identifier resolution is in flight.
    add_busy: bool,
    /// True when the manual title/DOI/year form is shown instead.
    add_manual: bool,
    /// True when the dropped-PDF path form is shown instead.
    add_pdf_mode: bool,
    /// The add-a-PDF form: the path of the PDF to identify and add.
    add_pdf_path: Entity<InputState>,
    /// The add-paper form: the title field.
    add_title: Entity<InputState>,
    /// The add-paper form: the DOI field.
    add_doi: Entity<InputState>,
    /// The add-paper form: the year field.
    add_year: Entity<InputState>,
    /// The item type picked in the add-paper form.
    add_kind: ItemType,
    /// The last failure of the add-paper form.
    add_error: Option<String>,
    /// The in-flight add request. Dropping a `Task` cancels it, so the app
    /// holds on to it.
    add_task: Option<Task<()>>,
    /// Files attached to the selected paper.
    attachments: Vec<Attachment>,
    /// Papers related to the selected paper.
    related: Vec<ItemSummary>,
    /// The notes editor: the body of the note being edited.
    note_editor: Entity<TextareaState>,
    /// The note the editor is editing, if any.
    editing_note: Option<String>,
    /// The attach-PDF form: the path of the file to attach.
    attach_path: Entity<InputState>,
    /// The sync form: the peer op-log file, the shared folder, or the local
    /// clone of the group's repo.
    sync_path: Entity<InputState>,
    /// Which transport the sync form uses.
    sync_transport: SyncTransport,
    /// The sync form: the group's Git remote.
    sync_remote: Entity<InputState>,
    /// The sync form: the group's Git branch.
    sync_branch: Entity<InputState>,
    /// The sync form: the WebDAV username (remembered on device).
    sync_username: Entity<InputState>,
    /// The sync form: the WebDAV password. Session-only: it is
    /// never written to settings (plain JSON, no OS keyring yet).
    sync_password: Entity<InputState>,
    /// The group's connection waiting to be pushed into the sync form.
    ///
    /// `InputState::set_value` needs a `Window`, which only `render` has, so
    /// the connection is staged here and applied on the next frame.
    pending_group: Option<settings::GroupSettings>,
    /// The note body waiting to be pushed into the notes editor.
    ///
    /// `InputState::set_value` needs a `Window`, which only `render` has, so
    /// the body is staged here and applied on the next frame.
    pending_note: Option<String>,
    /// The in-flight attachment request.
    attach_task: Option<Task<()>>,
    /// The in-flight sync request.
    sync_task: Option<Task<()>>,
    /// The in-flight note save.
    note_task: Option<Task<()>>,
    /// The in-flight favorite toggle.
    favorite_task: Option<Task<()>>,
    /// The in-flight reading-state update.
    reading_task: Option<Task<()>>,
    /// The in-flight retraction check.
    retraction_task: Option<Task<()>>,
    /// The in-flight related-items update.
    related_task: Option<Task<()>>,
    /// The in-flight delete.
    delete_task: Option<Task<()>>,
    /// The paper the delete confirmation is about: id and title.
    delete_target: Option<(String, String)>,
    /// The dialog to return to when the delete dialog closes (the
    /// duplicates dialog, when the paper was removed from there).
    delete_return_modal: Option<Modal>,
    /// The last failure of the delete dialog.
    delete_error: Option<String>,
    /// The loaded page(s) of the trash, most recently trashed first.
    trash_items: Vec<ItemSummary>,
    /// Keyset cursor for the next trash page, `None` at the end.
    trash_next_cursor: Option<String>,
    /// The sidebar's trash count as text: exact when the first page
    /// holds the whole trash, a lower bound (`50+`) when it does not —
    /// `SidebarCounts` has no trash total, and paging the whole trash
    /// just to count it would break the keyset discipline.
    /// The trashed paper the purge dialog is about: id and title.
    purge_target: Option<(String, String)>,
    /// The purge dialog is emptying the whole trash (count at open).
    purge_all: Option<i64>,
    /// The last failure of the purge dialog.
    purge_error: Option<String>,
    /// The in-flight restore or permanent delete.
    trash_task: Option<Task<()>>,
    /// The command palette's own state: query, highlight and scroll.
    command_state: Entity<CommandState>,
    /// What every command-palette row does, in the order the rows were built.
    ///
    /// The palette only reports the position of a row, so this vector is the
    /// mapping back to a known action. The papers come first (whole-library
    /// search order), the commands after them.
    palette_actions: Vec<PaletteAction>,
    /// How many of the `palette_actions` belong to the papers group.
    palette_paper_count: usize,
    /// Papers answering the palette query, from a whole-library
    /// database search (issue #14) — not the loaded centre-pane page.
    palette_papers: Vec<ItemSummary>,
    /// The palette query those papers answer (commands filter on it).
    palette_query: String,
    /// The in-flight palette search. Replacing it cancels the previous
    /// debounce/search, so fast typing runs one query.
    palette_task: Option<Task<()>>,
    /// Generation of the latest palette search; stale results whose
    /// generation has moved on are dropped.
    palette_seq: u64,
    /// Fresh palette results landed; the highlight must move to the
    /// first row on the next frame (the component preserves the old
    /// selection by path, which pointed at a command while the paper
    /// search was still in flight).
    palette_reset_selection: bool,
    /// Inspector tags past the cap are shown (issue #16).
    inspector_tags_expanded: bool,
    /// Sidebar tags past the cap are shown (issue #16).
    sidebar_tags_expanded: bool,
    /// The last chosen built-in scheme (the fallback under a custom one).
    theme: ThemeId,
    /// The user's custom schemes, as last loaded/saved.
    custom_themes: Vec<CustomTheme>,
    /// The custom scheme in use, when one is.
    active_custom_theme: Option<String>,
    /// The custom theme being edited in Settings, previewed live.
    /// `None` = the editor is closed.
    theme_draft: Option<CustomTheme>,
    /// The stored name the draft came from (`None` = a new theme).
    theme_draft_original: Option<String>,
    /// The editor's name field.
    theme_name_input: Entity<InputState>,
    /// The editor's hex fields, one per role in `THEME_ROLES` order.
    theme_hex_inputs: Vec<Entity<InputState>>,
    /// The editor's colour pickers, one per role in `THEME_ROLES` order.
    theme_pickers: Vec<Entity<ColorPickerState>>,
    /// Editor input subscriptions, kept alive for the app's lifetime.
    _theme_subscriptions: Vec<Subscription>,
    /// A draft whose values still have to be pushed into the editor
    /// inputs (`set_value` needs the window only `render` has).
    pending_theme_inputs: Option<CustomTheme>,
    /// The last editor/import/export failure, shown in Settings.
    theme_error: Option<String>,
    /// Theme import/export path field (path input, like the other
    /// file dialogs in this app).
    theme_io_path: Entity<InputState>,
    /// Backup/restore archive path field.
    backup_path: Entity<InputState>,
    /// The last backup/restore outcome, shown in Settings.
    backup_status: Option<String>,
    /// Restore was clicked once and waits for its confirmation click.
    backup_restore_armed: bool,
    /// The in-flight backup/restore.
    backup_task: Option<Task<()>>,
    /// Papers ticked in the library list for multi-delete.
    checked_ids: Vec<String>,
    /// Papers just moved to the trash, offered Undo in the status line.
    undo_trash_ids: Vec<String>,
    /// The papers a multi-delete confirmation is about: ids and titles.
    delete_many_targets: Option<Vec<(String, String)>>,
    /// The Scholara mark, drawn in the theme's colour.
    logo: Arc<RenderImage>,
    /// The collection form: the name of the collection.
    collection_name: Entity<InputState>,
    /// What the collection dialog is doing.
    collection_mode: Option<CollectionMode>,
    tag_name: Entity<InputState>,
    tag_input: Entity<InputState>,
    tag_mode: Option<TagMode>,
    tag_color_choice: Option<String>,
    tag_error: Option<String>,
    tag_task: Option<Task<()>>,
    edit_title: Entity<InputState>,
    edit_date: Entity<InputState>,
    edit_year: Entity<InputState>,
    edit_doi: Entity<InputState>,
    edit_url: Entity<InputState>,
    edit_container: Entity<InputState>,
    edit_volume: Entity<InputState>,
    edit_issue: Entity<InputState>,
    edit_pages: Entity<InputState>,
    edit_publisher: Entity<InputState>,
    edit_isbn: Entity<InputState>,
    edit_issn: Entity<InputState>,
    edit_edition: Entity<InputState>,
    edit_arxiv: Entity<InputState>,
    edit_pmid: Entity<InputState>,
    edit_creators: Entity<TextareaState>,
    edit_abstract: Entity<TextareaState>,
    edit_kind: ItemType,
    edit_item_id: Option<String>,
    edit_error: Option<String>,
    edit_task: Option<Task<()>>,
    /// The last failure of the collection form.
    collection_error: Option<String>,
    /// The in-flight collection request.
    collection_task: Option<Task<()>>,
    /// The saved-search form: name, one condition being built, and the
    /// conditions already staged.
    saved_search_name: Entity<InputState>,
    saved_search_value: Entity<InputState>,
    saved_search_field: SearchField,
    saved_search_operator: SearchOperator,
    saved_search_match: SearchMatchMode,
    saved_search_conditions: Vec<SearchCondition>,
    /// The saved search being edited, if any (id + created_at).
    saved_search_editing: Option<(String, i64)>,
    saved_search_error: Option<String>,
    saved_search_confirm_delete: bool,
    saved_search_task: Option<Task<()>>,
    /// The groups of records that look like the same paper.
    duplicate_groups: Vec<DuplicateGroup>,
    /// Whether the duplicate scan has run at least once.
    duplicates_scanned: bool,
    /// The in-flight duplicate scan.
    duplicate_task: Option<Task<()>>,
    /// The Zotero library to import: the path of `zotero.sqlite`.
    zotero_sqlite: Entity<InputState>,
    /// The Zotero storage directory that holds the attachments.
    zotero_storage: Entity<InputState>,
    /// The last import report.
    import_report: Option<ImportReport>,
    /// The last import failure.
    import_error: Option<String>,
    /// The in-flight import.
    import_task: Option<Task<()>>,
    feed_name: Entity<InputState>,
    feed_url: Entity<InputState>,
    feed_error: Option<String>,
    feed_task: Option<Task<()>>,
    /// The periodic update-check loop. Dropping the task cancels the loop.
    update_task: Option<Task<()>>,
    /// Where the stable-release update check currently stands (the
    /// banner under the top bar and the line in Settings both read it).
    update_state: crate::updater::UpdateState,
    /// The update preferences as last loaded/saved by this process.
    /// `save_update_prefs` keeps it in step with the file; the render
    /// path reads this instead of hitting disk per frame.
    update_prefs: settings::UpdateSettings,
    /// The citation style picked in the inspector (APA by default).
    citation_style: scholara_bib::Style,
}

/// What the collection dialog is for.
///
/// Creating and renaming a collection are the same operation on the wire
/// (`library.collections.upsert`), but they read very differently to the
/// user, so the dialog says which one it is doing.
/// What the tag dialog is doing.
#[derive(Debug, Clone)]
enum TagMode {
    Edit { name: String, count: i64 },
    Delete { name: String, count: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CollectionMode {
    /// A new collection, optionally inside a parent (id + name).
    Create { parent: Option<(String, String)> },
    /// An existing collection, with its current name.
    Rename {
        /// The id of the collection.
        id: String,
        /// Its current name.
        name: String,
    },
    /// An existing collection, waiting for confirmation.
    Delete {
        /// The id of the collection.
        id: String,
        /// Its name, so the confirmation can name it.
        name: String,
    },
}

impl ScholaraApp {
    /// Build the shell and load the first page of the library.
    pub fn new(
        db_path: PathBuf,
        fonts: AppFonts,
        pdf_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx
            .new(|cx| InputState::new(window, cx).placeholder("Search all papers, authors, tags…"));
        // The add-paper form keeps its own input states so the fields can be
        // reset when the dialog opens again.
        let add_identifier =
            cx.new(|cx| InputState::new(window, cx).placeholder("DOI, arXiv ID, ISBN or PMID…"));
        let add_title = cx.new(|cx| InputState::new(window, cx).placeholder("Title"));
        let add_doi = cx.new(|cx| InputState::new(window, cx).placeholder("DOI (optional)"));
        let add_year = cx.new(|cx| InputState::new(window, cx).placeholder("Year (optional)"));
        let add_pdf_path =
            cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/paper.pdf"));
        // The notes editor is a multi-line field, so it is a `TextareaState`
        // rather than an `InputState`.
        let note_editor = cx.new(|cx| TextareaState::new(window, cx));
        let attach_path =
            cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/paper.pdf"));
        let sync_path =
            cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/peer-ops.jsonl"));
        // The Git transport needs a remote and a branch; the branch starts
        // on the one a group repo usually has.
        let sync_remote = cx
            .new(|cx| InputState::new(window, cx).placeholder("git@github.com:you/your-group.git"));
        let sync_branch = cx.new(|cx| InputState::new(window, cx).placeholder("main"));
        let sync_username = cx.new(|cx| InputState::new(window, cx).placeholder("WebDAV username"));
        let sync_password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("WebDAV password (this session only)")
                .masked(true)
        });
        // The collection form keeps its own input state so the field can be
        // reset when the dialog opens again.
        let collection_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("Collection name"));
        let saved_search_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("Saved search name"));
        let saved_search_value = cx.new(|cx| InputState::new(window, cx).placeholder("Value"));
        let tag_name = cx.new(|cx| InputState::new(window, cx).placeholder("Tag name"));
        let tag_input = cx.new(|cx| InputState::new(window, cx).placeholder("Add a tag"));
        let edit_title = cx.new(|cx| InputState::new(window, cx).placeholder("Title"));
        let edit_date = cx.new(|cx| InputState::new(window, cx).placeholder("2024-03-15"));
        let edit_year = cx.new(|cx| InputState::new(window, cx).placeholder("2024"));
        let edit_doi = cx.new(|cx| InputState::new(window, cx).placeholder("10.1000/xyz"));
        let edit_url = cx.new(|cx| InputState::new(window, cx).placeholder("https://…"));
        let edit_container =
            cx.new(|cx| InputState::new(window, cx).placeholder("Journal / proceedings"));
        let edit_volume = cx.new(|cx| InputState::new(window, cx).placeholder("12"));
        let edit_issue = cx.new(|cx| InputState::new(window, cx).placeholder("3"));
        let edit_pages = cx.new(|cx| InputState::new(window, cx).placeholder("123-145"));
        let edit_publisher = cx.new(|cx| InputState::new(window, cx).placeholder("Publisher"));
        let edit_isbn = cx.new(|cx| InputState::new(window, cx).placeholder("978…"));
        let edit_issn = cx.new(|cx| InputState::new(window, cx).placeholder("2049-3630"));
        let edit_edition = cx.new(|cx| InputState::new(window, cx).placeholder("2nd"));
        let edit_arxiv = cx.new(|cx| InputState::new(window, cx).placeholder("1706.03762"));
        let edit_pmid = cx.new(|cx| InputState::new(window, cx).placeholder("12345678"));
        let edit_creators = cx.new(|cx| TextareaState::new(window, cx));
        let edit_abstract = cx.new(|cx| TextareaState::new(window, cx));
        // The command palette keeps its own query, highlight and scroll
        // state; the shell only tells it what the rows are.
        let command_state = cx.new(|cx| CommandState::new(window, cx));
        let theme_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Theme name"));
        let theme_hex_inputs: Vec<Entity<InputState>> = THEME_ROLES
            .iter()
            .map(|_| cx.new(|cx| InputState::new(window, cx).placeholder("#RRGGBB")))
            .collect();
        let theme_pickers: Vec<Entity<ColorPickerState>> = THEME_ROLES
            .iter()
            .map(|_| cx.new(|cx| ColorPickerState::new(window, cx)))
            .collect();
        let theme_io_path =
            cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/theme.json"));
        let backup_path =
            cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/scholara-backup.zip"));
        let feed_name = cx.new(|cx| InputState::new(window, cx).placeholder("Feed name"));
        let feed_url =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://example.org/feed.xml"));

        // The palette shortcut is bound ONCE, here. `bind_keys` adds a
        // binding to the app-wide keymap and asks the windows to refresh, so
        // calling it on every render would grow the keymap and re-trigger the
        // render it is called from. The action itself is declared once, in
        // the `actions!` macro above, because registering the same action
        // name twice panics when the `App` is created.
        cx.bind_keys([
            KeyBinding::new("cmd-k", OpenCommandPalette, Some("Scholara")),
            KeyBinding::new("ctrl-k", OpenCommandPalette, Some("Scholara")),
        ]);

        let (store, error) = match LibraryStore::open(&db_path) {
            Ok(store) => (Some(store), None),
            Err(e) => {
                tracing::warn!(path = %db_path.display(), error = %e, "cannot open library");
                (None, Some(e.to_string()))
            }
        };

        let mut app = Self {
            store,
            db_path,
            error,
            counts: SidebarCounts::default(),
            collections: Vec::new(),
            collapsed_collections: Vec::new(),
            rollup_counts: true,
            saved_searches: Vec::new(),
            feeds: Vec::new(),
            full_text_hits: Vec::new(),
            items: Vec::new(),
            next_cursor: None,
            filter: ItemFilter::default(),
            scope: Scope::All,
            selected: None,
            notes: Vec::new(),
            annotations: Vec::new(),
            search,
            status_message: String::new(),
            _search_subscription: None,
            load_task: None,
            detail_task: None,
            fonts,
            pdf: None,
            pdf_path,
            workspace: Workspace::Library,
            modal: None,
            add_identifier,
            add_busy: false,
            add_manual: false,
            add_pdf_mode: false,
            add_pdf_path,
            add_title,
            add_doi,
            add_year,
            add_kind: ItemType::Preprint,
            add_error: None,
            add_task: None,
            attachments: Vec::new(),
            related: Vec::new(),
            note_editor,
            editing_note: None,
            pending_group: None,
            pending_note: None,
            attach_path,
            sync_path,
            sync_transport: SyncTransport::File,
            sync_remote,
            sync_branch,
            sync_username,
            sync_password,
            attach_task: None,
            sync_task: None,
            note_task: None,
            favorite_task: None,
            reading_task: None,
            retraction_task: None,
            related_task: None,
            delete_task: None,
            delete_target: None,
            delete_return_modal: None,
            delete_error: None,
            trash_items: Vec::new(),
            trash_next_cursor: None,
            purge_target: None,
            purge_all: None,
            purge_error: None,
            trash_task: None,
            command_state,
            palette_actions: Vec::new(),
            palette_paper_count: 0,
            palette_papers: Vec::new(),
            palette_query: String::new(),
            palette_task: None,
            palette_seq: 0,
            palette_reset_selection: false,
            inspector_tags_expanded: false,
            sidebar_tags_expanded: false,
            theme: ThemeId::default(),
            custom_themes: Vec::new(),
            active_custom_theme: None,
            theme_draft: None,
            theme_draft_original: None,
            theme_name_input,
            theme_hex_inputs,
            theme_pickers,
            _theme_subscriptions: Vec::new(),
            pending_theme_inputs: None,
            theme_error: None,
            theme_io_path,
            backup_path,
            backup_status: None,
            backup_restore_armed: false,
            backup_task: None,
            checked_ids: Vec::new(),
            undo_trash_ids: Vec::new(),
            delete_many_targets: None,
            logo: logo::render(palette::logo_stroke()),
            collection_name,
            collection_mode: None,
            tag_name,
            tag_input,
            tag_mode: None,
            tag_color_choice: None,
            tag_error: None,
            tag_task: None,
            edit_title,
            edit_date,
            edit_year,
            edit_doi,
            edit_url,
            edit_container,
            edit_volume,
            edit_issue,
            edit_pages,
            edit_publisher,
            edit_isbn,
            edit_issn,
            edit_edition,
            edit_arxiv,
            edit_pmid,
            edit_creators,
            edit_abstract,
            edit_kind: ItemType::Preprint,
            edit_item_id: None,
            edit_error: None,
            edit_task: None,
            collection_error: None,
            collection_task: None,
            saved_search_name,
            saved_search_value,
            saved_search_field: SearchField::Title,
            saved_search_operator: SearchOperator::Contains,
            saved_search_match: SearchMatchMode::All,
            saved_search_conditions: Vec::new(),
            saved_search_editing: None,
            saved_search_error: None,
            saved_search_confirm_delete: false,
            saved_search_task: None,
            duplicate_groups: Vec::new(),
            duplicates_scanned: false,
            duplicate_task: None,
            zotero_sqlite: cx
                .new(|cx| InputState::new(window, cx).placeholder("~/.zotero/zotero.sqlite")),
            zotero_storage: cx
                .new(|cx| InputState::new(window, cx).placeholder("~/.zotero/storage")),
            import_report: None,
            import_error: None,
            import_task: None,
            feed_name,
            feed_url,
            feed_error: None,
            feed_task: None,
            update_task: None,
            update_state: crate::updater::UpdateState::Idle,
            update_prefs: settings::load().updates,
            citation_style: scholara_bib::Style::Apa,
        };

        // The theme the user picked last time. It is applied before the
        // first frame, so the window never flashes the wrong colours.
        let saved = settings::load();
        app.theme = saved.theme;
        app.custom_themes = saved.custom_themes.clone();
        match saved.active_custom().cloned() {
            Some(custom) => {
                app.apply_custom_theme(&custom, cx);
            }
            None => app.apply_theme(saved.theme, cx),
        }
        // The group this library belongs to, if the user set one up before.
        app.pending_group = Some(saved.group.clone());
        // Do not write the loaded settings straight back on startup.
        // Another window or process may have saved newer preferences
        // after this snapshot was loaded, and rewriting the snapshot
        // would silently undo them. Settings are persisted when the
        // user actually changes them.

        // Typing in the global search re-filters the library list.
        let subscription = cx.subscribe(&app.search, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                let value = this
                    .search
                    .read_with(cx, |state, _| state.value().to_string());
                this.filter.query = (!value.trim().is_empty()).then(|| value.trim().to_string());
                // Search looks through the live library; the trash list
                // is not filtered by it, so typing leaves the trash
                // instead of showing an unfiltered list under a query.
                if (this.scope == Scope::Trash || matches!(this.scope, Scope::SavedSearch(_)))
                    && this.filter.query.is_some()
                {
                    this.scope = Scope::All;
                    this.workspace = Workspace::Library;
                }
                this.reload(cx);
            }
        });

        app._search_subscription = Some(subscription);

        // The custom-theme editor: name, hex fields and colour pickers
        // all edit the draft and preview it live (persisted only on
        // Save). Subscriptions live as long as the app.
        let mut theme_subscriptions = Vec::new();
        theme_subscriptions.push(cx.subscribe(&app.theme_name_input, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                let value = this
                    .theme_name_input
                    .read_with(cx, |state, _| state.value().to_string());
                if let Some(draft) = &mut this.theme_draft {
                    draft.name = value;
                }
                cx.notify();
            }
        }));
        for (index, role) in THEME_ROLES.iter().enumerate() {
            let role = *role;
            let hex_input = app.theme_hex_inputs[index].clone();
            theme_subscriptions.push(cx.subscribe_in(
                &hex_input,
                window,
                move |this, input, event, window, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let value = input.read(cx).value().to_string();
                    this.theme_draft_color_changed(role, &value, window, cx);
                },
            ));
            let picker = app.theme_pickers[index].clone();
            theme_subscriptions.push(cx.subscribe_in(
                &picker,
                window,
                move |this, _, event, window, cx| {
                    if let ColorPickerEvent::Change(Some(color)) = event {
                        let hex = theme::rgba_hex(gpui::Rgba::from(*color));
                        this.theme_draft_color_changed(role, &hex, window, cx);
                    }
                },
            ));
        }
        app._theme_subscriptions = theme_subscriptions;
        if let Some(path) = app.pdf_path.clone() {
            app.open_pdf(path, cx);
        }
        app.reload(cx);
        app.start_update_checks(cx);
        app
    }

    /// Show a message in the status line under the top bar.
    ///
    /// The desktop binary uses it to report that the daemon could not be
    /// started.
    pub fn set_status_message(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.status_message = message.into();
        cx.notify();
    }

    /// Switch the shell to another colour scheme.
    ///
    /// The change is applied to the whole process: every painter asks the
    /// active palette for its colours, so the whole window repaints in the
    /// new scheme. The choice is written to the settings file, so it
    /// survives a restart.
    fn apply_theme(&mut self, id: ThemeId, cx: &mut Context<Self>) {
        theme::set_active_theme(id);
        self.theme = id;
        self.active_custom_theme = None;
        self.refresh_theme_chrome(cx);
    }

    /// Switch the shell to a custom scheme (live preview and the real
    /// thing share this path; persisting is the caller's job).
    fn apply_custom_theme(&mut self, custom: &CustomTheme, cx: &mut Context<Self>) -> bool {
        if !theme::set_active_custom_theme(custom) {
            return false;
        }
        self.active_custom_theme = Some(custom.name.clone());
        self.refresh_theme_chrome(cx);
        true
    }

    /// Repaint the parts that cache the scheme: the component library's
    /// light/dark mode and the brand mark.
    fn refresh_theme_chrome(&mut self, cx: &mut Context<Self>) {
        // The component library draws its own widgets (inputs, buttons)
        // from its own theme, so it has to follow the shell's light/dark
        // choice.
        gpui_component::theme::Theme::change(theme::component_theme_mode(), None, &mut *cx);
        // The mark is drawn in the theme's colour, so it is redrawn too.
        self.logo = logo::render(palette::logo_stroke());
        cx.notify();
    }

    /// The scheme currently in use, in the shared format.
    fn resolved_theme(&self) -> CustomTheme {
        if let Some(name) = &self.active_custom_theme
            && let Some(custom) = self
                .custom_themes
                .iter()
                .find(|theme| theme.name.eq_ignore_ascii_case(name))
        {
            return custom.clone();
        }
        self.theme.custom_theme()
    }

    /// Persist the theme state (built-in fallback, custom list, active
    /// custom) into settings.json, preserving everything else in it.
    fn persist_theme_state(&mut self) -> Result<(), String> {
        let mut saved = settings::load();
        saved.theme = self.theme;
        saved.custom_themes = self.custom_themes.clone();
        saved.active_custom_theme = self.active_custom_theme.clone();
        settings::save(&saved)
    }

    /// Pick a built-in scheme and remember it.
    fn choose_theme(&mut self, id: ThemeId, cx: &mut Context<Self>) {
        self.theme_draft = None;
        self.apply_theme(id, cx);
        match self.persist_theme_state() {
            Ok(()) => {
                self.status_message = format!("Theme: {}", id.label());
            }
            Err(e) => {
                self.status_message = format!("Theme changed, but it could not be saved: {e}");
            }
        }
        cx.notify();
    }

    /// Pick a custom scheme and remember it.
    fn choose_custom_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(custom) = self
            .custom_themes
            .iter()
            .find(|theme| theme.name.eq_ignore_ascii_case(name))
            .cloned()
        else {
            self.theme_error = Some(format!("No custom theme named {name:?}"));
            cx.notify();
            return;
        };
        self.theme_draft = None;
        if !self.apply_custom_theme(&custom, cx) {
            self.theme_error = Some(format!(
                "Theme {:?} has an invalid colour and cannot be applied",
                custom.name
            ));
            cx.notify();
            return;
        }
        match self.persist_theme_state() {
            Ok(()) => {
                self.status_message = format!("Theme: {}", custom.name);
                self.theme_error = None;
            }
            Err(e) => {
                self.status_message = format!("Theme changed, but it could not be saved: {e}");
            }
        }
        cx.notify();
    }

    /// Open the editor on a fresh theme seeded from the active scheme.
    fn open_new_theme(&mut self, cx: &mut Context<Self>) {
        let mut draft = self.resolved_theme();
        draft.name = "My theme".into();
        // A name that does not collide, so Save works first try.
        let mut suffix = 2;
        while self
            .custom_themes
            .iter()
            .any(|theme| theme.name.eq_ignore_ascii_case(&draft.name))
        {
            draft.name = format!("My theme {suffix}");
            suffix += 1;
        }
        self.theme_draft_original = None;
        self.theme_error = None;
        self.pending_theme_inputs = Some(draft.clone());
        self.theme_draft = Some(draft);
        cx.notify();
    }

    /// Open the editor on a stored custom theme, previewing it live.
    fn open_edit_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(draft) = self
            .custom_themes
            .iter()
            .find(|theme| theme.name.eq_ignore_ascii_case(name))
            .cloned()
        else {
            return;
        };
        self.theme_draft_original = Some(draft.name.clone());
        self.theme_error = None;
        self.pending_theme_inputs = Some(draft.clone());
        self.apply_custom_theme(&draft, cx);
        self.theme_draft = Some(draft);
        cx.notify();
    }

    /// Close the editor without saving; the persisted scheme repaints,
    /// undoing the live preview.
    fn cancel_theme_edit(&mut self, cx: &mut Context<Self>) {
        self.theme_draft = None;
        self.theme_draft_original = None;
        self.theme_error = None;
        let saved = settings::load();
        self.theme = saved.theme;
        self.custom_themes = saved.custom_themes.clone();
        match saved.active_custom().cloned() {
            Some(custom) => {
                self.apply_custom_theme(&custom, cx);
            }
            None => self.apply_theme(saved.theme, cx),
        }
        cx.notify();
    }

    /// One editor colour changed (hex field or picker): update the
    /// draft, sync the other control, preview live. Invalid hex keeps
    /// the last good preview and waits for Save to complain properly.
    fn theme_draft_color_changed(
        &mut self,
        role: &'static str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &mut self.theme_draft else {
            return;
        };
        draft.colors.set(role, value.trim().to_owned());
        let draft = draft.clone();
        // Sync hex field and picker to the same value. `set_value`
        // emits no change event, so this cannot feed back.
        if let Some(index) = THEME_ROLES.iter().position(|r| *r == role) {
            let hex_input = self.theme_hex_inputs[index].clone();
            let current = hex_input.read_with(cx, |state, _| state.value().to_string());
            if current != value {
                let value = value.to_owned();
                hex_input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
            if let Some(palette) = theme::Palette::from_custom(&draft) {
                let color = match role {
                    "app_bg" => palette.app_bg,
                    "panel_bg" => palette.panel_bg,
                    "bar_bg" => palette.bar_bg,
                    "card_bg" => palette.card_bg,
                    "card_active_bg" => palette.card_active_bg,
                    "border" => palette.border,
                    "text" => palette.text,
                    "text_muted" => palette.text_muted,
                    "text_faint" => palette.text_faint,
                    "accent" => palette.accent,
                    "tag_bg" => palette.tag_bg,
                    "tag_text" => palette.tag_text,
                    "button_bg" => palette.button_bg,
                    "button_hover_bg" => palette.button_hover_bg,
                    "code_bg" => palette.code_bg,
                    "logo_stroke" => palette.logo_stroke,
                    "logo_badge_bg" => palette.logo_badge_bg,
                    _ => palette.on_accent,
                };
                let picker = self.theme_pickers[index].clone();
                picker.update(cx, |state, cx| {
                    state.set_value(gpui::Hsla::from(color), window, cx);
                });
            }
        }
        // Live preview: paint the draft, persist nothing yet.
        if draft.validate().is_ok() {
            theme::set_active_custom_theme(&draft);
            self.refresh_theme_chrome(cx);
        }
        cx.notify();
    }

    /// Save the draft as a custom theme and make it active.
    fn save_theme_draft(&mut self, cx: &mut Context<Self>) {
        let Some(mut draft) = self.theme_draft.clone() else {
            return;
        };
        draft.name = self
            .theme_name_input
            .read_with(cx, |state, _| state.value().to_string());
        if let Err(e) = draft.validate_custom() {
            self.theme_error = Some(e.to_string());
            cx.notify();
            return;
        }
        let draft = draft.normalized();
        let original = self.theme_draft_original.clone();
        if self.custom_themes.iter().any(|theme| {
            theme.name.eq_ignore_ascii_case(&draft.name)
                && !original
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case(&theme.name))
        }) {
            self.theme_error = Some(format!(
                "A custom theme named {:?} already exists",
                draft.name
            ));
            cx.notify();
            return;
        }
        match original.as_deref().and_then(|name| {
            self.custom_themes
                .iter()
                .position(|theme| theme.name.eq_ignore_ascii_case(name))
        }) {
            Some(index) => self.custom_themes[index] = draft.clone(),
            None => self.custom_themes.push(draft.clone()),
        }
        self.theme_draft = None;
        self.theme_draft_original = None;
        self.theme_error = None;
        self.apply_custom_theme(&draft, cx);
        match self.persist_theme_state() {
            Ok(()) => {
                self.status_message = format!("Theme saved: {}", draft.name);
            }
            Err(e) => {
                self.theme_error = Some(format!("Theme could not be saved: {e}"));
            }
        }
        cx.notify();
    }

    /// Delete a custom theme; the active one falls back to the built-in.
    fn delete_custom_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        let was_active = self
            .active_custom_theme
            .as_deref()
            .is_some_and(|active| active.eq_ignore_ascii_case(name));
        self.custom_themes
            .retain(|theme| !theme.name.eq_ignore_ascii_case(name));
        if self
            .theme_draft_original
            .as_deref()
            .is_some_and(|original| original.eq_ignore_ascii_case(name))
        {
            self.theme_draft = None;
            self.theme_draft_original = None;
        }
        if was_active {
            let fallback = self.theme;
            self.apply_theme(fallback, cx);
        }
        match self.persist_theme_state() {
            Ok(()) => {
                self.status_message = format!("Deleted theme {name:?}");
                self.theme_error = None;
            }
            Err(e) => {
                self.theme_error = Some(format!("Theme could not be deleted: {e}"));
            }
        }
        cx.notify();
    }

    /// Export a theme (the draft when given, else a stored custom theme
    /// or a built-in by name) to the path in the import/export field.
    fn export_theme_file(&mut self, theme: &CustomTheme, cx: &mut Context<Self>) {
        let path = self
            .theme_io_path
            .read_with(cx, |state, _| state.value().to_string());
        let path = path.trim();
        if path.is_empty() {
            self.theme_error = Some("Give a file path to export the theme to.".into());
            cx.notify();
            return;
        }
        if let Err(e) = theme.validate() {
            self.theme_error = Some(e.to_string());
            cx.notify();
            return;
        }
        let text = serde_json::to_string_pretty(&theme.normalized()).unwrap_or_default();
        match std::fs::write(path, format!("{text}\n")) {
            Ok(()) => {
                self.theme_error = None;
                self.status_message = format!("Exported theme {:?} to {path}", theme.name);
            }
            Err(e) => {
                self.theme_error = Some(format!("Could not write {path}: {e}"));
            }
        }
        cx.notify();
    }

    /// Import a theme JSON file from the import/export path field, store
    /// it, and open it in the editor so it previews before applying.
    fn import_theme_file(&mut self, cx: &mut Context<Self>) {
        let path = self
            .theme_io_path
            .read_with(cx, |state, _| state.value().to_string());
        let path = path.trim().to_owned();
        if path.is_empty() {
            self.theme_error = Some("Give a theme JSON file path to import.".into());
            cx.notify();
            return;
        }
        let imported = std::fs::read_to_string(&path)
            .map_err(|e| format!("Could not read {path}: {e}"))
            .and_then(|text| {
                serde_json::from_str::<CustomTheme>(&text)
                    .map_err(|e| format!("{path} is not a theme file: {e}"))
            })
            .and_then(|theme| {
                theme
                    .validate_custom()
                    .map(|()| theme.normalized())
                    .map_err(|e| e.to_string())
            });
        let imported = match imported {
            Ok(theme) => theme,
            Err(e) => {
                self.theme_error = Some(e);
                cx.notify();
                return;
            }
        };
        let warnings: Vec<String> = imported
            .contrast_warnings()
            .iter()
            .map(ToString::to_string)
            .collect();
        match self
            .custom_themes
            .iter()
            .position(|theme| theme.name.eq_ignore_ascii_case(&imported.name))
        {
            Some(index) => self.custom_themes[index] = imported.clone(),
            None => self.custom_themes.push(imported.clone()),
        }
        if let Err(e) = self.persist_theme_state() {
            self.theme_error = Some(format!("Imported theme could not be saved: {e}"));
            cx.notify();
            return;
        }
        self.theme_error = (!warnings.is_empty()).then(|| warnings.join("; "));
        self.status_message = format!("Imported theme {:?}", imported.name);
        self.open_edit_theme(&imported.name.clone(), cx);
    }

    /// The archive path from the backup field, absolute so the daemon
    /// (whose working directory may differ) writes where the user said.
    fn backup_archive_path(&self, cx: &mut Context<Self>) -> Option<PathBuf> {
        let path = self
            .backup_path
            .read_with(cx, |state, _| state.value().to_string());
        let path = path.trim();
        if path.is_empty() {
            return None;
        }
        Some(std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path)))
    }

    /// Back up now, through the daemon (the single writer snapshots
    /// under its lock; docs/BACKUP.md).
    fn backup_now(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.backup_archive_path(cx) else {
            self.backup_status = Some("Give a backup file path first.".into());
            cx.notify();
            return;
        };
        self.backup_restore_armed = false;
        self.backup_status = Some("Backing up…".into());
        let socket = socket_path();
        let settings = settings::config_path();
        let task = cx.spawn(async move |this, cx| {
            let result = daemon_request(
                &socket,
                "library.backup.create",
                serde_json::json!({
                    "path": path.to_string_lossy(),
                    "settings_path": settings.to_string_lossy(),
                }),
            )
            .await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok(report) => {
                        let missing = report["missing_attachments"].as_array().map_or(0, Vec::len);
                        this.backup_status = Some(format!(
                            "Backed up to {} ({} attachments{})",
                            report["path"].as_str().unwrap_or_default(),
                            report["attachments_included"].as_u64().unwrap_or(0),
                            if missing > 0 {
                                format!(", {missing} attachment files not on this device")
                            } else {
                                String::new()
                            }
                        ));
                        this.status_message = "Backup written".into();
                    }
                    Err(e) => {
                        this.backup_status = Some(format!("Backup failed: {e}"));
                    }
                }
                cx.notify();
            });
        });
        self.backup_task = Some(task);
        cx.notify();
    }

    /// Restore from the backup field's archive, through the daemon.
    /// The first click arms it; the confirmation click (in Settings,
    /// with the safety-copy note beside it) runs it.
    fn restore_backup_now(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.backup_archive_path(cx) else {
            self.backup_status = Some("Give a backup file path first.".into());
            cx.notify();
            return;
        };
        if !self.backup_restore_armed {
            self.backup_restore_armed = true;
            self.backup_status = Some(format!(
                "Restore {}? The current library and settings are replaced; \
                 timestamped safety copies are kept beside them.",
                path.display()
            ));
            cx.notify();
            return;
        }
        self.backup_restore_armed = false;
        self.backup_status = Some("Restoring…".into());
        let socket = socket_path();
        let settings_path = settings::config_path();
        let task = cx.spawn(async move |this, cx| {
            let result = daemon_request(
                &socket,
                "library.backup.restore",
                serde_json::json!({
                    "path": path.to_string_lossy(),
                    "settings_path": settings_path.to_string_lossy(),
                }),
            )
            .await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok(report) => {
                        // The library file was replaced: reopen the
                        // read handle, drop selection state, and pick
                        // up the restored settings/theme.
                        if let Some(store) = &this.store {
                            let _ = store.reopen();
                        }
                        this.selected = None;
                        this.checked_ids.clear();
                        this.undo_trash_ids.clear();
                        let saved = settings::load();
                        this.theme = saved.theme;
                        this.custom_themes = saved.custom_themes.clone();
                        this.theme_draft = None;
                        match saved.active_custom().cloned() {
                            Some(custom) => {
                                this.apply_custom_theme(&custom, cx);
                            }
                            None => this.apply_theme(saved.theme, cx),
                        }
                        this.backup_status = Some(format!(
                            "Restored backup from {}. Safety copy of the previous library: {}",
                            report["created_at"].as_str().unwrap_or_default(),
                            report["safety_db"]
                                .as_str()
                                .unwrap_or("(none — there was no library yet)")
                        ));
                        this.status_message = "Library restored from backup".into();
                        this.reload(cx);
                    }
                    Err(e) => {
                        this.backup_status = Some(format!("Restore failed: {e}"));
                    }
                }
                cx.notify();
            });
        });
        self.backup_task = Some(task);
        cx.notify();
    }

    /// Open the collection dialog for a new collection, optionally as a
    /// subcollection of `parent` (id + name).
    fn open_new_collection(
        &mut self,
        parent: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.collection_mode = Some(CollectionMode::Create { parent });
        self.collection_error = None;
        self.collection_name
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.modal = Some(Modal::Collection);
        cx.notify();
    }

    /// Open the collection dialog to rename an existing collection.
    fn open_rename_collection(
        &mut self,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.collection_mode = Some(CollectionMode::Rename {
            id: id.clone(),
            name: name.clone(),
        });
        self.collection_error = None;
        self.collection_name
            .update(cx, |state, cx| state.set_value(&name, window, cx));
        self.modal = Some(Modal::Collection);
        cx.notify();
    }

    /// Ask before deleting a collection.
    ///
    /// The papers in it are not deleted — only the collection is — but a
    /// misclick that empties the sidebar is still worth a confirmation.
    fn confirm_delete_collection(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        self.collection_mode = Some(CollectionMode::Delete { id, name });
        self.collection_error = None;
        self.modal = Some(Modal::Collection);
        cx.notify();
    }

    /// Create or rename the collection the dialog is about.
    ///
    /// Both are an upsert: a rename keeps the id and the parent, and only
    /// changes the name. The write goes to the daemon — the app never opens
    /// `library.sqlite` for writing (AGENTS.md §3.2).
    fn submit_collection(&mut self, cx: &mut Context<Self>) {
        let name = self
            .collection_name
            .read_with(cx, |state, _| state.value().to_string());
        let name = name.trim().to_string();
        if name.is_empty() {
            self.collection_error = Some("Give the collection a name.".into());
            cx.notify();
            return;
        }
        let socket = socket_path();
        let now = now_millis();
        let mode = self
            .collection_mode
            .clone()
            .unwrap_or(CollectionMode::Create { parent: None });

        let collection = match &mode {
            CollectionMode::Create { parent } => Collection {
                id: ulid(),
                name,
                parent_id: parent.as_ref().map(|(id, _)| id.clone()),
            },
            CollectionMode::Rename { id, .. } => {
                // Keep the parent it already has: an upsert writes the whole
                // row, so a missing parent would move the collection to the
                // top of the tree.
                let parent_id = self
                    .collections
                    .iter()
                    .find(|c| &c.id == id)
                    .and_then(|c| c.parent_id.clone());
                Collection {
                    id: id.clone(),
                    name,
                    parent_id,
                }
            }
            CollectionMode::Delete { .. } => {
                self.submit_delete_collection(cx);
                return;
            }
        };

        let task = cx.spawn(async move |this, cx| {
            let result = upsert_collection(&socket, &collection, now).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok(()) => {
                        this.status_message = format!("Collection “{}” saved", collection.name);
                        this.modal = None;
                        this.reload(cx);
                    }
                    Err(e) => {
                        this.collection_error = Some(format!("Could not save the collection: {e}"));
                    }
                }
                cx.notify();
            });
        });
        self.collection_task = Some(task);
    }

    /// Delete the collection the dialog is about to confirm.
    fn submit_delete_collection(&mut self, cx: &mut Context<Self>) {
        let Some(CollectionMode::Delete { id, name }) = self.collection_mode.clone() else {
            return;
        };
        let socket = socket_path();
        let now = now_millis();

        let task = cx.spawn(async move |this, cx| {
            let result = delete_collection(&socket, &id, now).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok(()) => {
                        this.status_message = format!("Deleted the collection “{name}”");
                        this.modal = None;
                        // The deleted collection must not stay selected.
                        if this.filter.collection_id.as_deref() == Some(id.as_str()) {
                            this.filter.collection_id = None;
                        }
                        this.reload(cx);
                    }
                    Err(e) => {
                        this.collection_error =
                            Some(format!("Could not delete the collection: {e}"));
                    }
                }
                cx.notify();
            });
        });
        self.collection_task = Some(task);
    }

    /// Look for records that look like the same paper and show them.
    fn open_duplicates(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let task = cx.spawn(async move |this, cx| {
            // The scan reads every title, so it runs on the background
            // executor rather than on the UI thread.
            let groups = cx
                .background_executor()
                .spawn(async move { store.duplicates() })
                .await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match groups {
                    Ok(groups) => {
                        this.duplicate_groups = groups;
                        this.duplicates_scanned = true;
                    }
                    Err(e) => {
                        this.status_message = format!("Could not look for duplicates: {e}");
                    }
                }
                this.modal = Some(Modal::Duplicates);
                cx.notify();
            });
        });
        self.duplicate_task = Some(task);
    }

    /// Ask before moving a paper to the trash (issue #13).
    ///
    /// Trashing is restorable, but it used to happen on a single click
    /// with no way back except finding the Trash scope — and the
    /// permanent delete already asked. Both now confirm, with the
    /// wording saying which one is reversible. `return_modal` is where
    /// Cancel (and a successful delete) lands: the duplicates dialog
    /// when the paper was removed from there, the library otherwise.
    fn confirm_delete_paper(
        &mut self,
        id: String,
        title: String,
        return_modal: Option<Modal>,
        cx: &mut Context<Self>,
    ) {
        self.delete_target = Some((id, title));
        self.delete_many_targets = None;
        self.delete_return_modal = return_modal;
        self.delete_error = None;
        self.modal = Some(Modal::DeletePaper);
        cx.notify();
    }

    /// Ask before moving the selected paper to the trash.
    fn confirm_delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.selected.clone() else {
            return;
        };
        self.confirm_delete_paper(item.id, item.title, None, cx);
    }

    /// Tick or untick a paper in the library list.
    fn toggle_checked(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(index) = self.checked_ids.iter().position(|checked| checked == &id) {
            self.checked_ids.remove(index);
        } else {
            self.checked_ids.push(id);
        }
        cx.notify();
    }

    /// Tick every paper currently shown in the library list.
    fn select_all_checked(&mut self, cx: &mut Context<Self>) {
        for item in &self.items {
            if !self.checked_ids.contains(&item.id) {
                self.checked_ids.push(item.id.clone());
            }
        }
        cx.notify();
    }

    /// Untick every ticked paper.
    fn deselect_all_checked(&mut self, cx: &mut Context<Self>) {
        self.checked_ids.clear();
        cx.notify();
    }

    /// Ask before moving every ticked paper to the trash.
    fn confirm_delete_checked(&mut self, cx: &mut Context<Self>) {
        if self.checked_ids.is_empty() {
            return;
        }
        let targets: Vec<(String, String)> = self
            .checked_ids
            .iter()
            .map(|id| {
                let title = self
                    .items
                    .iter()
                    .find(|item| &item.id == id)
                    .map(|item| item.title.clone())
                    .unwrap_or_else(|| id.clone());
                (id.clone(), title)
            })
            .collect();
        self.delete_many_targets = Some(targets);
        self.delete_target = None;
        self.delete_return_modal = None;
        self.delete_error = None;
        self.modal = Some(Modal::DeletePaper);
        cx.notify();
    }

    /// Move every paper the dialog is about to the trash, through the
    /// daemon, and offer Undo in the status line afterwards.
    fn submit_delete_many(&mut self, cx: &mut Context<Self>) {
        let Some(targets) = self.delete_many_targets.clone() else {
            return;
        };
        let ids: Vec<String> = targets.iter().map(|(id, _)| id.clone()).collect();
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = delete_many_items(&socket, &ids).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok((deleted, failed)) => {
                    let count = deleted.len();
                    this.undo_trash_ids = deleted.clone();
                    this.checked_ids
                        .retain(|id| !deleted.iter().any(|done| done == id));
                    if this
                        .selected
                        .as_ref()
                        .is_some_and(|item| deleted.iter().any(|done| done == &item.id))
                    {
                        this.selected = None;
                        this.notes.clear();
                        this.annotations.clear();
                        this.attachments.clear();
                    }
                    this.delete_many_targets = None;
                    this.modal = None;
                    this.status_message = if failed.is_empty() {
                        format!(
                            "Moved {count} paper{} to the trash — Undo restores them",
                            if count == 1 { "" } else { "s" }
                        )
                    } else {
                        format!(
                            "Moved {count} to the trash; {} could not be deleted",
                            failed.len()
                        )
                    };
                    this.reload(cx);
                }
                Err(e) => {
                    this.delete_error = Some(format!("Could not delete: {e}"));
                    cx.notify();
                }
            });
        });
        self.delete_task = Some(task);
    }

    /// Undo the last move-to-trash: restore those papers.
    fn undo_trash(&mut self, cx: &mut Context<Self>) {
        if self.undo_trash_ids.is_empty() {
            return;
        }
        let ids = std::mem::take(&mut self.undo_trash_ids);
        let count = ids.len();
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let mut restored = 0;
            let mut first_error = None;
            for id in &ids {
                match restore_item(&socket, id).await {
                    Ok(()) => restored += 1,
                    Err(e) => {
                        if first_error.is_none() {
                            first_error = Some(e);
                        }
                    }
                }
            }
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                this.status_message = match first_error {
                    None => format!(
                        "Restored {restored} paper{} from the trash",
                        if restored == 1 { "" } else { "s" }
                    ),
                    Some(e) => format!("Restored {restored} of {count}; {e}"),
                };
                this.reload(cx);
            });
        });
        self.trash_task = Some(task);
    }

    /// Move the paper the dialog is about to the trash, through the
    /// daemon. The dialog stays open on failure.
    fn submit_delete_paper(&mut self, cx: &mut Context<Self>) {
        if self.delete_many_targets.is_some() {
            self.submit_delete_many(cx);
            return;
        }
        let Some((id, title)) = self.delete_target.clone() else {
            return;
        };
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = delete_item(&socket, &id).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(()) => {
                    this.status_message =
                        format!("Moved “{title}” to the trash — Undo restores it");
                    this.undo_trash_ids = vec![id.clone()];
                    this.checked_ids.retain(|checked| checked != &id);
                    if this.selected.as_ref().is_some_and(|item| item.id == id) {
                        this.selected = None;
                        this.notes.clear();
                        this.annotations.clear();
                        this.attachments.clear();
                    }
                    this.duplicate_groups.retain_mut(|group| {
                        group.items.retain(|item| item.id != id);
                        !group.items.is_empty()
                    });
                    this.delete_target = None;
                    this.modal = this.delete_return_modal.take();
                    this.reload(cx);
                }
                Err(e) => {
                    this.delete_error = Some(format!("Could not delete: {e}"));
                    cx.notify();
                }
            });
        });
        self.delete_task = Some(task);
    }

    /// Merge a duplicate group into its first record, one drop at a time.
    fn merge_duplicates(&mut self, keep_id: String, drop_ids: Vec<String>, cx: &mut Context<Self>) {
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    for drop_id in &drop_ids {
                        daemon_request(
                            &socket,
                            "library.duplicates.merge",
                            serde_json::json!({
                                "keep_id": keep_id,
                                "drop_id": drop_id,
                            }),
                        )
                        .await?;
                    }
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(()) => {
                    this.status_message = "Duplicates merged into the first record".to_string();
                    this.modal = None;
                    this.reload(cx);
                }
                Err(e) => {
                    this.status_message = format!("Could not merge duplicates: {e}");
                    cx.notify();
                }
            });
        });
        self.duplicate_task = Some(task);
    }

    /// The shared-core view of the update preferences.
    fn core_update_prefs(&self) -> scholara_core::update::UpdatePrefs {
        scholara_core::update::UpdatePrefs {
            check: self.update_prefs.check,
            auto_install: self.update_prefs.auto_install,
            dismissed_version: self.update_prefs.dismissed_version.clone(),
            last_check_unix: self.update_prefs.last_check_unix,
        }
    }

    /// Start the background update-check loop: wake shortly after
    /// launch, then hourly; `run_update_check` itself enforces the
    /// at-most-once-a-day rule from the persisted last-check time.
    /// No-op when checks are disabled in settings.
    fn start_update_checks(&mut self, cx: &mut Context<Self>) {
        if self.update_task.is_some() || !self.update_prefs.check {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            let mut delay = std::time::Duration::from_secs(5);
            loop {
                cx.background_executor().timer(delay).await;
                delay = std::time::Duration::from_secs(60 * 60);
                if this
                    .update(cx, |this, cx| this.run_update_check(false, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.update_task = Some(task);
    }

    /// One update check against GitHub Releases (shared logic in
    /// `scholara_core::update`): a prerelease build is offered newer
    /// prereleases and stable releases; a stable build only stable.
    ///
    /// `manual` (the Settings button) always runs and always reports;
    /// the background loop honours the toggle and the once-a-day rule.
    /// Nothing installs here — a newer release becomes a banner the
    /// user acts on. Offline is a quiet status line, never a crash.
    fn run_update_check(&mut self, manual: bool, cx: &mut Context<Self>) {
        use crate::updater::UpdateState;
        if matches!(
            self.update_state,
            UpdateState::Checking | UpdateState::Downloading
        ) {
            return;
        }
        if let UpdateState::Installed(tag) = &self.update_state {
            // Already installed and awaiting restart: a check can only
            // talk the user into downloading the same version again.
            if manual {
                self.status_message = format!("Scholara {tag} installed — restart to use it");
                cx.notify();
            }
            return;
        }
        if !manual
            && !crate::updater::due_for_auto_check(
                &self.core_update_prefs(),
                crate::updater::now_unix(),
            )
        {
            return;
        }
        // A banner already showing survives a re-check (including a
        // failed one); only a completed answer replaces it.
        let prior_available = match &self.update_state {
            UpdateState::Available(info) => Some(info.clone()),
            _ => None,
        };
        if prior_available.is_none() {
            self.update_state = UpdateState::Checking;
        }
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::updater::fetch_newest_blocking(
                        env!("CARGO_PKG_VERSION"),
                        &crate::updater::Platform::current(crate::updater::InstallKind::Desktop),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // Any completed attempt counts for the once-a-day
                // rule, so an offline machine is not retried hourly.
                this.save_update_prefs(|u| u.last_check_unix = crate::updater::now_unix(), cx);
                let prefs = this.update_prefs.clone();
                if !manual && !prefs.check {
                    // Toggled off while this check was in flight: the
                    // answer lands nowhere.
                    this.update_state = UpdateState::Idle;
                } else {
                    match result {
                        Err(e) => {
                            if let Some(info) = &prior_available {
                                this.update_state = UpdateState::Available(info.clone());
                            } else {
                                this.update_state = UpdateState::Idle;
                            }
                            if manual {
                                this.status_message = format!("Couldn't check for updates: {e}");
                            }
                        }
                        Ok(None) => {
                            if let Some(info) = &prior_available {
                                this.update_state = UpdateState::Available(info.clone());
                            } else {
                                this.update_state = UpdateState::Idle;
                                if manual {
                                    this.status_message = format!(
                                        "No release found yet — you're on v{}",
                                        env!("CARGO_PKG_VERSION")
                                    );
                                }
                            }
                        }
                        Ok(Some(info)) => {
                            let newer =
                                crate::updater::is_newer(&info.tag, env!("CARGO_PKG_VERSION"));
                            if manual && newer {
                                // Asking explicitly overrides an old dismissal.
                                this.save_update_prefs(|u| u.dismissed_version.clear(), cx);
                            }
                            if !newer {
                                if let Some(prior) = &prior_available {
                                    this.update_state = UpdateState::Available(prior.clone());
                                } else {
                                    this.update_state = UpdateState::Idle;
                                    if manual {
                                        this.status_message = format!(
                                            "You're on the latest release (v{})",
                                            env!("CARGO_PKG_VERSION")
                                        );
                                    }
                                }
                            } else if !manual
                                && crate::updater::same_version(&info.tag, &prefs.dismissed_version)
                            {
                                // Dismissed before: stay quiet until a
                                // different version appears.
                                this.update_state = UpdateState::Idle;
                            } else {
                                this.update_state = UpdateState::Available(info);
                            }
                        }
                    }
                }
                cx.notify();
            });
        });
        task.detach();
    }

    /// The banner's "Update now" — the user's explicit consent.
    ///
    /// Running as an AppImage: download beside it, verify, keep a
    /// timestamped backup of the old AppImage, replace in place; the
    /// restart still waits for the user. Every other desktop package:
    /// download (verified) into Downloads/cache, reveal it, and say
    /// how to finish — a running Windows/macOS app cannot replace
    /// itself, and nothing installs silently.
    fn update_now(&mut self, info: crate::updater::ReleaseInfo, cx: &mut Context<Self>) {
        use crate::updater::UpdateState;
        let Some(asset) = info.asset() else {
            // No asset for this platform: the release page is the way.
            crate::updater::open_url(&info.page_url);
            self.status_message = format!("Opening the {} release page", info.tag);
            cx.notify();
            return;
        };
        self.update_state = UpdateState::Downloading;
        self.status_message = format!("Downloading Scholara {}…", info.tag);
        cx.notify();
        let tag = info.tag.clone();
        let bg_tag = tag.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let tag = bg_tag;
                    let platform =
                        crate::updater::Platform::current(crate::updater::InstallKind::Desktop);
                    if let Some(appimage) = crate::updater::current_appimage()
                        && crate::updater::is_appimage_name(&asset.name)
                    {
                        // Replace in place, with backup. If the
                        // AppImage's folder is not writable, fall
                        // back to a plain download + instructions.
                        if let Some(parent) = appimage.parent() {
                            match crate::updater::download_asset_blocking(&asset, parent) {
                                Ok(downloaded) => {
                                    match crate::updater::replace_with_backup(
                                        &downloaded,
                                        &appimage,
                                    ) {
                                        Ok(backup) => {
                                            return Ok((
                                                UpdateState::Installed(tag.clone()),
                                                format!(
                                                    "Scholara {tag} installed — restart to use it \
                                                     (old version kept at {})",
                                                    backup.display()
                                                ),
                                            ));
                                        }
                                        Err(e) => return Err(e),
                                    }
                                }
                                Err(_) => {
                                    // Fall through to Downloads below.
                                }
                            }
                        }
                    }
                    let dir = crate::updater::downloads_dir();
                    let downloaded = crate::updater::download_asset_blocking(&asset, &dir)?;
                    crate::updater::reveal_path(&downloaded);
                    let instructions = crate::updater::install_instructions(&platform, &downloaded);
                    Ok((
                        UpdateState::Downloaded(downloaded.display().to_string()),
                        instructions,
                    ))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((state, message)) => {
                        if matches!(state, UpdateState::Installed(_)) {
                            this.save_update_prefs(|u| u.dismissed_version = tag.clone(), cx);
                        }
                        this.update_state = state;
                        this.status_message = message;
                    }
                    Err(e) => {
                        this.update_state = UpdateState::Available(info.clone());
                        this.status_message = format!("Update failed: {e}");
                    }
                }
                cx.notify();
            });
        });
        task.detach();
    }

    /// Relaunch the just-replaced AppImage, then quit this instance.
    fn restart_update(&mut self, cx: &mut Context<Self>) {
        let Some(path) = crate::updater::current_appimage() else {
            return;
        };
        match crate::updater::restart_appimage(&path) {
            Ok(()) => cx.quit(),
            Err(e) => {
                self.status_message = format!("Could not restart: {e}");
                cx.notify();
            }
        }
    }

    /// Load-modify-save for the update preferences, like `choose_theme`.
    fn save_update_prefs(
        &mut self,
        mutate: impl FnOnce(&mut settings::UpdateSettings),
        cx: &mut Context<Self>,
    ) {
        let mut saved = settings::load();
        mutate(&mut saved.updates);
        match settings::save(&saved) {
            Ok(()) => self.update_prefs = saved.updates.clone(),
            Err(e) => {
                self.status_message = format!("Settings could not be saved: {e}");
            }
        }
        cx.notify();
    }

    fn toggle_update_check(&mut self, cx: &mut Context<Self>) {
        let on = !self.update_prefs.check;
        self.save_update_prefs(|u| u.check = on, cx);
        self.status_message = if on {
            "Automatic update checks on".to_string()
        } else {
            "Automatic update checks off".to_string()
        };
        if on {
            self.start_update_checks(cx);
            self.run_update_check(true, cx);
        } else {
            self.turn_off_auto_check(cx);
        }
        cx.notify();
    }

    /// Stop automatic checks (Settings toggle and the banner's
    /// "Turn off auto-check" share this). A download already in
    /// flight cannot be recalled and will finish; manual checks from
    /// Settings still work.
    fn turn_off_auto_check(&mut self, cx: &mut Context<Self>) {
        if self.update_prefs.check {
            self.save_update_prefs(|u| u.check = false, cx);
        }
        // Dropping the task cancels the loop.
        self.update_task = None;
        if matches!(self.update_state, crate::updater::UpdateState::Available(_)) {
            self.update_state = crate::updater::UpdateState::Idle;
        }
        self.status_message =
            "Automatic update checks off — manual checks still work in Settings".to_string();
        cx.notify();
    }

    /// The one-line summary shown under the Settings toggles.
    fn update_state_line(&self) -> String {
        use crate::updater::UpdateState;
        match &self.update_state {
            UpdateState::Idle => {
                let last = if self.update_prefs.last_check_unix > 0 {
                    trashed_date(self.update_prefs.last_check_unix.saturating_mul(1000))
                } else {
                    "never".to_string()
                };
                format!(
                    "Scholara v{} · Last checked: {last}",
                    env!("CARGO_PKG_VERSION")
                )
            }
            UpdateState::Checking => "Checking for updates…".to_string(),
            UpdateState::Available(info) => format!("Update available: {}", info.tag),
            UpdateState::Downloading => "Downloading update…".to_string(),
            UpdateState::Downloaded(path) => format!("Update downloaded to {path}"),
            UpdateState::Installed(tag) => format!("{tag} installed — restart to use it"),
        }
    }

    /// The update banner under the top bar, when there is something to
    /// act on: "Update available vX — Update now / Later / Turn off
    /// auto-check", a downloaded package, or one already installed.
    fn update_banner(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Option<Div> {
        use crate::updater::UpdateState;
        // (text, primary button, tag "Later" dismisses, show turn-off)
        let (text, primary, dismissed_tag, show_turn_off): (
            String,
            gpui::AnyElement,
            Option<String>,
            bool,
        ) = match &self.update_state {
            UpdateState::Available(info) => {
                let info = info.clone();
                let tag = info.tag.clone();
                let primary = self.action_button(
                    "btn-update-install",
                    "Update now",
                    entity.clone(),
                    move |this, cx| this.update_now(info.clone(), cx),
                );
                (
                    format!("Update available: Scholara {tag}"),
                    primary.into_any_element(),
                    Some(tag),
                    true,
                )
            }
            UpdateState::Downloaded(path) => {
                let shown_path = path.clone();
                let path = path.clone();
                let primary = self.action_button(
                    "btn-update-show-file",
                    "Show file",
                    entity.clone(),
                    move |_this, _cx| {
                        crate::updater::reveal_path(std::path::Path::new(&path));
                    },
                );
                (
                    format!("Update downloaded to {shown_path} — install it to finish"),
                    primary.into_any_element(),
                    None,
                    false,
                )
            }
            UpdateState::Installed(tag) => {
                let primary = self.action_button(
                    "btn-update-restart",
                    "Restart now",
                    entity.clone(),
                    |this, cx| this.restart_update(cx),
                );
                (
                    format!("Scholara {tag} installed — restart to use it"),
                    primary.into_any_element(),
                    Some(tag.clone()),
                    false,
                )
            }
            _ => return None,
        };
        let dismiss = self.action_button(
            "btn-update-dismiss",
            "Later",
            entity.clone(),
            move |this, cx| {
                if let Some(tag) = &dismissed_tag {
                    let tag = tag.clone();
                    this.save_update_prefs(|u| u.dismissed_version = tag, cx);
                }
                this.update_state = UpdateState::Idle;
                cx.notify();
            },
        );
        let mut banner = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .px(px(16.))
            .py(px(8.))
            .bg(palette::card_active_bg())
            .border_b_1()
            .border_color(palette::accent())
            .child(
                div()
                    .flex_shrink_0()
                    .size(px(32.))
                    .rounded_md()
                    .bg(palette::tag_bg())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(palette::accent())
                    .child(crate::icons::download(17.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .child(text),
            )
            .child(primary)
            .child(dismiss);
        if show_turn_off {
            banner = banner.child(self.action_button(
                "btn-update-turn-off",
                "Turn off auto-check",
                entity,
                |this, cx| this.turn_off_auto_check(cx),
            ));
        }
        Some(banner)
    }

    /// Zoom the open PDF from the keyboard (Ctrl/Cmd + `+`/`-`/`0`).
    ///
    /// Guarded twice over: only in the PDF workspace, and never while a
    /// dialog (palette included) is open — plain keys always pass
    /// through to text fields untouched (see `pdf::zoom_action`).
    fn pdf_zoom_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.workspace != Workspace::Pdf {
            return;
        }
        let Some(pane) = &self.pdf else { return };
        let action = crate::pdf::zoom_action(
            &ev.keystroke.key,
            ev.keystroke.modifiers.control,
            ev.keystroke.modifiers.platform,
        );
        let Some(action) = action else { return };
        // Ours: keep it from reaching anything behind the PDF workspace.
        cx.stop_propagation();
        match action {
            crate::pdf::PdfZoom::In => pane.update(cx, |pane, cx| pane.zoom_by(1, cx)),
            crate::pdf::PdfZoom::Out => pane.update(cx, |pane, cx| pane.zoom_by(-1, cx)),
            crate::pdf::PdfZoom::Reset => pane.update(cx, |pane, cx| pane.reset_zoom(cx)),
        }
    }

    /// Open a PDF in the centre workspace.
    fn open_pdf(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let item_id = self.selected.as_ref().map(|item| item.id.clone());
        self.open_pdf_for(path, item_id, None, cx);
    }

    /// Open the first downloaded PDF attachment of `item_id` at `page`
    /// (a full-text passage click lands on the matched page).
    fn open_passage(&mut self, item_id: String, page: Option<i32>, cx: &mut Context<Self>) {
        self.select(item_id.clone(), cx);
        let path = self.store.as_ref().and_then(|store| {
            store
                .attachments(&item_id)
                .ok()?
                .into_iter()
                .filter(|a| a.downloaded)
                .find_map(|a| a.blob_hash.map(|hash| store.blob_path(&hash)))
        });
        match path {
            Some(path) => {
                let start = page.unwrap_or(0).max(0) as u32;
                self.open_pdf_for(path, Some(item_id), Some(start), cx);
            }
            None => {
                self.status_message =
                    "That passage's PDF is not downloaded on this device".to_string();
                cx.notify();
            }
        }
    }

    fn open_pdf_for(
        &mut self,
        path: PathBuf,
        item_id: Option<String>,
        at_page: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        if !path.exists() {
            self.status_message = format!("No such PDF: {}", path.display());
            cx.notify();
            return;
        }
        let start_page = at_page.unwrap_or_else(|| {
            item_id
                .as_ref()
                .and_then(|id| {
                    self.store
                        .as_ref()
                        .and_then(|store| store.reading_state(id).ok().flatten())
                })
                .and_then(|(_, _, page)| page)
                .unwrap_or(0)
                .max(0) as u32
        });
        let shown = path.clone();
        let pane = cx.new(|cx| PdfPane::open_at(path, item_id, start_page, cx));
        self.pdf = Some(pane);
        self.workspace = Workspace::Pdf;
        self.status_message = format!("Opened {}", shown.display());
        cx.notify();
    }

    /// Re-run the current query: counts, collections and the first page.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let filter = self.filter.clone();
        let saved_id = match &self.scope {
            Scope::SavedSearch(id) => Some(id.clone()),
            _ => None,
        };
        let sort = self.filter.sort;

        let task = cx.spawn(async move |this, cx| {
            // SQLite reads must not block the UI thread.
            let result = cx
                .background_executor()
                .spawn(async move {
                    let counts = store.counts();
                    let collections = store.collections();
                    let saved = store.saved_searches();
                    let feeds = store.feeds().unwrap_or_default();
                    let hits = match filter.query.as_deref() {
                        Some(q) if !q.trim().is_empty() => {
                            store.search_full_text(q, 20).unwrap_or_default()
                        }
                        _ => Vec::new(),
                    };
                    let page = match &saved_id {
                        Some(id) => store.saved_search_page(id, None, PAGE_SIZE, sort),
                        None => store.page(None, PAGE_SIZE, &filter),
                    };
                    // The first trash page rides along: it feeds both
                    // the sidebar count and the trash view, so neither
                    // needs a second round trip to be honest.
                    let trash = store.trash_page(None, PAGE_SIZE);
                    (counts, collections, saved, feeds, hits, page, trash)
                })
                .await;

            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                let (counts, collections, saved, feeds, hits, page, trash) = result;
                match (counts, collections, saved, feeds, hits, page, trash) {
                    (Ok(counts), Ok(collections), Ok(saved), feeds, hits, Ok(page), Ok(trash)) => {
                        this.counts = counts;
                        this.collections = collections;
                        this.saved_searches = saved;
                        this.feeds = feeds;
                        this.full_text_hits = hits;
                        this.items = page.items;
                        this.next_cursor = page.next_cursor;
                        this.trash_items = trash.items;
                        this.trash_next_cursor = trash.next_cursor;
                        this.error = None;
                    }
                    (Err(e), _, _, _, _, _, _)
                    | (_, Err(e), _, _, _, _, _)
                    | (_, _, Err(e), _, _, _, _)
                    | (_, _, _, _, _, Err(e), _)
                    | (_, _, _, _, _, _, Err(e)) => {
                        this.error = Some(e.to_string());
                    }
                }
                cx.notify();
            });
        });
        self.load_task = Some(task);
    }

    /// Append the next keyset page.
    fn load_more(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let Some(cursor) = self.next_cursor.clone() else {
            return;
        };
        let filter = self.filter.clone();
        let saved_id = match &self.scope {
            Scope::SavedSearch(id) => Some(id.clone()),
            _ => None,
        };
        let sort = self.filter.sort;

        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match &saved_id {
                        Some(id) => store.saved_search_page(id, Some(&cursor), PAGE_SIZE, sort),
                        None => store.page(Some(&cursor), PAGE_SIZE, &filter),
                    }
                })
                .await;

            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok(page) => {
                        this.items.extend(page.items);
                        this.next_cursor = page.next_cursor;
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        });
        self.load_task = Some(task);
    }

    /// Append the next keyset page of the trash.
    fn load_more_trash(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let Some(cursor) = self.trash_next_cursor.clone() else {
            return;
        };

        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { store.trash_page(Some(&cursor), PAGE_SIZE) })
                .await;

            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok(page) => {
                        this.trash_items.extend(page.items);
                        this.trash_next_cursor = page.next_cursor;
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        });
        self.load_task = Some(task);
    }

    /// Switch the library scope (All / Favorites / Unfiled / Trash).
    fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.checked_ids.clear();
        self.scope = scope.clone();
        self.workspace = Workspace::Library;
        self.filter.collection_id = None;
        self.filter.clear_tags();
        self.filter.favorites = match scope {
            Scope::Favorites => Some(true),
            _ => None,
        };
        self.filter.unfiled = match scope {
            Scope::Unfiled => Some(true),
            _ => None,
        };
        self.filter.reading_statuses = match scope {
            Scope::ReadingQueue => vec!["unread".into(), "reading".into()],
            _ => Vec::new(),
        };
        self.filter.retracted = match scope {
            Scope::Retracted => Some(true),
            _ => None,
        };
        self.filter.sort = match scope {
            Scope::ReadingQueue => scholara_models::ItemSort::PriorityQueue,
            _ => scholara_models::ItemSort::AddedOldest,
        };
        if scope == Scope::Trash {
            // The inspector describes a live paper; a trashed one is
            // restored or purged from its card, not inspected.
            self.selected = None;
            self.notes.clear();
            self.annotations.clear();
            self.attachments.clear();
        }
        self.reload(cx);
    }

    /// Restore one trashed paper to the library, through the daemon.
    fn restore_trashed(&mut self, id: String, title: String, cx: &mut Context<Self>) {
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = restore_item(&socket, &id).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(()) => {
                    this.status_message = format!("Restored “{title}”");
                    this.reload(cx);
                }
                Err(e) => {
                    this.status_message = format!("Could not restore: {e}");
                    cx.notify();
                }
            });
        });
        self.trash_task = Some(task);
    }

    /// Ask before permanently deleting a trashed paper.
    ///
    /// Permanent delete is the one irreversible action in the app —
    /// the record, its notes and its attachments go for good — so it
    /// gets the same confirmation dialog as deleting a collection.
    fn confirm_purge(&mut self, id: String, title: String, cx: &mut Context<Self>) {
        self.purge_target = Some((id, title));
        self.purge_all = None;
        self.purge_error = None;
        self.modal = Some(Modal::PurgePaper);
        cx.notify();
    }

    /// Ask before emptying the whole trash.
    fn confirm_empty_trash(&mut self, cx: &mut Context<Self>) {
        self.purge_target = None;
        self.purge_all = Some(self.counts.trash);
        self.purge_error = None;
        self.modal = Some(Modal::PurgePaper);
        cx.notify();
    }

    /// Permanently delete the paper (or the whole trash) the dialog is
    /// about, through the daemon. The dialog stays open on failure.
    fn submit_purge(&mut self, cx: &mut Context<Self>) {
        if self.purge_all.is_some() {
            let socket = socket_path();
            let now = now_millis();
            let task = cx.spawn(async move |this, cx| {
                let result = empty_trash(&socket, now).await;
                let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                    Ok(n) => {
                        this.status_message = format!("Emptied the trash ({n} papers)");
                        this.purge_all = None;
                        this.modal = None;
                        this.reload(cx);
                    }
                    Err(e) => {
                        this.purge_error = Some(format!("Could not empty the trash: {e}"));
                        cx.notify();
                    }
                });
            });
            self.trash_task = Some(task);
            return;
        }
        let Some((id, title)) = self.purge_target.clone() else {
            return;
        };
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = delete_item_permanent(&socket, &id).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(()) => {
                    this.status_message = format!("Permanently deleted “{title}”");
                    this.purge_target = None;
                    this.modal = None;
                    this.reload(cx);
                }
                Err(e) => {
                    this.purge_error = Some(format!("Could not delete it permanently: {e}"));
                    cx.notify();
                }
            });
        });
        self.trash_task = Some(task);
    }

    /// Filter by collection.
    fn set_collection(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.scope = Scope::All;
        self.filter.favorites = None;
        self.filter.unfiled = None;
        self.filter.collection_id = id;
        self.reload(cx);
    }

    /// Toggle one tag in the multi-tag filter. Clicking a selected tag
    /// removes it; the rest of the selection stays.
    fn toggle_tag(&mut self, tag: String, cx: &mut Context<Self>) {
        self.scope = Scope::All;
        self.filter.favorites = None;
        self.filter.unfiled = None;
        self.filter.toggle_tag(&tag);
        self.reload(cx);
    }

    /// Clear the whole multi-tag selection.
    fn clear_tag_filter(&mut self, cx: &mut Context<Self>) {
        self.filter.clear_tags();
        self.reload(cx);
    }

    /// Switch the multi-tag filter between match-all and match-any
    /// (the saved-search semantics).
    fn set_tag_mode(&mut self, mode: SearchMatchMode, cx: &mut Context<Self>) {
        self.filter.tag_mode = mode;
        self.reload(cx);
    }

    /// Expand/collapse one collection's subcollections in the tree.
    fn toggle_collection_collapsed(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(pos) = self.collapsed_collections.iter().position(|c| c == &id) {
            self.collapsed_collections.remove(pos);
        } else {
            self.collapsed_collections.push(id);
        }
        cx.notify();
    }

    /// Select an item and load its detail record.
    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        tracing::info!(item = %id, "selecting item");
        let Some(store) = self.store.clone() else {
            return;
        };
        let log_id = id.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let item = store.item(&id);
                    let notes = store.notes(&id);
                    let annotations = store.annotations(&id);
                    let attachments = store.attachments(&id);
                    let related = store.related(&id);
                    (item, notes, annotations, attachments, related)
                })
                .await;

            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                let (item, notes, annotations, attachments, related) = result;
                tracing::info!(item = %log_id, ok = item.is_ok(), "item loaded");
                if let Ok(item) = item {
                    this.inspector_tags_expanded = false;
                    this.selected = item;
                    this.notes = notes.unwrap_or_default();
                    this.annotations = annotations.unwrap_or_default();
                    this.attachments = attachments.unwrap_or_default();
                    this.related = related.unwrap_or_default();
                    // The editor shows the first note of the newly selected
                    // paper, so it never shows the previous paper's text.
                    this.load_note_into_editor(cx);
                    cx.notify();
                }
            });
        });
        self.detail_task = Some(task);
    }

    /// Put the selected paper's note into the notes editor.
    ///
    /// A paper may carry several notes; the editor works on the first one and
    /// creates it on the first save. The text is applied during `render`,
    /// where a `Window` is available — `InputState::set_value` needs one.
    fn load_note_into_editor(&mut self, cx: &mut Context<Self>) {
        let body = self
            .notes
            .first()
            .map(|n| n.body.clone())
            .unwrap_or_default();
        let id = self.notes.first().map(|n| n.id.clone());
        self.editing_note = id;
        self.pending_note = Some(body);
        cx.notify();
    }

    /// Star or unstar the selected paper.
    ///
    /// The star is a local preference: the daemon stores it without writing
    /// an `op_log` row, so it never travels to another device.
    fn toggle_favorite(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.selected.clone() else {
            return;
        };
        // The list rows carry the star state, so the current value comes from
        // there — the full `Item` record does not have it.
        let favorite = self
            .items
            .iter()
            .find(|i| i.id == item.id)
            .map(|i| i.is_favorite)
            .unwrap_or(false);
        let next = !favorite;
        let socket = socket_path();

        let task = cx.spawn(async move |this, cx| {
            let result = set_favorite(&socket, &item.id, next).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok(()) => {
                        // Reflect the change immediately; the next reload
                        // confirms it.
                        if let Some(row) = this.items.iter_mut().find(|i| i.id == item.id) {
                            row.is_favorite = next;
                        }
                        this.status_message = format!(
                            "{} {}",
                            if next { "Starred" } else { "Unstarred" },
                            item.title
                        );
                    }
                    Err(e) => {
                        this.status_message = format!("Could not update the star: {e}");
                    }
                }
                cx.notify();
            });
        });
        self.favorite_task = Some(task);
    }

    /// Set the selected paper's reading status and/or priority.
    fn set_reading(&mut self, status: Option<&str>, priority: Option<i64>, cx: &mut Context<Self>) {
        let Some(item) = self.selected.clone() else {
            return;
        };
        let socket = socket_path();
        let status_owned = status.map(str::to_owned);
        let task = cx.spawn(async move |this, cx| {
            let result =
                set_reading_state(&socket, &item.id, status_owned.as_deref(), priority).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(()) => {
                    if let Some(row) = this.items.iter_mut().find(|i| i.id == item.id) {
                        if let Some(status) = &status_owned {
                            row.reading_status = status.clone();
                        }
                        if let Some(priority) = priority {
                            row.priority = priority;
                        }
                    }
                    this.status_message = format!("Reading state saved for {}", item.title);
                    this.reload(cx);
                }
                Err(e) => {
                    this.status_message = format!("Could not save reading state: {e}");
                    cx.notify();
                }
            });
        });
        self.reading_task = Some(task);
    }

    /// Check the selected paper for CrossRef retraction notices.
    fn check_retraction(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.selected.clone() else {
            return;
        };
        if item.doi.as_deref().unwrap_or("").trim().is_empty() {
            self.status_message =
                "No DOI recorded, so retraction notices cannot be checked.".into();
            cx.notify();
            return;
        }
        self.status_message = format!("Checking retraction notices for {}…", item.title);
        cx.notify();
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = check_retraction(&socket, &item.id).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(result) if result.checked && result.retracted => {
                    this.status_message = format!(
                        "Retraction notice found: {}",
                        result.note.unwrap_or_default()
                    );
                    this.reload(cx);
                }
                Ok(result) if result.checked => {
                    this.status_message = if result.notices.is_empty() {
                        "No retraction or update notices found on CrossRef.".into()
                    } else {
                        format!("Update notices found: {}", result.note.unwrap_or_default())
                    };
                    this.reload(cx);
                }
                Ok(_) => {
                    this.status_message =
                        "Could not reach CrossRef; previous retraction state kept.".into();
                    cx.notify();
                }
                Err(e) => {
                    this.status_message = format!("Retraction check failed: {e}");
                    cx.notify();
                }
            });
        });
        self.retraction_task = Some(task);
    }

    /// Link/unlink the selected paper and another paper as related.
    fn change_related(&mut self, other_id: String, link: bool, cx: &mut Context<Self>) {
        let Some(item) = self.selected.clone() else {
            return;
        };
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = change_related(&socket, &item.id, &other_id, link).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(()) => {
                    this.status_message = if link {
                        "Related paper linked.".into()
                    } else {
                        "Related paper unlinked.".into()
                    };
                    let id = item.id.clone();
                    this.select(id, cx);
                    this.reload(cx);
                }
                Err(e) => {
                    this.status_message = format!("Could not update related papers: {e}");
                    cx.notify();
                }
            });
        });
        self.related_task = Some(task);
    }

    /// Save the notes editor back to the daemon.
    fn save_note(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.selected.clone() else {
            return;
        };
        let body = self
            .note_editor
            .read_with(cx, |state, _| state.value().to_string());
        let note_id = self.editing_note.clone().unwrap_or_else(ulid);
        let socket = socket_path();
        let now = now_millis();

        let task = cx.spawn(async move |this, cx| {
            let result = upsert_note(&socket, &note_id, &item.id, &body, now).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok(()) => {
                        this.editing_note = Some(note_id);
                        this.status_message = "Note saved".into();
                        // Re-read so the editor and the list agree.
                        if let Some(store) = this.store.clone() {
                            let id = item.id.clone();
                            let task = cx.spawn(async move |this, cx| {
                                let notes = cx
                                    .background_executor()
                                    .spawn(async move { store.notes(&id) })
                                    .await;
                                let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                                    this.notes = notes.unwrap_or_default();
                                    cx.notify();
                                });
                            });
                            this.load_task = Some(task);
                        }
                    }
                    Err(e) => {
                        this.status_message = format!("Could not save the note: {e}");
                    }
                }
                cx.notify();
            });
        });
        self.note_task = Some(task);
    }

    /// Attach a PDF to the selected paper.
    fn attach_pdf(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.selected.clone() else {
            return;
        };
        let path = self
            .attach_path
            .read_with(cx, |state, _| state.value().to_string());
        let path = path.trim().to_string();
        if path.is_empty() {
            self.status_message = "Type the path of the PDF to attach".into();
            cx.notify();
            return;
        }
        let socket = socket_path();

        let task = cx.spawn(async move |this, cx| {
            let result = attach_pdf(&socket, &item.id, &path).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok(attachment) => {
                        this.status_message = format!("Attached {}", attachment.filename);
                        this.modal = None;
                        // Refresh the attachment list for the open paper.
                        if let Some(store) = this.store.clone() {
                            let id = item.id.clone();
                            let task = cx.spawn(async move |this, cx| {
                                let attachments = cx
                                    .background_executor()
                                    .spawn(async move { store.attachments(&id) })
                                    .await;
                                let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                                    this.attachments = attachments.unwrap_or_default();
                                    cx.notify();
                                });
                            });
                            this.load_task = Some(task);
                        }
                    }
                    Err(e) => {
                        this.status_message = format!("Could not attach the PDF: {e}");
                    }
                }
                cx.notify();
            });
        });
        self.attach_task = Some(task);
    }

    /// Remember where the group lives, so the next sync is one click.
    fn remember_group(&mut self, cx: &mut Context<Self>) {
        let path = self
            .sync_path
            .read_with(cx, |state, _| state.value().to_string());
        let remote = self
            .sync_remote
            .read_with(cx, |state, _| state.value().to_string());
        let branch = self
            .sync_branch
            .read_with(cx, |state, _| state.value().to_string());
        let branch = if branch.trim().is_empty() {
            "main".to_string()
        } else {
            branch.trim().to_string()
        };
        let username = self
            .sync_username
            .read_with(cx, |state, _| state.value().to_string());
        let mut saved = settings::load();
        // The WebDAV password is never saved: settings are plain
        // JSON and there is no OS-keyring integration yet.
        saved.group = settings::GroupSettings {
            transport: self.sync_transport,
            path: path.trim().to_string(),
            remote: remote.trim().to_string(),
            branch,
            username: username.trim().to_string(),
        };
        if let Err(e) = settings::save(&saved) {
            tracing::warn!(error = %e, "could not save the settings");
        }
    }

    /// Exchange the op log with a peer file, a shared folder or a group repo.
    fn run_sync(&mut self, cx: &mut Context<Self>) {
        let path = self
            .sync_path
            .read_with(cx, |state, _| state.value().to_string());
        let path = path.trim().to_string();
        let transport = self.sync_transport;
        if path.is_empty() {
            self.status_message = match transport {
                SyncTransport::File => "Type the path of the peer op-log file".into(),
                SyncTransport::Folder => "Type the path of the shared folder".into(),
                SyncTransport::Git => "Type the path of the local clone of the group's repo".into(),
                SyncTransport::WebDav => {
                    "Type the https URL of the group's WebDAV collection".into()
                }
            };
            cx.notify();
            return;
        }
        let remote = self
            .sync_remote
            .read_with(cx, |state, _| state.value().to_string());
        let remote = remote.trim().to_string();
        let branch = self
            .sync_branch
            .read_with(cx, |state, _| state.value().to_string());
        let branch = if branch.trim().is_empty() {
            "main".to_string()
        } else {
            branch.trim().to_string()
        };
        if transport == SyncTransport::Git && remote.is_empty() {
            self.status_message = "Type the URL of the group's repository".into();
            cx.notify();
            return;
        }
        // For WebDAV the path field holds the collection URL, which
        // is also the daemon's `remote`.
        let remote = if transport == SyncTransport::WebDav {
            path.clone()
        } else {
            remote
        };
        let username = self
            .sync_username
            .read_with(cx, |state, _| state.value().to_string())
            .trim()
            .to_string();
        let password = self
            .sync_password
            .read_with(cx, |state, _| state.value().to_string());
        let socket = socket_path();

        let task = cx.spawn(async move |this, cx| {
            let result = run_sync(
                &socket, &path, transport, &remote, &branch, &username, &password,
            )
            .await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok((applied, skipped, exported)) => {
                        this.status_message = format!(
                            "Sync — applied {applied}, skipped {skipped}, exported {exported}"
                        );
                        this.modal = None;
                        this.remember_group(cx);
                        this.reload(cx);
                    }
                    Err(e) => {
                        this.status_message = format!("Sync failed: {e}");
                    }
                }
                cx.notify();
            });
        });
        self.sync_task = Some(task);
    }

    /// Probe the WebDAV collection without syncing.
    fn test_webdav_connection(&mut self, cx: &mut Context<Self>) {
        let url = self
            .sync_path
            .read_with(cx, |state, _| state.value().to_string())
            .trim()
            .to_string();
        if url.is_empty() {
            self.status_message = "Type the https URL of the group's WebDAV collection".into();
            cx.notify();
            return;
        }
        let username = self
            .sync_username
            .read_with(cx, |state, _| state.value().to_string())
            .trim()
            .to_string();
        let password = self
            .sync_password
            .read_with(cx, |state, _| state.value().to_string());
        self.status_message = "Testing the WebDAV connection…".into();
        cx.notify();
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = test_sync_connection(&socket, &url, &username, &password).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                this.status_message = match result {
                    Ok(()) => "WebDAV connection OK".into(),
                    Err(e) => format!("WebDAV connection failed: {e}"),
                };
                cx.notify();
            });
        });
        self.sync_task = Some(task);
    }

    /// Import a Zotero library.
    ///
    /// The daemon does the work — it is the only writer of `library.sqlite` —
    /// so the app names the two Zotero paths over IPC and waits for the
    /// report. The dialog stays open so the outcome is visible.
    fn submit_import(&mut self, cx: &mut Context<Self>) {
        let sqlite = self
            .zotero_sqlite
            .read_with(cx, |state, _| state.value().to_string());
        let storage = self
            .zotero_storage
            .read_with(cx, |state, _| state.value().to_string());
        let sqlite = sqlite.trim().to_string();
        let storage = storage.trim().to_string();
        if sqlite.is_empty() {
            self.import_error = Some("Point at Zotero's zotero.sqlite.".into());
            cx.notify();
            return;
        }
        if storage.is_empty() {
            self.import_error = Some("Point at Zotero's storage folder.".into());
            cx.notify();
            return;
        }
        self.import_error = None;
        self.import_report = None;
        let socket = socket_path();

        let task = cx.spawn(async move |this, cx| {
            let result = import_zotero(&socket, &sqlite, &storage).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                match result {
                    Ok(report) => {
                        this.status_message =
                            format!("Imported {} items from Zotero", report.items_imported);
                        this.import_report = Some(report);
                        // The library now holds the imported papers.
                        this.reload(cx);
                    }
                    Err(e) => {
                        this.import_error =
                            Some(format!("Could not import the Zotero library: {e}"));
                    }
                }
                cx.notify();
            });
        });
        self.import_task = Some(task);
    }
}

impl Render for ScholaraApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let search = self.search.clone();

        // The notes editor gets its text here, because setting an input's
        // value needs the window.
        // The saved group is applied on the first frame, so the sync form
        // is already filled in when the user opens it.
        if let Some(group) = self.pending_group.take() {
            self.sync_transport = group.transport;
            let path = group.path.clone();
            self.sync_path
                .update(cx, |state, cx| state.set_value(path, window, cx));
            let remote = group.remote.clone();
            self.sync_remote
                .update(cx, |state, cx| state.set_value(remote, window, cx));
            let branch = group.branch.clone();
            self.sync_branch
                .update(cx, |state, cx| state.set_value(branch, window, cx));
            let username = group.username.clone();
            self.sync_username
                .update(cx, |state, cx| state.set_value(username, window, cx));
            // The password is session-only and is never restored.
        }

        if let Some(draft) = self.pending_theme_inputs.take() {
            let name = draft.name.clone();
            self.theme_name_input
                .update(cx, |state, cx| state.set_value(name, window, cx));
            for (index, role) in THEME_ROLES.iter().enumerate() {
                if let Some(hex) = draft.colors.get(role) {
                    let hex = hex.to_owned();
                    self.theme_hex_inputs[index]
                        .update(cx, |state, cx| state.set_value(hex, window, cx));
                }
            }
            if let Some(palette) = theme::Palette::from_custom(&draft) {
                let colors = [
                    palette.app_bg,
                    palette.panel_bg,
                    palette.bar_bg,
                    palette.card_bg,
                    palette.card_active_bg,
                    palette.border,
                    palette.text,
                    palette.text_muted,
                    palette.text_faint,
                    palette.accent,
                    palette.tag_bg,
                    palette.tag_text,
                    palette.button_bg,
                    palette.button_hover_bg,
                    palette.code_bg,
                    palette.logo_stroke,
                    palette.logo_badge_bg,
                    palette.on_accent,
                ];
                for (picker, color) in self.theme_pickers.iter().zip(colors) {
                    picker.update(cx, |state, cx| {
                        state.set_value(gpui::Hsla::from(color), window, cx);
                    });
                }
            }
        }

        if let Some(body) = self.pending_note.take() {
            self.note_editor
                .update(cx, |state, cx| state.set_value(body, window, cx));
        }

        // A dialog takes over the workspace; the top bar stays, so the app
        // never loses its frame.
        let modal = self.modal;
        let content = match modal {
            Some(Modal::AddPaper) => self.add_paper_modal(entity.clone(), cx),
            Some(Modal::Settings) => {
                self.settings_modal(entity.clone(), window.viewport_size().height.as_f32(), cx)
            }
            Some(Modal::AttachPdf) => self.attach_pdf_modal(entity.clone(), cx),
            Some(Modal::Sync) => self.sync_modal(entity.clone(), cx),
            Some(Modal::CommandPalette) => self.command_palette_modal(window, cx),
            Some(Modal::Collection) => self.collection_modal(entity.clone(), cx),
            Some(Modal::Duplicates) => self.duplicates_modal(entity.clone(), cx),
            Some(Modal::ImportZotero) => self.import_zotero_modal(entity.clone(), cx),
            Some(Modal::DeletePaper) => self.delete_paper_modal(entity.clone(), cx),
            Some(Modal::PurgePaper) => self.purge_modal(entity.clone(), cx),
            Some(Modal::SavedSearch) => self.saved_search_modal(entity.clone(), cx),
            Some(Modal::Tag) => self.tag_modal(entity.clone(), cx),
            Some(Modal::EditItem) => self.edit_item_modal(entity.clone(), cx),
            Some(Modal::Feed) => self.feed_modal(entity.clone(), cx),
            None => div()
                .flex_1()
                .flex()
                .flex_row()
                .overflow_hidden()
                .child(self.sidebar(entity.clone(), cx))
                .child(self.workspace_view(entity.clone(), cx))
                .child(self.inspector(entity.clone(), cx)),
        };

        div()
            .size_full()
            .bg(palette::app_bg())
            .text_color(palette::text())
            .font_family(self.fonts.ui.clone())
            .flex()
            .flex_col()
            .child(self.top_bar(entity.clone(), search, cx))
            .when(
                matches!(
                    self.update_state,
                    crate::updater::UpdateState::Available(_)
                        | crate::updater::UpdateState::Installed(_)
                ),
                |this| {
                    if let Some(banner) = self.update_banner(entity.clone(), cx) {
                        this.child(banner)
                    } else {
                        this
                    }
                },
            )
            .child(content)
            // The key context the `cmd-k` / `ctrl-k` binding is bound in.
            .key_context("Scholara")
            .on_action(cx.listener(Self::open_command_palette))
            // Ctrl/Cmd + `+`/`-`/`0` zoom the open PDF. Bound on the root
            // so it works wherever keyboard focus sits; the handler itself
            // ignores every other workspace and any open dialog.
            .on_key_down({
                let entity = entity.clone();
                move |ev, _window, cx| {
                    entity.update(cx, |this, cx| this.pdf_zoom_key(ev, cx));
                }
            })
    }
}

impl ScholaraApp {
    /// The top bar: brand, global search, and the primary actions.
    fn top_bar(
        &self,
        entity: Entity<ScholaraApp>,
        search: Entity<InputState>,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let undo_entity = entity.clone();
        let version = env!("CARGO_PKG_VERSION");
        // The palette button owns its own handle, so its closure does not
        // take the entity the rest of the bar uses.
        let palette_entity = entity.clone();

        // The bar is a column: the row with the brand, the search and the
        // actions, and the status line under it. The status line was a
        // fourth child of the row, and because it fills the width it
        // squeezed the search field whenever a message was showing.
        div()
            .w_full()
            .flex()
            .flex_col()
            .bg(palette::bar_bg())
            .child(
                div()
                    .h(px(56.))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    // Nothing in the bar may spill out of it: the row has a
                    // fixed height, so a label that wrapped would print over
                    // the row below.
                    .overflow_hidden()
                    .child(
                        // Brand
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .min_w(px(0.))
                            .child(
                                // The real Scholara mark — an "S" drawn from an open
                                // book — in the theme's colour. It used to be a blue
                                // square with the letter "S" in it, which was not
                                // the logo and did not match it either.
                                div()
                                    .size(px(32.))
                                    .rounded_md()
                                    .bg(palette::logo_badge_bg())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        img(ImageSource::Render(self.logo.clone()))
                                            .w(px(26.))
                                            .h(px(26.)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    // The brand block gives up space before the
                                    // search field does, so the field never
                                    // collapses to nothing.
                                    .min_w(px(0.))
                                    .child(
                                        div()
                                            .text_size(px(15.))
                                            .font_weight(FontWeight::BOLD)
                                            .truncate()
                                            .child("Scholara"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(palette::text_faint())
                                            .truncate()
                                            .child(format!(
                                                "v{version} · local-first · {}",
                                                self.active_custom_theme.clone().unwrap_or_else(
                                                    || { self.theme.label().to_owned() }
                                                )
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        // Global search. The field is capped, but the space it sits
                        // in grows, so the actions on the right stay on the right
                        // instead of huddling next to the search box.
                        //
                        // `min_w(0)` is what lets the field shrink: a flex child
                        // keeps its content width by default, so on a narrow
                        // window the field used to push the buttons off the
                        // edge of the bar.
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .mx(px(12.))
                            .child(Input::new(&search).h(px(32.)).w_full().max_w(px(420.))),
                    )
                    .child(
                        // Actions
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            // The buttons are the last thing that should give
                            // up room.
                            .flex_shrink_0()
                            // The command palette, with its shortcut on the
                            // button: a palette that can only be opened with
                            // a keyboard is a palette a mouse user never
                            // finds.
                            .child(
                                div()
                                    .id("btn-palette")
                                    .h(px(32.))
                                    .px(px(10.))
                                    .rounded_md()
                                    .flex_shrink_0()
                                    .bg(palette::button_bg())
                                    .hover(|style| style.bg(palette::button_hover_bg()))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(12.))
                                    .text_color(palette::text())
                                    .cursor_pointer()
                                    .child("⌘K")
                                    .on_click(move |_, window, cx| {
                                        palette_entity.update(cx, |this, cx| {
                                            this.open_command_palette(
                                                &OpenCommandPalette,
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                            )
                            .child({
                                // The button owns its own handle so the rest of the
                                // top bar can keep using the shared one.
                                let add_entity = entity.clone();
                                div()
                                    .id("btn-add")
                                    .h(px(32.))
                                    .px(px(12.))
                                    .rounded_md()
                                    .flex_shrink_0()
                                    .bg(palette::button_bg())
                                    .hover(|style| style.bg(palette::button_hover_bg()))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.))
                                    .text_color(palette::text())
                                    .cursor_pointer()
                                    .child("+ Add")
                                    .on_click(move |_, window, cx| {
                                        add_entity.update(cx, |this, cx| {
                                            this.add_error = None;
                                            this.add_busy = false;
                                            this.add_manual = false;
                                            this.add_pdf_mode = false;
                                            this.modal = Some(Modal::AddPaper);
                                            cx.notify();
                                        });
                                        // Every paper starts from an empty form.
                                        add_entity.update(cx, |this, cx| {
                                            this.add_title.update(cx, |state, cx| {
                                                state.set_value("", window, cx)
                                            });
                                            this.add_doi.update(cx, |state, cx| {
                                                state.set_value("", window, cx)
                                            });
                                            this.add_year.update(cx, |state, cx| {
                                                state.set_value("", window, cx)
                                            });
                                            this.add_identifier.update(cx, |state, cx| {
                                                state.set_value("", window, cx)
                                            });
                                            this.add_pdf_path.update(cx, |state, cx| {
                                                state.set_value("", window, cx)
                                            });
                                            let focus = this
                                                .add_identifier
                                                .read_with(cx, |state, cx| state.focus_handle(cx));
                                            focus.focus(window, cx);
                                        });
                                    })
                            })
                            .child(self.action_button(
                                "btn-import",
                                "Import",
                                entity.clone(),
                                |this, cx| {
                                    // The paths stay as they were, so a failed import
                                    // can be corrected and retried.
                                    this.import_report = None;
                                    this.import_error = None;
                                    this.modal = Some(Modal::ImportZotero);
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-sync",
                                "Sync",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = Some(Modal::Sync);
                                    cx.notify();
                                },
                            ))
                            .child(
                                div()
                                    .id("btn-settings")
                                    .size(px(32.))
                                    .rounded_md()
                                    .flex_shrink_0()
                                    .bg(palette::button_bg())
                                    .hover(|style| style.bg(palette::button_hover_bg()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(palette::text_muted())
                                    .text_size(px(14.))
                                    .cursor_pointer()
                                    .child(crate::icons::settings(16.))
                                    .on_click(move |_, _window, cx| {
                                        entity.clone().update(cx, |this, cx| {
                                            this.modal = Some(Modal::Settings);
                                            cx.notify();
                                        });
                                    }),
                            ),
                    ),
            )
            .when(
                !self.status_message.is_empty() || !self.undo_trash_ids.is_empty(),
                |this| {
                    let undo_entity = undo_entity.clone();
                    let undo_count = self.undo_trash_ids.len();
                    this.child(
                        div()
                            .h(px(24.))
                            .w_full()
                            .px(px(16.))
                            .bg(palette::bar_bg())
                            .border_t_1()
                            .border_color(palette::border())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(palette::text_muted())
                                    .child(self.status_message.clone()),
                            )
                            .when(undo_count > 0, |this| {
                                this.child(
                                    div()
                                        .id("btn-undo-trash")
                                        .flex_shrink_0()
                                        .px(px(8.))
                                        .rounded_sm()
                                        .bg(palette::button_bg())
                                        .hover(|style| style.bg(palette::button_hover_bg()))
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(palette::accent())
                                        .cursor_pointer()
                                        .child(format!("Undo ({undo_count})"))
                                        .on_click(move |_, _window, cx| {
                                            undo_entity.update(cx, |this, cx| this.undo_trash(cx));
                                        }),
                                )
                            }),
                    )
                },
            )
    }

    /// A flat, clickable button.
    /// The "add a paper" dialog.
    ///
    /// The form is written through the daemon over IPC: the app itself never
    /// opens `library.sqlite` for writing (AGENTS.md §3.2).
    fn add_paper_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        let kinds = [
            (ItemType::Preprint, "Preprint", "kind-preprint"),
            (ItemType::JournalArticle, "Journal", "kind-journal"),
            (ItemType::Book, "Book", "kind-book"),
        ];

        let mut panel = div()
            .id("modal-add-paper")
            .w_full()
            .max_w(px(560.))
            .max_h(px(560.))
            .overflow_y_scroll()
            .p(px(20.))
            .rounded_lg()
            .bg(palette::panel_bg())
            .border_1()
            .border_color(palette::border())
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child(if self.add_pdf_mode {
                        "Add a PDF"
                    } else if self.add_manual {
                        "Add a paper manually"
                    } else {
                        "Add by identifier"
                    }),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child(if self.add_busy && self.add_pdf_mode {
                        "Reading the first pages and identifying the paper…"
                    } else if self.add_busy {
                        "Resolving metadata and looking for an open-access PDF…"
                    } else if self.add_pdf_mode {
                        "Type the path of a PDF — Scholara reads its first pages, identifies the paper (DOI, arXiv ID or ISBN), fetches the details and attaches the file. If it cannot identify it, the PDF is still saved as a stub."
                    } else if self.add_manual {
                        "The daemon owns library.sqlite — this paper is written over IPC."
                    } else {
                        "Paste a DOI, arXiv ID, ISBN or PMID — Scholara fetches the details and the open-access PDF if there is one."
                    }),
            );

        if self.add_pdf_mode {
            panel = panel.child(Input::new(&self.add_pdf_path).h(px(34.)));
        } else if self.add_manual {
            panel = panel
                .child(Input::new(&self.add_title).h(px(34.)))
                .child(Input::new(&self.add_doi).h(px(34.)))
                .child(Input::new(&self.add_year).h(px(34.)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(10.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(palette::text_faint())
                                .child("TYPE"),
                        )
                        .child({
                            let mut row = div().flex().flex_row().gap(px(6.));
                            for (kind, label, id) in kinds.iter() {
                                row = row.child(self.kind_button(
                                    kind.clone(),
                                    label,
                                    id,
                                    entity.clone(),
                                ));
                            }
                            row
                        }),
                );
        } else {
            panel = panel.child(Input::new(&self.add_identifier).h(px(34.)));
        }

        if let Some(error) = &self.add_error {
            panel = panel.child(
                div()
                    .w_full()
                    .p(px(8.))
                    .rounded_md()
                    .bg(palette::code_bg())
                    .border_1()
                    .border_color(palette::border())
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child(error.clone()),
            );
        }

        let toggle_label = if self.add_manual || self.add_pdf_mode {
            "Add by identifier instead"
        } else {
            "Add manually instead"
        };
        let primary_label = if self.add_busy && self.add_pdf_mode {
            "Identifying…"
        } else if self.add_busy {
            "Fetching…"
        } else if self.add_pdf_mode {
            "Identify & add"
        } else if self.add_manual {
            "Add to library"
        } else {
            "Fetch & add"
        };
        panel = panel.child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.))
                .items_center()
                .child(self.action_button(
                    "btn-add-toggle",
                    toggle_label,
                    entity.clone(),
                    |this, cx| {
                        if !this.add_busy {
                            if this.add_pdf_mode {
                                this.add_pdf_mode = false;
                                this.add_manual = false;
                            } else {
                                this.add_manual = !this.add_manual;
                            }
                            this.add_error = None;
                            cx.notify();
                        }
                    },
                ))
                .when(!self.add_pdf_mode, |row| {
                    row.child(self.action_button(
                        "btn-add-pdf-mode",
                        "Add a PDF",
                        entity.clone(),
                        |this, cx| {
                            if !this.add_busy {
                                this.add_pdf_mode = true;
                                this.add_manual = false;
                                this.add_error = None;
                                cx.notify();
                            }
                        },
                    ))
                })
                .child(div().flex_1())
                .child(
                    self.action_button("btn-cancel", "Cancel", entity.clone(), |this, cx| {
                        // While fetching, Cancel is a no-op: dropping the
                        // task would cancel the wait, not the daemon's
                        // commit, leaving the outcome unknown.
                        if !this.add_busy {
                            this.modal = None;
                            cx.notify();
                        }
                    }),
                )
                .child(self.action_button(
                    "btn-add-confirm",
                    primary_label,
                    entity.clone(),
                    |this, cx| {
                        if this.add_pdf_mode {
                            this.submit_add_pdf(cx);
                        } else if this.add_manual {
                            this.submit_add(cx);
                        } else {
                            this.submit_add_by_identifier(cx);
                        }
                    },
                )),
        );

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(panel)
    }

    /// A type toggle in the add-paper form.
    fn kind_button(
        &self,
        kind: ItemType,
        label: &'static str,
        id: &'static str,
        entity: Entity<ScholaraApp>,
    ) -> impl IntoElement {
        let active = self.add_kind == kind;
        div()
            .id(id.to_string())
            .h(px(26.))
            .px(px(10.))
            .rounded_md()
            .bg(if active {
                palette::accent()
            } else {
                palette::button_bg()
            })
            .text_size(px(11.))
            .text_color(if active {
                palette::on_accent()
            } else {
                palette::text()
            })
            .flex()
            .items_center()
            .cursor_pointer()
            .child(label)
            .on_click(move |_, _window, cx| {
                entity.update(cx, |this, cx| {
                    this.add_kind = kind.clone();
                    cx.notify();
                });
            })
    }

    /// The settings dialog.
    ///
    /// It is a real preferences dialog now: the theme is picked here, the
    /// change is applied at once and written to `settings.json`.
    fn settings_modal(
        &self,
        entity: Entity<ScholaraApp>,
        window_h: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let version = env!("CARGO_PKG_VERSION");
        let cache_bytes = self
            .pdf
            .as_ref()
            .map(|pane| pane.read(cx).cache_used_bytes())
            .unwrap_or(0);
        let rows: [(&str, String); 4] = [
            ("Library file", self.db_path.display().to_string()),
            ("Items loaded", self.items.len().to_string()),
            ("PDF backend", "PDFium (runtime shared library)".to_string()),
            (
                "Page cache",
                format!("{:.1} MB of 32 MB", cache_bytes as f64 / (1024.0 * 1024.0)),
            ),
        ];

        // The theme picker: every scheme with a swatch of its own colours.
        let mut theme_rows = div().flex().flex_col().gap(px(6.));
        for id in ThemeId::ALL {
            let active = self.active_custom_theme.is_none() && self.theme == id;
            let select_entity = entity.clone();
            let swatch = id.palette();
            theme_rows = theme_rows.child(
                div()
                    .id(format!("theme-{}", id.as_str()))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded_md()
                    .bg(if active {
                        palette::card_active_bg()
                    } else {
                        palette::card_bg()
                    })
                    .border_1()
                    .border_color(if active {
                        palette::accent()
                    } else {
                        palette::border()
                    })
                    .hover(|style| style.border_color(palette::accent()))
                    .cursor_pointer()
                    // The radio dot.
                    .child(
                        div()
                            .size(px(12.))
                            .rounded_full()
                            .border_1()
                            .border_color(palette::text_faint())
                            .bg(if active {
                                palette::accent()
                            } else {
                                gpui::rgba(0x00000000)
                            }),
                    )
                    // A swatch of the scheme's own colours.
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(2.))
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded_sm()
                                    .bg(swatch.app_bg)
                                    .border_1()
                                    .border_color(palette::border()),
                            )
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded_sm()
                                    .bg(swatch.panel_bg)
                                    .border_1()
                                    .border_color(palette::border()),
                            )
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded_sm()
                                    .bg(swatch.accent)
                                    .border_1()
                                    .border_color(palette::border()),
                            )
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded_sm()
                                    .bg(swatch.logo_stroke)
                                    .border_1()
                                    .border_color(palette::border()),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(palette::text())
                                    .child(id.label()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(palette::text_muted())
                                    .child(id.description()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(if active {
                                palette::accent()
                            } else {
                                palette::text_faint()
                            })
                            .child(if active { "Active" } else { "Use" }),
                    )
                    .on_click(move |_, _window, cx| {
                        select_entity.update(cx, |this, cx| this.choose_theme(id, cx));
                    }),
            );
        }

        // The update row: download icon in an accent badge, label
        // and description, and a real switch on the right — the
        // same row on Android and iOS, so Settings reads identically
        // on every device.
        let prefs = self.update_prefs.clone();
        let auto_on = prefs.check;
        let toggle_entity = entity.clone();
        let update_rows = div().flex().flex_col().gap(px(6.)).child(
            div()
                .id("toggle-update-check")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .px(px(12.))
                .py(px(10.))
                .rounded_md()
                .bg(palette::card_bg())
                .border_1()
                .border_color(palette::border())
                .hover(|style| style.border_color(palette::accent()))
                .cursor_pointer()
                .child(
                    div()
                        .flex_shrink_0()
                        .size(px(40.))
                        .rounded_md()
                        .bg(palette::tag_bg())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(palette::accent())
                        .child(crate::icons::download(20.)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(palette::text())
                                .child("Automatic updates"),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(
                                    "Check GitHub Releases once a day. \
                                         Nothing installs without your click.",
                                ),
                        ),
                )
                .child(
                    // The switch: accent track + knob right when
                    // on, muted track + knob left when off.
                    div()
                        .flex_shrink_0()
                        .w(px(40.))
                        .h(px(22.))
                        .rounded_full()
                        .bg(if auto_on {
                            palette::accent()
                        } else {
                            palette::button_bg()
                        })
                        .border_1()
                        .border_color(if auto_on {
                            palette::accent()
                        } else {
                            palette::border()
                        })
                        .flex()
                        .items_center()
                        .px(px(2.))
                        .child(
                            div()
                                .size(px(16.))
                                .rounded_full()
                                .bg(if auto_on {
                                    palette::on_accent()
                                } else {
                                    palette::text_faint()
                                })
                                .when(auto_on, |knob| knob.ml(px(18.))),
                        ),
                )
                .on_click(move |_, _window, cx| {
                    toggle_entity.update(cx, ScholaraApp::toggle_update_check);
                }),
        );

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-settings")
                    .w_full()
                    .max_w(px(SETTINGS_PANEL_W))
                    // Tall enough for every section at 1440x900, capped
                    // to the workspace so a short window (or the update
                    // banner) can never push the footer off-screen: the
                    // body below scrolls instead.
                    .h(px(settings_panel_h(window_h)))
                    .max_h_full()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        // The brand mark, big enough to be recognised — the
                        // page fans that make it an open book are hairlines
                        // at 20 pixels. The header stays put while the
                        // sections below it scroll.
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .size(px(44.))
                                    .rounded_md()
                                    .bg(palette::logo_badge_bg())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        img(ImageSource::Render(self.logo.clone()))
                                            .w(px(36.))
                                            .h(px(36.)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(16.))
                                            .font_weight(FontWeight::BOLD)
                                            .child("Settings"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(palette::text_faint())
                                            .child(format!("Scholara v{version}")),
                                    ),
                            ),
                    )
                    .child(
                        // The sections scroll between the fixed header
                        // and footer, with a visible scrollbar when a
                        // short window makes them overflow.
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("settings-scroll")
                                    .size_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(palette::text_faint())
                            .child("APPEARANCE"),
                    )
                    .child(theme_rows)
                    .child(self.custom_themes_section(entity.clone()))
                    .child(self.backup_section(entity.clone()))
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(palette::text_faint())
                            .mt(px(6.))
                            .child("ABOUT"),
                    )
                    .child({
                        let mut list = div().flex().flex_col().gap(px(6.));
                        for (label, value) in rows.iter() {
                            list = list.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_between()
                                    .text_size(px(11.))
                                    .child(div().text_color(palette::text_faint()).child(*label))
                                    .child(div().text_color(palette::text()).child(value.clone())),
                            );
                        }
                        list
                    })
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(palette::text_faint())
                            .mt(px(6.))
                            .child("UPDATES"),
                    )
                    .child(update_rows)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(self.action_button(
                                "btn-check-updates",
                                "Check for updates",
                                entity.clone(),
                                |this, cx| this.run_update_check(true, cx),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child(self.update_state_line()),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .child("The theme is remembered in settings.json — it is a preference of this device, not library data.")
                    ),
                            ),
                    )
                    // The footer sits outside the scroll area, so Close
                    // is reachable at any window height.
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .child(self.action_button(
                                "btn-clear-cache",
                                "Clear page cache",
                                entity.clone(),
                                |this, cx| {
                                    if let Some(pane) = &this.pdf {
                                        pane.update(cx, |pane, cx| pane.clear_cache(cx));
                                    }
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-close-settings",
                                "Close",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = None;
                                    cx.notify();
                                },
                            )),
                    ),
            )
    }

    /// A small labelled button for the Settings sections.
    fn settings_button(
        &self,
        id: String,
        label: &str,
        entity: Entity<ScholaraApp>,
        on_click: impl Fn(&mut ScholaraApp, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(28.))
            .px(px(10.))
            .rounded_md()
            .flex_shrink_0()
            .bg(palette::button_bg())
            .hover(|style| style.bg(palette::button_hover_bg()))
            .flex()
            .items_center()
            .text_size(px(11.))
            .text_color(palette::text())
            .cursor_pointer()
            .child(label.to_owned())
            .on_click(move |_, _window, cx| {
                entity.update(cx, |this, cx| on_click(this, cx));
            })
    }

    /// Settings → Appearance → Custom themes: the stored schemes, the
    /// editor (name, dark flag, one hex field + colour picker + swatch
    /// per role, live preview, contrast warnings), and import/export by
    /// file path — the path-input pattern the other dialogs use.
    fn custom_themes_section(&self, entity: Entity<ScholaraApp>) -> Div {
        let mut section = div().flex().flex_col().gap(px(6.)).child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(palette::text_faint())
                .mt(px(6.))
                .child("CUSTOM THEMES"),
        );

        for custom in &self.custom_themes {
            let active = self
                .active_custom_theme
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case(&custom.name));
            let swatch = theme::Palette::from_custom(custom);
            let name = custom.name.clone();
            let use_name = name.clone();
            let edit_name = name.clone();
            let export_theme = custom.clone();
            let delete_name = name.clone();
            section = section.child(
                div()
                    .id(format!("custom-theme-{name}"))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded_md()
                    .bg(if active {
                        palette::card_active_bg()
                    } else {
                        palette::card_bg()
                    })
                    .border_1()
                    .border_color(if active {
                        palette::accent()
                    } else {
                        palette::border()
                    })
                    .child(
                        div().flex().flex_row().gap(px(2.)).children(
                            swatch
                                .map(|p| [p.app_bg, p.panel_bg, p.accent, p.logo_stroke])
                                .unwrap_or([palette::card_bg(); 4])
                                .into_iter()
                                .map(|color| {
                                    div()
                                        .size(px(14.))
                                        .rounded_sm()
                                        .bg(color)
                                        .border_1()
                                        .border_color(palette::border())
                                }),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(palette::text())
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(palette::text_muted())
                                    .child(if custom.is_dark {
                                        "Custom · dark"
                                    } else {
                                        "Custom · light"
                                    }),
                            ),
                    )
                    .child(self.settings_button(
                        format!("btn-use-theme-{name}"),
                        if active { "Active" } else { "Use" },
                        entity.clone(),
                        move |this, cx| this.choose_custom_theme(&use_name.clone(), cx),
                    ))
                    .child(self.settings_button(
                        format!("btn-edit-theme-{name}"),
                        "Edit",
                        entity.clone(),
                        move |this, cx| this.open_edit_theme(&edit_name.clone(), cx),
                    ))
                    .child(self.settings_button(
                        format!("btn-export-theme-{name}"),
                        "Export",
                        entity.clone(),
                        move |this, cx| {
                            let theme = export_theme.clone();
                            this.export_theme_file(&theme, cx);
                        },
                    ))
                    .child(self.settings_button(
                        format!("btn-delete-theme-{name}"),
                        "Delete",
                        entity.clone(),
                        move |this, cx| this.delete_custom_theme(&delete_name.clone(), cx),
                    )),
            );
        }

        section = section.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(self.settings_button(
                    "btn-new-theme".into(),
                    "New theme",
                    entity.clone(),
                    |this, cx| this.open_new_theme(cx),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Input::new(&self.theme_io_path).h(px(30.))),
                )
                .child(self.settings_button(
                    "btn-import-theme".into(),
                    "Import",
                    entity.clone(),
                    |this, cx| this.import_theme_file(cx),
                )),
        );

        if let Some(draft) = &self.theme_draft {
            let warnings = draft.contrast_warnings();
            let mut editor = div()
                .id("theme-editor")
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(10.))
                .rounded_md()
                .bg(palette::card_bg())
                .border_1()
                .border_color(palette::accent())
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(palette::text())
                        .child(if self.theme_draft_original.is_some() {
                            "Edit theme — previewing live, Save keeps it"
                        } else {
                            "New theme — previewing live, Save keeps it"
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(Input::new(&self.theme_name_input).h(px(30.))),
                        )
                        .child(self.settings_button(
                            "btn-theme-dark-toggle".into(),
                            if draft.is_dark { "Dark" } else { "Light" },
                            entity.clone(),
                            |this, cx| {
                                if let Some(draft) = &mut this.theme_draft {
                                    draft.is_dark = !draft.is_dark;
                                    let draft = draft.clone();
                                    theme::set_active_custom_theme(&draft);
                                    this.refresh_theme_chrome(cx);
                                }
                                cx.notify();
                            },
                        )),
                );
            for (index, role) in THEME_ROLES.iter().enumerate() {
                let hex = draft.colors.get(role).unwrap_or_default().to_owned();
                let swatch =
                    palette::parse_hex_color(&hex).unwrap_or_else(|| gpui::rgba(0x00000000));
                editor = editor.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .w(px(118.))
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(*role),
                        )
                        .child(
                            div()
                                .size(px(20.))
                                .flex_shrink_0()
                                .rounded_sm()
                                .bg(swatch)
                                .border_1()
                                .border_color(palette::border()),
                        )
                        .child(
                            div()
                                .w(px(104.))
                                .flex_shrink_0()
                                .child(Input::new(&self.theme_hex_inputs[index]).h(px(28.))),
                        )
                        .child(ColorPicker::new(&self.theme_pickers[index]).small()),
                );
            }
            for warning in &warnings {
                editor = editor.child(
                    div()
                        .text_size(px(11.))
                        .text_color(palette::accent())
                        .child(format!("Contrast warning: {warning}")),
                );
            }
            if let Some(error) = &self.theme_error {
                editor = editor.child(
                    div()
                        .text_size(px(11.))
                        .text_color(palette::accent())
                        .child(error.clone()),
                );
            }
            let export_draft = draft.clone();
            editor = editor.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .justify_end()
                    .child(self.settings_button(
                        "btn-export-draft-theme".into(),
                        "Export draft",
                        entity.clone(),
                        move |this, cx| {
                            let theme = export_draft.clone();
                            this.export_theme_file(&theme, cx);
                        },
                    ))
                    .child(self.settings_button(
                        "btn-cancel-theme".into(),
                        "Cancel",
                        entity.clone(),
                        |this, cx| this.cancel_theme_edit(cx),
                    ))
                    .child(self.settings_button(
                        "btn-save-theme".into(),
                        "Save theme",
                        entity.clone(),
                        |this, cx| this.save_theme_draft(cx),
                    )),
            );
            section = section.child(editor);
        } else if let Some(error) = &self.theme_error {
            section = section.child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::accent())
                    .child(error.clone()),
            );
        }

        section.child(
            div()
                .text_size(px(10.))
                .text_color(palette::text_faint())
                .child(
                    "Export writes the theme JSON to the path above; Import reads it. \
                     Custom themes live in settings.json with the theme choice.",
                ),
        )
    }

    /// Settings → Backup: one archive path, Backup now, and Restore
    /// with its two-click confirmation and safety-copy note.
    fn backup_section(&self, entity: Entity<ScholaraApp>) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(palette::text_faint())
                    .mt(px(6.))
                    .child("BACKUP"),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child(
                        "One zip with the library, settings and attachment files. \
                         Restore validates the archive first and keeps timestamped \
                         safety copies of the current library and settings beside them.",
                    ),
            )
            .child(Input::new(&self.backup_path).h(px(30.)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(self.settings_button(
                        "btn-backup-now".into(),
                        "Backup now",
                        entity.clone(),
                        |this, cx| this.backup_now(cx),
                    ))
                    .child(self.settings_button(
                        "btn-restore-backup".into(),
                        if self.backup_restore_armed {
                            "Confirm restore"
                        } else {
                            "Restore from backup"
                        },
                        entity.clone(),
                        |this, cx| this.restore_backup_now(cx),
                    ))
                    .when(self.backup_restore_armed, |this| {
                        this.child(self.settings_button(
                            "btn-cancel-restore-backup".into(),
                            "Cancel",
                            entity.clone(),
                            |this, cx| {
                                this.backup_restore_armed = false;
                                this.backup_status = None;
                                cx.notify();
                            },
                        ))
                    }),
            );
        if let Some(status) = &self.backup_status {
            section = section.child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child(status.clone()),
            );
        }
        section
    }

    /// The collection dialog: create, rename or delete a collection.
    ///
    /// Zotero lets a collection be created, renamed and deleted from the
    /// sidebar; this is that dialog. All three go through the daemon.
    /// Open the saved-search dialog for a new smart collection.
    fn open_new_saved_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saved_search_editing = None;
        self.saved_search_conditions.clear();
        self.saved_search_match = SearchMatchMode::All;
        self.saved_search_field = SearchField::Title;
        self.saved_search_operator = SearchOperator::Contains;
        self.saved_search_error = None;
        self.saved_search_confirm_delete = false;
        self.saved_search_name
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.saved_search_value
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.modal = Some(Modal::SavedSearch);
        cx.notify();
    }

    /// Open the saved-search dialog to edit an existing one.
    fn open_edit_saved_search(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(summary) = self
            .saved_searches
            .iter()
            .find(|s| s.saved_search.id == id)
            .cloned()
        else {
            return;
        };
        let search = summary.saved_search;
        self.saved_search_editing = Some((search.id.clone(), search.created_at));
        self.saved_search_conditions = search.conditions.clone();
        self.saved_search_match = search.match_mode;
        self.saved_search_error = None;
        self.saved_search_confirm_delete = false;
        self.saved_search_name
            .update(cx, |state, cx| state.set_value(&search.name, window, cx));
        self.saved_search_value
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.modal = Some(Modal::SavedSearch);
        cx.notify();
    }

    /// Stage the condition currently in the form.
    fn stage_saved_search_condition(&mut self, cx: &mut Context<Self>) {
        let value = self
            .saved_search_value
            .read_with(cx, |state, _| state.value().to_string());
        let cond = SearchCondition {
            field: self.saved_search_field,
            operator: self.saved_search_operator,
            value: value.trim().to_owned(),
        };
        if let Err(e) = cond.validate() {
            self.saved_search_error = Some(e.to_string());
            cx.notify();
            return;
        }
        self.saved_search_conditions.push(cond);
        self.saved_search_error = None;
        cx.notify();
    }

    /// Save the saved search in the dialog through the daemon.
    fn submit_saved_search(&mut self, cx: &mut Context<Self>) {
        let name = self
            .saved_search_name
            .read_with(cx, |state, _| state.value().to_string());
        let mut conditions = self.saved_search_conditions.clone();
        // A condition typed but not staged still counts: the user filled
        // the row in and pressed Save, so honour it.
        let pending = self
            .saved_search_value
            .read_with(cx, |state, _| state.value().to_string());
        if conditions.is_empty() && !pending.trim().is_empty() {
            conditions.push(SearchCondition {
                field: self.saved_search_field,
                operator: self.saved_search_operator,
                value: pending.trim().to_owned(),
            });
        }
        let now = now_millis();
        let search = match &self.saved_search_editing {
            Some((id, created_at)) => SavedSearch {
                id: id.clone(),
                name: name.trim().to_owned(),
                match_mode: self.saved_search_match,
                conditions,
                created_at: *created_at,
                updated_at: now,
            },
            None => match SavedSearch::new(
                name.trim().to_owned(),
                self.saved_search_match,
                conditions,
                now,
            ) {
                Ok(s) => s,
                Err(e) => {
                    self.saved_search_error = Some(e.to_string());
                    cx.notify();
                    return;
                }
            },
        };
        if let Err(e) = search.validate() {
            self.saved_search_error = Some(e.to_string());
            cx.notify();
            return;
        }
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = upsert_saved_search(&socket, &search, now).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(()) => {
                    this.status_message = format!("Saved search “{}” saved", search.name);
                    this.modal = None;
                    this.scope = Scope::SavedSearch(search.id.clone());
                    this.workspace = Workspace::Library;
                    this.reload(cx);
                }
                Err(e) => {
                    this.saved_search_error = Some(format!("Could not save the saved search: {e}"));
                    cx.notify();
                }
            });
        });
        self.saved_search_task = Some(task);
    }

    /// Delete the saved search being edited (two clicks: arm, confirm).
    fn submit_delete_saved_search(&mut self, cx: &mut Context<Self>) {
        if !self.saved_search_confirm_delete {
            self.saved_search_confirm_delete = true;
            cx.notify();
            return;
        }
        let Some((id, _)) = self.saved_search_editing.clone() else {
            return;
        };
        let socket = socket_path();
        let now = now_millis();
        let task = cx.spawn(async move |this, cx| {
            let result = delete_saved_search(&socket, &id, now).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(()) => {
                    this.status_message = "Saved search deleted".into();
                    this.modal = None;
                    if this.scope == Scope::SavedSearch(id.clone()) {
                        this.scope = Scope::All;
                    }
                    this.reload(cx);
                }
                Err(e) => {
                    this.saved_search_error =
                        Some(format!("Could not delete the saved search: {e}"));
                    cx.notify();
                }
            });
        });
        self.saved_search_task = Some(task);
    }

    /// The saved-search dialog: name, match mode, staged conditions and
    /// one condition builder row (field and operator cycle on click).
    fn saved_search_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        let editing = self.saved_search_editing.is_some();
        let field_label = self.saved_search_field.as_str().replace('_', " ");
        let operator_label = self.saved_search_operator.as_str().replace('_', " ");
        let match_label = match self.saved_search_match {
            SearchMatchMode::All => "Match ALL conditions",
            SearchMatchMode::Any => "Match ANY condition",
        };
        let conditions = self
            .saved_search_conditions
            .iter()
            .enumerate()
            .map(|(idx, cond)| {
                let remove_entity = entity.clone();
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded_md()
                    .bg(palette::code_bg())
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.))
                            .text_color(palette::text())
                            .child(format!(
                                "{} {} {}",
                                cond.field.as_str().replace('_', " "),
                                cond.operator.as_str().replace('_', " "),
                                cond.value
                            )),
                    )
                    .child(
                        div()
                            .id(format!("saved-cond-remove-{idx}"))
                            .text_size(px(11.))
                            .text_color(palette::text_faint())
                            .cursor_pointer()
                            .hover(|style| style.text_color(palette::accent()))
                            .child("✕")
                            .on_click(move |_, _window, cx| {
                                remove_entity.update(cx, |this, cx| {
                                    if idx < this.saved_search_conditions.len() {
                                        this.saved_search_conditions.remove(idx);
                                    }
                                    cx.notify();
                                });
                            }),
                    )
            })
            .collect::<Vec<_>>();

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-saved-search")
                    .w_full()
                    .max_w(px(560.))
                    .max_h(px(640.))
                    .overflow_y_scroll()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child(if editing {
                                "Edit saved search"
                            } else {
                                "New saved search"
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child(
                                "A smart collection: the conditions re-run live, so papers \
                                 that start matching appear on their own.",
                            ),
                    )
                    .child(Input::new(&self.saved_search_name).h(px(34.)))
                    .child(self.action_button(
                        "btn-saved-match",
                        match_label,
                        entity.clone(),
                        |this, cx| {
                            this.saved_search_match = match this.saved_search_match {
                                SearchMatchMode::All => SearchMatchMode::Any,
                                SearchMatchMode::Any => SearchMatchMode::All,
                            };
                            cx.notify();
                        },
                    ))
                    .children(conditions)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.))
                            .items_center()
                            .child(self.action_button(
                                "btn-saved-field",
                                &field_label,
                                entity.clone(),
                                |this, cx| {
                                    this.saved_search_field =
                                        next_search_field(this.saved_search_field);
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-saved-operator",
                                &operator_label,
                                entity.clone(),
                                |this, cx| {
                                    this.saved_search_operator =
                                        next_search_operator(this.saved_search_operator);
                                    cx.notify();
                                },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(Input::new(&self.saved_search_value).h(px(32.))),
                            )
                            .child(self.action_button(
                                "btn-saved-add-cond",
                                "Add",
                                entity.clone(),
                                |this, cx| this.stage_saved_search_condition(cx),
                            )),
                    )
                    .when(self.saved_search_error.is_some(), |this| {
                        this.child(
                            div()
                                .w_full()
                                .p(px(8.))
                                .rounded_md()
                                .bg(palette::code_bg())
                                .border_1()
                                .border_color(palette::border())
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(self.saved_search_error.clone().unwrap_or_default()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .when(editing, |this| {
                                this.child(self.action_button(
                                    "btn-delete-saved-search",
                                    if self.saved_search_confirm_delete {
                                        "Confirm delete"
                                    } else {
                                        "Delete"
                                    },
                                    entity.clone(),
                                    |this, cx| this.submit_delete_saved_search(cx),
                                ))
                            })
                            .child(self.action_button(
                                "btn-cancel-saved-search",
                                "Cancel",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = None;
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-confirm-saved-search",
                                "Save",
                                entity.clone(),
                                |this, cx| this.submit_saved_search(cx),
                            )),
                    ),
            )
    }

    /// The colour assigned to a tag, from the loaded vocabulary.
    fn tag_color(&self, name: &str) -> Option<String> {
        self.counts
            .tags
            .iter()
            .find(|t| t.tag == name)
            .and_then(|t| t.color.clone())
    }

    /// Open the tag dialog to rename/recolour (or merge) a tag.
    fn open_edit_tag(
        &mut self,
        name: String,
        count: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tag_mode = Some(TagMode::Edit {
            name: name.clone(),
            count,
        });
        self.tag_color_choice = self.tag_color(&name);
        self.tag_error = None;
        self.tag_name
            .update(cx, |state, cx| state.set_value(&name, window, cx));
        self.modal = Some(Modal::Tag);
        cx.notify();
    }

    /// Ask before deleting a tag.
    fn confirm_delete_tag(&mut self, name: String, count: i64, cx: &mut Context<Self>) {
        self.tag_mode = Some(TagMode::Delete { name, count });
        self.tag_error = None;
        self.modal = Some(Modal::Tag);
        cx.notify();
    }

    /// Apply the tag dialog (rename/merge/recolour or delete).
    fn submit_tag(&mut self, cx: &mut Context<Self>) {
        let Some(mode) = self.tag_mode.clone() else {
            return;
        };
        let socket = socket_path();
        let now = now_millis();
        match mode {
            TagMode::Edit { name, .. } => {
                let new_name = self
                    .tag_name
                    .read_with(cx, |state, _| state.value().to_string());
                let new_name = new_name.trim().to_owned();
                if new_name.is_empty() {
                    self.tag_error = Some("Give the tag a name.".into());
                    cx.notify();
                    return;
                }
                let color = self.tag_color_choice.clone();
                let old = name.clone();
                let task = cx.spawn(async move |this, cx| {
                    let result = update_tag(&socket, &old, &new_name, color.as_deref(), now).await;
                    let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                        Ok(outcome) => {
                            this.status_message = if outcome.merged {
                                format!(
                                    "Merged “{old}” into “{}” ({} papers)",
                                    outcome.tag, outcome.affected
                                )
                            } else {
                                format!("Tag “{}” saved", outcome.tag)
                            };
                            for tag in &mut this.filter.tags {
                                if *tag == old {
                                    *tag = outcome.tag.clone();
                                }
                            }
                            this.filter.tags.sort();
                            this.filter.tags.dedup();
                            if let Some(selected) = &mut this.selected {
                                for tag in &mut selected.tags {
                                    if *tag == old {
                                        *tag = outcome.tag.clone();
                                    }
                                }
                                selected.tags.sort();
                                selected.tags.dedup();
                            }
                            this.modal = None;
                            this.reload(cx);
                        }
                        Err(e) => {
                            this.tag_error = Some(format!("Could not save the tag: {e}"));
                            cx.notify();
                        }
                    });
                });
                self.tag_task = Some(task);
            }
            TagMode::Delete { name, .. } => {
                let task = cx.spawn(async move |this, cx| {
                    let result = delete_tag(&socket, &name, now).await;
                    let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                        Ok(outcome) => {
                            this.status_message = format!(
                                "Deleted tag “{}” ({} papers keep their records)",
                                outcome.tag, outcome.affected
                            );
                            this.filter.tags.retain(|t| t != &name);
                            if let Some(selected) = &mut this.selected {
                                selected.tags.retain(|t| t != &name);
                            }
                            this.modal = None;
                            this.reload(cx);
                        }
                        Err(e) => {
                            this.tag_error = Some(format!("Could not delete the tag: {e}"));
                            cx.notify();
                        }
                    });
                });
                self.tag_task = Some(task);
            }
        }
    }

    /// Add the tag in the inspector input to the selected paper.
    fn add_tag_to_selected(&mut self, cx: &mut Context<Self>) {
        let tag = self
            .tag_input
            .read_with(cx, |state, _| state.value().to_string());
        let tag = tag.trim().to_owned();
        if tag.is_empty() {
            return;
        }
        self.change_selected_tags(tag, true, cx);
    }

    /// Add or remove one tag on the selected paper through the daemon.
    fn change_selected_tags(&mut self, tag: String, adding: bool, cx: &mut Context<Self>) {
        let Some(item) = self.selected.clone() else {
            return;
        };
        let mut tags = item.tags.clone();
        if adding {
            if !tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                tags.push(tag);
            }
        } else {
            tags.retain(|t| !t.eq_ignore_ascii_case(&tag));
        }
        let socket = socket_path();
        let now = now_millis();
        let id = item.id.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = set_item_tags(&socket, &id, tags, now).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(updated) => {
                    this.selected = Some(updated);
                    this.reload(cx);
                }
                Err(e) => {
                    this.status_message = format!("Could not update tags: {e}");
                    cx.notify();
                }
            });
        });
        self.tag_task = Some(task);
    }

    /// The tag dialog: rename (merge hint when the name exists),
    /// colour swatches, or delete confirmation.
    fn tag_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        let mode = self.tag_mode.clone();
        let (title, body, confirm_label) = match &mode {
            Some(TagMode::Edit { name, count }) => (
                "Edit tag",
                format!(
                    "“{name}” is on {count} papers. Renaming onto an existing tag merges them."
                ),
                "Save",
            ),
            Some(TagMode::Delete { name, count }) => (
                "Delete tag",
                format!(
                    "Delete “{name}” from {count} papers? The papers themselves stay in the library."
                ),
                "Delete",
            ),
            None => ("Tag", String::new(), "Save"),
        };
        let swatches = palette::TAG_COLORS.iter().map(|(name, hex)| {
            let entity = entity.clone();
            let hex = hex.to_string();
            let selected = self.tag_color_choice.as_deref() == Some(hex.as_str());
            let color = palette::parse_hex_color(&hex).unwrap_or(palette::accent());
            div()
                .id(format!("tag-swatch-{name}"))
                .w(px(24.))
                .h(px(24.))
                .rounded_full()
                .bg(color)
                .border_2()
                .border_color(if selected {
                    palette::text()
                } else {
                    gpui::rgba(0x00000000)
                })
                .cursor_pointer()
                .on_click(move |_, _window, cx| {
                    entity.update(cx, |this, cx| {
                        this.tag_color_choice = Some(hex.clone());
                        cx.notify();
                    });
                })
        });

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-tag")
                    .w_full()
                    .max_w(px(520.))
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child(body),
                    )
                    .when(matches!(mode, Some(TagMode::Edit { .. })), |this| {
                        this.child(Input::new(&self.tag_name).h(px(34.))).child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.))
                                .items_center()
                                .children(swatches)
                                .child(self.action_button(
                                    "tag-swatch-none",
                                    "None",
                                    entity.clone(),
                                    |this, cx| {
                                        this.tag_color_choice = None;
                                        cx.notify();
                                    },
                                )),
                        )
                    })
                    .when(self.tag_error.is_some(), |this| {
                        this.child(
                            div()
                                .w_full()
                                .p(px(8.))
                                .rounded_md()
                                .bg(palette::code_bg())
                                .border_1()
                                .border_color(palette::border())
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(self.tag_error.clone().unwrap_or_default()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .child(self.action_button(
                                "btn-cancel-tag",
                                "Cancel",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = None;
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-confirm-tag",
                                confirm_label,
                                entity.clone(),
                                |this, cx| this.submit_tag(cx),
                            )),
                    ),
            )
    }

    /// Open the metadata editor for the selected paper.
    fn open_edit_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.selected.clone() else {
            return;
        };
        self.edit_item_id = Some(item.id.clone());
        self.edit_kind = item.item_type.clone();
        self.edit_error = None;
        let mut set = |state: &Entity<InputState>, value: &str, cx: &mut Context<Self>| {
            state.update(cx, |s, cx| s.set_value(value.to_owned(), window, cx));
        };
        set(&self.edit_title, &item.title, cx);
        set(&self.edit_date, item.date.as_deref().unwrap_or(""), cx);
        set(
            &self.edit_year,
            &item.year.map(|y| y.to_string()).unwrap_or_default(),
            cx,
        );
        set(&self.edit_doi, item.doi.as_deref().unwrap_or(""), cx);
        set(&self.edit_url, item.url.as_deref().unwrap_or(""), cx);
        set(
            &self.edit_container,
            item.container_title.as_deref().unwrap_or(""),
            cx,
        );
        set(&self.edit_volume, item.volume.as_deref().unwrap_or(""), cx);
        set(&self.edit_issue, item.issue.as_deref().unwrap_or(""), cx);
        set(&self.edit_pages, item.pages.as_deref().unwrap_or(""), cx);
        set(
            &self.edit_publisher,
            item.publisher.as_deref().unwrap_or(""),
            cx,
        );
        set(&self.edit_isbn, item.isbn.as_deref().unwrap_or(""), cx);
        set(&self.edit_issn, item.issn.as_deref().unwrap_or(""), cx);
        set(
            &self.edit_edition,
            item.edition.as_deref().unwrap_or(""),
            cx,
        );
        set(&self.edit_arxiv, item.arxiv_id.as_deref().unwrap_or(""), cx);
        set(&self.edit_pmid, item.pmid.as_deref().unwrap_or(""), cx);
        let creators = item
            .creators
            .iter()
            .map(|c| c.display())
            .collect::<Vec<_>>()
            .join("\n");
        self.edit_creators
            .update(cx, |s, cx| s.set_value(creators, window, cx));
        self.edit_abstract.update(cx, |s, cx| {
            s.set_value(item.abstract_text.clone().unwrap_or_default(), window, cx)
        });
        self.modal = Some(Modal::EditItem);
        cx.notify();
    }

    /// Save the metadata editor through the daemon.
    fn submit_edit_item(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.edit_item_id.clone() else {
            return;
        };
        let read = |state: &Entity<InputState>, cx: &mut Context<Self>| {
            state.read_with(cx, |s, _| s.value().to_string())
        };
        let optional = |state: &Entity<InputState>, cx: &mut Context<Self>| {
            let v = read(state, cx);
            let v = v.trim().to_owned();
            (!v.is_empty()).then_some(v)
        };
        let year_raw = read(&self.edit_year, cx);
        let year = if year_raw.trim().is_empty() {
            None
        } else {
            match year_raw.trim().parse::<i32>() {
                Ok(y) => Some(y),
                Err(_) => {
                    self.edit_error = Some(format!("Year must be a number, got {year_raw:?}"));
                    cx.notify();
                    return;
                }
            }
        };
        let existing = self
            .selected
            .as_ref()
            .map(|i| i.creators.clone())
            .unwrap_or_default();
        let creators_text = self
            .edit_creators
            .read_with(cx, |s, _| s.value().to_string());
        let creators = match parse_creators_text(&creators_text, &existing) {
            Ok(c) => c,
            Err(e) => {
                self.edit_error = Some(e);
                cx.notify();
                return;
            }
        };
        let abstract_raw = self
            .edit_abstract
            .read_with(cx, |s, _| s.value().to_string());
        let patch = ItemMetadataPatch {
            item_type: self.edit_kind.clone(),
            title: read(&self.edit_title, cx),
            creators,
            date: optional(&self.edit_date, cx),
            year,
            doi: optional(&self.edit_doi, cx),
            url: optional(&self.edit_url, cx),
            container_title: optional(&self.edit_container, cx),
            volume: optional(&self.edit_volume, cx),
            issue: optional(&self.edit_issue, cx),
            pages: optional(&self.edit_pages, cx),
            publisher: optional(&self.edit_publisher, cx),
            isbn: optional(&self.edit_isbn, cx),
            issn: optional(&self.edit_issn, cx),
            edition: optional(&self.edit_edition, cx),
            arxiv_id: optional(&self.edit_arxiv, cx),
            pmid: optional(&self.edit_pmid, cx),
            abstract_text: (!abstract_raw.trim().is_empty())
                .then(|| abstract_raw.trim().to_owned()),
        };
        let socket = socket_path();
        let now = now_millis();
        let task = cx.spawn(async move |this, cx| {
            let result = update_item_metadata(&socket, &id, &patch, now).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(item) => {
                    this.status_message = format!("Saved “{}”", item.title);
                    this.selected = Some(item);
                    this.modal = None;
                    this.reload(cx);
                }
                Err(e) => {
                    this.edit_error = Some(e);
                    cx.notify();
                }
            });
        });
        self.edit_task = Some(task);
    }

    /// The metadata editor: every bibliographic field, labelled.
    fn edit_item_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        let field = |label: &'static str, state: &Entity<InputState>| {
            div()
                .flex()
                .flex_row()
                .gap(px(8.))
                .items_center()
                .child(
                    div()
                        .w(px(76.))
                        .flex_shrink_0()
                        .text_size(px(10.))
                        .text_color(palette::text_faint())
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Input::new(state).h(px(30.))),
                )
        };
        let kinds: [(ItemType, &'static str); 7] = [
            (ItemType::Preprint, "Preprint"),
            (ItemType::JournalArticle, "Journal"),
            (ItemType::Book, "Book"),
            (ItemType::ConferencePaper, "Conference"),
            (ItemType::Thesis, "Thesis"),
            (ItemType::Report, "Report"),
            (ItemType::WebPage, "Web page"),
        ];
        let mut kind_row = div().flex().flex_row().flex_wrap().gap(px(6.));
        for (kind, label) in kinds {
            let entity = entity.clone();
            let active = self.edit_kind == kind;
            kind_row = kind_row.child(
                div()
                    .id(format!("edit-kind-{label}"))
                    .h(px(26.))
                    .px(px(10.))
                    .rounded_md()
                    .bg(if active {
                        palette::accent()
                    } else {
                        palette::button_bg()
                    })
                    .text_size(px(11.))
                    .text_color(if active {
                        palette::on_accent()
                    } else {
                        palette::text()
                    })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(label)
                    .on_click(move |_, _window, cx| {
                        entity.update(cx, |this, cx| {
                            this.edit_kind = kind.clone();
                            cx.notify();
                        });
                    }),
            );
        }

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-edit-item")
                    .w_full()
                    .max_w(px(640.))
                    .max_h(px(760.))
                    .overflow_y_scroll()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("Edit metadata"),
                    )
                    .child(kind_row)
                    .child(field("Title", &self.edit_title))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .child("Creators — one per line: Family, Given"),
                    )
                    .child(Textarea::new(&self.edit_creators).h(px(72.)))
                    .child(field("Date", &self.edit_date))
                    .child(field("Year", &self.edit_year))
                    .child(field("DOI", &self.edit_doi))
                    .child(field("URL", &self.edit_url))
                    .child(field("Journal", &self.edit_container))
                    .child(field("Volume", &self.edit_volume))
                    .child(field("Issue", &self.edit_issue))
                    .child(field("Pages", &self.edit_pages))
                    .child(field("Publisher", &self.edit_publisher))
                    .child(field("ISBN", &self.edit_isbn))
                    .child(field("ISSN", &self.edit_issn))
                    .child(field("Edition", &self.edit_edition))
                    .child(field("arXiv", &self.edit_arxiv))
                    .child(field("PMID", &self.edit_pmid))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .child("Abstract"),
                    )
                    .child(Textarea::new(&self.edit_abstract).h(px(96.)))
                    .when(self.edit_error.is_some(), |this| {
                        this.child(
                            div()
                                .w_full()
                                .p(px(8.))
                                .rounded_md()
                                .bg(palette::code_bg())
                                .border_1()
                                .border_color(palette::border())
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(self.edit_error.clone().unwrap_or_default()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .child(self.action_button(
                                "btn-cancel-edit",
                                "Cancel",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = None;
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-confirm-edit",
                                "Save",
                                entity.clone(),
                                |this, cx| this.submit_edit_item(cx),
                            )),
                    ),
            )
    }

    fn open_new_feed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.feed_error = None;
        self.feed_name
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.feed_url
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.modal = Some(Modal::Feed);
        cx.notify();
    }
    fn submit_feed(&mut self, cx: &mut Context<Self>) {
        let name = self
            .feed_name
            .read_with(cx, |state, _| state.value().to_string());
        let url = self
            .feed_url
            .read_with(cx, |state, _| state.value().to_string());
        if name.trim().is_empty() || url.trim().is_empty() {
            self.feed_error = Some("Give the feed a name and its RSS/Atom URL.".into());
            cx.notify();
            return;
        }
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = add_feed(&socket, name.trim(), url.trim()).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(feed) => {
                    this.modal = None;
                    this.status_message =
                        format!("Feed added: {}. Refresh it from the sidebar.", feed.name);
                    this.reload(cx);
                }
                Err(e) => {
                    this.feed_error = Some(e);
                    cx.notify();
                }
            });
        });
        self.feed_task = Some(task);
    }
    fn refresh_feed(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        self.status_message = format!("Refreshing {name}…");
        cx.notify();
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = refresh_feed(&socket, &id).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(report) => {
                    this.status_message = format!(
                        "{name}: {} fetched, {} added, {} duplicates, {} already seen.",
                        report.fetched, report.added, report.duplicates, report.skipped
                    );
                    this.reload(cx);
                }
                Err(e) => {
                    this.status_message = format!("Feed refresh failed: {e}");
                    cx.notify();
                }
            });
        });
        self.feed_task = Some(task);
    }
    fn delete_feed(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = delete_feed(&socket, &id).await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(()) => {
                    this.status_message = format!("Feed removed: {name}");
                    this.reload(cx);
                }
                Err(e) => {
                    this.status_message = format!("Could not remove feed: {e}");
                    cx.notify();
                }
            });
        });
        self.feed_task = Some(task);
    }
    fn feed_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        div().flex_1().flex().flex_col().items_center().justify_center().bg(palette::app_bg()).p(px(24.)).child(
            div().id("modal-feed").w_full().max_w(px(520.)).p(px(20.)).rounded_lg()
                .bg(palette::panel_bg()).border_1().border_color(palette::border())
                .flex().flex_col().gap(px(10.))
                .child(div().text_size(px(16.)).font_weight(FontWeight::BOLD).child("Add RSS / Atom feed"))
                .child(div().text_size(px(11.)).text_color(palette::text_muted()).child("New entries become unread papers in a collection named after the feed. Refresh is manual; feed settings stay on this device."))
                .child(Input::new(&self.feed_name).h(px(34.)))
                .child(Input::new(&self.feed_url).h(px(34.)))
                .when(self.feed_error.is_some(), |this| this.child(
                    div().w_full().p(px(8.)).rounded_md().bg(palette::code_bg()).border_1().border_color(palette::border())
                        .text_size(px(11.)).text_color(palette::text_muted()).child(self.feed_error.clone().unwrap_or_default())
                ))
                .child(div().flex().flex_row().gap(px(8.)).justify_end()
                    .child(self.action_button("btn-cancel-feed", "Cancel", entity.clone(), |this, cx| { this.modal = None; cx.notify(); }))
                    .child(self.action_button("btn-confirm-feed", "Add feed", entity.clone(), |this, cx| this.submit_feed(cx)))
                ),
        )
    }

    fn collection_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        let mode = self
            .collection_mode
            .clone()
            .unwrap_or(CollectionMode::Create { parent: None });
        let (title, body, confirm_label) = match &mode {
            CollectionMode::Create { parent: None } => (
                "New collection",
                "A collection files your papers. The papers themselves stay where they are."
                    .to_string(),
                "Create",
            ),
            CollectionMode::Create {
                parent: Some((_, parent_name)),
            } => (
                "New subcollection",
                format!(
                    "Inside “{parent_name}”. Selecting “{parent_name}” shows this subcollection's papers too."
                ),
                "Create",
            ),
            CollectionMode::Rename { name, .. } => (
                "Rename collection",
                format!("The collection “{name}” keeps its id and its papers."),
                "Save",
            ),
            CollectionMode::Delete { name, .. } => (
                "Delete collection",
                format!(
                    "Delete “{name}”? The papers in it stay in the library, and its subcollections move up to its parent — only the collection goes."
                ),
                "Delete",
            ),
        };

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-collection")
                    .w_full()
                    .max_w(px(520.))
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child(body),
                    )
                    .when(!matches!(mode, CollectionMode::Delete { .. }), |this| {
                        this.child(Input::new(&self.collection_name).h(px(34.)))
                    })
                    .when(self.collection_error.is_some(), |this| {
                        this.child(
                            div()
                                .w_full()
                                .p(px(8.))
                                .rounded_md()
                                .bg(palette::code_bg())
                                .border_1()
                                .border_color(palette::border())
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(self.collection_error.clone().unwrap_or_default()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .child(self.action_button(
                                "btn-cancel-collection",
                                "Cancel",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = None;
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-confirm-collection",
                                confirm_label,
                                entity.clone(),
                                |this, cx| this.submit_collection(cx),
                            )),
                    ),
            )
    }

    /// The move-to-trash confirmation (issue #13): the same dialog
    /// shape as the permanent-delete one, but the wording says plainly
    /// that this one can be undone from the Trash.
    fn delete_paper_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        let body = match &self.delete_many_targets {
            Some(targets) => {
                let titles: Vec<String> = targets
                    .iter()
                    .take(5)
                    .map(|(_, title)| format!("“{title}”"))
                    .collect();
                let more = if targets.len() > 5 {
                    format!(" and {} more", targets.len() - 5)
                } else {
                    String::new()
                };
                format!(
                    "Move {} papers to the trash? {}{more}. They leave the library, \
                     but nothing is erased: restore them any time from the Trash, \
                     or with Undo right after.",
                    targets.len(),
                    titles.join(", ")
                )
            }
            None => {
                let title = self
                    .delete_target
                    .as_ref()
                    .map(|(_, title)| title.clone())
                    .unwrap_or_default();
                format!(
                    "Move “{title}” to the trash? It leaves the library, \
                     but nothing is erased: restore it any time from the Trash."
                )
            }
        };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-delete-paper")
                    .w_full()
                    .max_w(px(520.))
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("Move to trash?"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child(body),
                    )
                    .when(self.delete_error.is_some(), |this| {
                        this.child(
                            div()
                                .w_full()
                                .p(px(8.))
                                .rounded_md()
                                .bg(palette::code_bg())
                                .border_1()
                                .border_color(palette::border())
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(self.delete_error.clone().unwrap_or_default()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .child(self.action_button(
                                "btn-cancel-delete",
                                "Cancel",
                                entity.clone(),
                                |this, cx| {
                                    this.delete_target = None;
                                    this.delete_many_targets = None;
                                    this.modal = this.delete_return_modal.take();
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-confirm-delete",
                                "Move to trash",
                                entity.clone(),
                                |this, cx| this.submit_delete_paper(cx),
                            )),
                    ),
            )
    }

    /// The permanent-delete confirmation: the same dialog shape as
    /// deleting a collection, but the wording says plainly that this
    /// one cannot be undone.
    fn purge_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        let title = self
            .purge_target
            .as_ref()
            .map(|(_, title)| title.clone())
            .unwrap_or_default();
        let (heading, body_text, confirm_label) = match self.purge_all {
            Some(count) => (
                "Empty the trash?",
                format!(
                    "Delete all {count} papers in the trash permanently? Their records,                      notes and attachments are removed for good. This cannot be undone."
                ),
                "Empty trash",
            ),
            None => (
                "Delete permanently",
                format!(
                    "Delete “{title}” permanently? The record, its notes and its \
                     attachments are removed for good. This cannot be undone."
                ),
                "Delete permanently",
            ),
        };

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-purge-paper")
                    .w_full()
                    .max_w(px(520.))
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child(heading),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child(body_text),
                    )
                    .when(self.purge_error.is_some(), |this| {
                        this.child(
                            div()
                                .w_full()
                                .p(px(8.))
                                .rounded_md()
                                .bg(palette::code_bg())
                                .border_1()
                                .border_color(palette::border())
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(self.purge_error.clone().unwrap_or_default()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .child(self.action_button(
                                "btn-cancel-purge",
                                "Cancel",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = None;
                                    this.purge_target = None;
                                    this.purge_all = None;
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-confirm-purge",
                                confirm_label,
                                entity.clone(),
                                |this, cx| this.submit_purge(cx),
                            )),
                    ),
            )
    }

    /// The duplicates dialog: the records that look like the same paper.
    ///
    /// Zotero's "duplicate items" view. Two records are duplicates when
    /// they share a DOI, or — when they have none — when their titles are
    /// the same once case and punctuation are ignored.
    fn duplicates_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap(px(8.));
        if self.duplicate_groups.is_empty() {
            body = body.child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child("No duplicates found. Every record in this library looks distinct."),
            );
        }
        for group in &self.duplicate_groups {
            let matched = match group.matched_on {
                scholara_models::DuplicateMatch::Doi => format!("same DOI · {}", group.key),
                scholara_models::DuplicateMatch::Isbn => {
                    format!("same ISBN · {}", group.key)
                }
                scholara_models::DuplicateMatch::Title => {
                    format!("same title · {}", group.key)
                }
            };
            let mut rows = div().flex().flex_col().gap(px(4.));
            for item in &group.items {
                let delete_entity = entity.clone();
                let id = item.id.clone();
                let title = item.title.clone();
                rows = rows.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded_md()
                        .bg(palette::card_bg())
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.))
                                .text_color(palette::text())
                                .truncate()
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(palette::text_faint())
                                .child(match item.year {
                                    Some(year) => year.to_string(),
                                    None => "—".to_string(),
                                }),
                        )
                        .child(
                            div()
                                .id(format!("btn-dup-{}", id))
                                .text_size(px(10.))
                                .text_color(palette::accent())
                                .cursor_pointer()
                                .child("Remove")
                                .on_click(move |_, _window, cx| {
                                    delete_entity.update(cx, |this, cx| {
                                        this.confirm_delete_paper(
                                            id.clone(),
                                            title.clone(),
                                            Some(Modal::Duplicates),
                                            cx,
                                        );
                                    });
                                }),
                        ),
                );
            }
            body = body.child(
                div()
                    .w_full()
                    .p(px(10.))
                    .rounded_md()
                    .bg(palette::card_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(palette::text_faint())
                            .child(matched),
                    )
                    .child(rows)
                    .child({
                        let merge_entity = entity.clone();
                        let keep_id = group
                            .items
                            .first()
                            .map(|i| i.id.clone())
                            .unwrap_or_default();
                        let drop_ids: Vec<String> =
                            group.items.iter().skip(1).map(|i| i.id.clone()).collect();
                        div()
                            .id(format!("btn-merge-{keep_id}"))
                            .text_size(px(11.))
                            .text_color(palette::accent())
                            .cursor_pointer()
                            .child("Merge all into the first record")
                            .on_click(move |_, _window, cx| {
                                merge_entity.update(cx, |this, cx| {
                                    this.merge_duplicates(keep_id.clone(), drop_ids.clone(), cx);
                                });
                            })
                    }),
            );
        }

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-duplicates")
                    .w_full()
                    .max_w(px(620.))
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("Duplicate items"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child("Records that look like the same paper. Removing one keeps the other."),
                    )
                    .child(
                        div()
                            .id("duplicates-scroll")
                            .w_full()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(body),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .child(self.action_button(
                                "btn-rescan-duplicates",
                                "Scan again",
                                entity.clone(),
                                |this, cx| this.open_duplicates(cx),
                            ))
                            .child(self.action_button(
                                "btn-close-duplicates",
                                "Close",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = None;
                                    cx.notify();
                                },
                            )),
                    ),
            )
    }

    /// The attach-PDF dialog.
    ///
    /// GPUI has no native file picker in this fork, so the path is typed in.
    fn attach_pdf_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        let title = self
            .selected
            .as_ref()
            .map(|item| item.title.clone())
            .unwrap_or_default();

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-attach-pdf")
                    .w_full()
                    .max_w(px(520.))
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("Attach a PDF"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child(if title.is_empty() {
                                "Select a paper first.".to_string()
                            } else {
                                format!("Attach to “{title}”")
                            }),
                    )
                    .child(Input::new(&self.attach_path).h(px(32.)))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .child(
                                "The file is copied into the library's blob store and linked to this paper.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .child(self.action_button(
                                "btn-cancel-attach",
                                "Cancel",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = None;
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-confirm-attach",
                                "Attach",
                                entity.clone(),
                                |this, cx| this.attach_pdf(cx),
                            )),
                    ),
            )
    }

    /// The sync dialog.
    ///
    /// The op log is exchanged with a peer file: the daemon replays the
    /// peer's operations and writes the merged stream back.
    /// The row of transport buttons: a file, a shared folder, a Git repo.
    fn sync_transport_picker(&self, entity: Entity<ScholaraApp>) -> Div {
        let mut row = div().flex().flex_row().gap(px(6.));
        for transport in [
            SyncTransport::File,
            SyncTransport::Folder,
            SyncTransport::Git,
            SyncTransport::WebDav,
        ] {
            let active = self.sync_transport == transport;
            let pick = entity.clone();
            row = row.child(
                div()
                    .id(format!("sync-transport-{}", transport.id()))
                    .flex_1()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.))
                    .text_color(if active {
                        palette::text()
                    } else {
                        palette::text_muted()
                    })
                    .bg(if active {
                        palette::card_active_bg()
                    } else {
                        palette::card_bg()
                    })
                    .border_1()
                    .border_color(if active {
                        palette::accent()
                    } else {
                        palette::border()
                    })
                    .hover(|style| style.border_color(palette::accent()))
                    .cursor_pointer()
                    .child(div().min_w(px(0.)).truncate().child(transport.label()))
                    .on_click(move |_, _window, cx| {
                        pick.update(cx, |this, cx| {
                            this.sync_transport = transport;
                            cx.notify();
                        });
                    }),
            );
        }
        row
    }

    fn sync_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-sync")
                    .w_full()
                    .max_w(px(520.))
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("Sync"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child(self.sync_transport.hint()),
                    )
                    // The transport: a file, a shared folder or a Git repo.
                    .child(self.sync_transport_picker(entity.clone()))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .child(match self.sync_transport {
                                SyncTransport::File => "The op-log file to exchange.",
                                SyncTransport::Folder => {
                                    "The shared folder every member points at."
                                }
                                SyncTransport::Git => "The local clone of the group's repo.",
                                SyncTransport::WebDav => {
                                    "The https URL of the group's WebDAV collection."
                                }
                            }),
                    )
                    .child(Input::new(&self.sync_path).h(px(32.)))
                    // The Git transport needs a remote and a branch as well.
                    .when(self.sync_transport == SyncTransport::Git, |this| {
                        this.child(
                            div()
                                .text_size(px(10.))
                                .text_color(palette::text_faint())
                                .child("The group's remote and branch."),
                        )
                        .child(Input::new(&self.sync_remote).h(px(32.)))
                        .child(Input::new(&self.sync_branch).h(px(32.)))
                    })
                    .when(self.sync_transport == SyncTransport::WebDav, |this| {
                        this.child(
                            div()
                                .text_size(px(10.))
                                .text_color(palette::text_faint())
                                .child(
                                    "Username and password. The username is remembered on this device; the password stays in this session only and is never written to settings.",
                                ),
                        )
                        .child(Input::new(&self.sync_username).h(px(32.)))
                        .child(Input::new(&self.sync_password).h(px(32.)).mask_toggle())
                    })
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .child(
                                "The group's operations are replayed (last writer wins) and the ops the group is missing are sent back.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .when(self.sync_transport == SyncTransport::WebDav, |this| {
                                this.child(self.action_button(
                                    "btn-test-webdav",
                                    "Test connection",
                                    entity.clone(),
                                    |this, cx| this.test_webdav_connection(cx),
                                ))
                            })
                            .child(self.action_button(
                                "btn-cancel-sync",
                                "Cancel",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = None;
                                    cx.notify();
                                },
                            ))
                            .child(self.action_button(
                                "btn-confirm-sync",
                                "Sync now",
                                entity.clone(),
                                |this, cx| this.run_sync(cx),
                            )),
                    ),
            )
    }

    /// The Zotero import dialog.
    ///
    /// Zotero keeps its library in a SQLite file beside a storage folder that
    /// holds the attachment files. The import itself runs in the daemon — the
    /// app never opens `zotero.sqlite` and never writes `library.sqlite` — so
    /// this dialog only asks for the two paths and shows the outcome.
    fn import_zotero_modal(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> Div {
        let report = self.import_report.clone();

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .id("modal-import")
                    .w_full()
                    .max_w(px(560.))
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .p(px(20.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("Import from Zotero"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child(
                                "Bring a Zotero library into Scholara: the papers, their creators, their tags and their PDF attachments.",
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .child("Zotero database"),
                    )
                    .child(Input::new(&self.zotero_sqlite).h(px(32.)))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .child("Attachment storage"),
                    )
                    .child(Input::new(&self.zotero_storage).h(px(32.)))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .child(
                                "Usually ~/.zotero/zotero.sqlite and ~/.zotero/storage. Quit Zotero first, so it has flushed its database to disk.",
                            ),
                    )
                    .when(self.import_error.is_some(), |this| {
                        this.child(
                            div()
                                .w_full()
                                .p(px(8.))
                                .rounded_md()
                                .bg(palette::code_bg())
                                .border_1()
                                .border_color(palette::border())
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(self.import_error.clone().unwrap_or_default()),
                        )
                    })
                    .when(report.is_some(), |this| {
                        let report = report.clone().unwrap_or_default();
                        this.child(
                            div()
                                .w_full()
                                .p(px(10.))
                                .rounded_md()
                                .bg(palette::card_bg())
                                .border_1()
                                .border_color(palette::accent())
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(palette::text())
                                        .child(format!(
                                            "Imported {} items",
                                            report.items_imported
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(palette::text_muted())
                                        .child(format!(
                                            "{} attachments already in the store · {} skipped",
                                            report.blobs_deduped, report.skipped
                                        )),
                                )
                                .when(!report.errors.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(palette::text_muted())
                                            .child(format!(
                                                "{} record(s) could not be imported",
                                                report.errors.len()
                                            )),
                                    )
                                }),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .justify_end()
                            .child(self.action_button(
                                "btn-cancel-import",
                                "Close",
                                entity.clone(),
                                |this, cx| {
                                    this.modal = None;
                                    cx.notify();
                                },
                            ))
                            .child({
                                // The primary action carries its own handle,
                                // like the "Add" button in the top bar.
                                let import_entity = entity.clone();
                                div()
                                    .id("btn-confirm-import")
                                    .h(px(32.))
                                    .px(px(14.))
                                    .rounded_md()
                                    .bg(palette::accent())
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.))
                                    .text_color(palette::on_accent())
                                    .cursor_pointer()
                                    .child("Import now")
                                    .on_click(move |_, _window, cx| {
                                        import_entity.update(cx, |this, cx| this.submit_import(cx));
                                    })
                            }),
                    ),
            )
    }

    /// The command palette: papers from a whole-library search and the
    /// app's commands, filtered as the user types (issue #14).
    ///
    /// It takes over the workspace like the other dialogs do, and the top bar
    /// stays, so the app never loses its frame.
    ///
    /// The component's own filtering is off (`filterable(false)`): an
    /// external source answers the query. Papers come from
    /// `LibraryDb::palette_search` over the whole live library —
    /// title, authors, tags — debounced and off the UI thread (see
    /// [`Self::palette_query_changed`]); commands are filtered here by
    /// the same query. Keyboard navigation is the component's, over
    /// exactly the rows supplied, and `palette_action` maps the
    /// reported position back through `palette_actions`, built in the
    /// same order.
    fn command_palette_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.palette_reset_selection {
            self.palette_reset_selection = false;
            let first = if self.palette_papers.is_empty() {
                IndexPath::new(0).section(1)
            } else {
                IndexPath::new(0).section(0)
            };
            let state = self.command_state.clone();
            // Deferred: the new rows are only installed when the
            // `Command` element below renders, and setting the
            // selection before that would clear it instead.
            window.defer(cx, move |window, cx| {
                state.update(cx, |state, cx| {
                    state.set_selected_index(Some(first), window, cx);
                });
            });
        }
        let mut actions: Vec<PaletteAction> = Vec::new();
        let mut papers = CommandGroup::new().label("Papers");
        for item in &self.palette_papers {
            actions.push(PaletteAction::SelectPaper(item.id.clone()));
            let mut keywords = vec![item.creators.clone()];
            keywords.extend(item.tags.iter().cloned());
            papers = papers.item(
                CommandItem::new()
                    .label(item.title.clone())
                    .keywords(keywords),
            );
        }
        let paper_count = actions.len();

        let mut commands = CommandGroup::new().label("Commands");
        let query = self.palette_query.trim().to_lowercase();
        let mut command_rows: Vec<(String, PaletteAction)> = vec![
            ("Add by identifier…".into(), PaletteAction::AddPaper),
            ("Add paper manually".into(), PaletteAction::AddPaperManual),
            ("Import from Zotero".into(), PaletteAction::ImportZotero),
            ("Sync".into(), PaletteAction::Sync),
            ("Settings".into(), PaletteAction::Settings),
        ];
        // The schemes are commands too: the palette is the quickest way to
        // switch, without opening the settings dialog first.
        for id in ThemeId::ALL {
            command_rows.push((format!("Theme: {}", id.label()), PaletteAction::Theme(id)));
        }
        for custom in &self.custom_themes {
            command_rows.push((
                format!("Theme: {}", custom.name),
                PaletteAction::CustomTheme(custom.name.clone()),
            ));
        }
        for (label, action) in command_rows {
            if query.is_empty() || label.to_lowercase().contains(&query) {
                actions.push(action);
                commands = commands.item(CommandItem::new().label(label));
            }
        }

        let command_count = actions.len() - paper_count;
        self.palette_actions = actions;
        self.palette_paper_count = paper_count;

        // The palette reports the position of a row, so both callbacks turn
        // that position back into an action.
        let confirm = cx.weak_entity();
        let cancel = cx.weak_entity();
        let queried = cx.weak_entity();
        let palette = Command::new(&self.command_state)
            .group(papers)
            .group(commands)
            .placeholder("Search papers and commands…")
            .max_h(px(palette_list_max_h(paper_count, command_count)))
            // Papers are answered by the database and commands filtered
            // above, so the component must not filter again — a paper
            // matched by author or tag would vanish under its title.
            .filterable(false)
            .on_query(move |query, _window, cx| {
                let query = query.to_string();
                let _ = queried.update(cx, |this, cx| {
                    this.palette_query_changed(query, cx);
                });
            })
            // The frame around the palette is drawn by the panel below.
            .bordered(false)
            .bg(palette::panel_bg())
            .on_confirm(move |index, window, cx| {
                let _ = confirm.update(cx, |this, cx| {
                    this.run_palette_action(index, window, cx);
                });
            })
            .on_cancel(move |window, cx| {
                let _ = cancel.update(cx, |this, cx| this.close_palette(window, cx));
            });

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(palette::app_bg())
            .p(px(24.))
            .child(
                div()
                    .w_full()
                    .max_w(px(560.))
                    .rounded_lg()
                    .bg(palette::panel_bg())
                    .border_1()
                    .border_color(palette::border())
                    .overflow_hidden()
                    .child(palette),
            )
    }

    /// The palette query changed: search the whole library for it.
    ///
    /// Debounced (120 ms; replacing the task cancels the previous
    /// wait) and run on the background executor, like every other
    /// SQLite read. A generation counter drops results that a newer
    /// query has already superseded.
    fn palette_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        self.palette_query = query.clone();
        self.palette_seq += 1;
        let seq = self.palette_seq;
        let Some(store) = self.store.clone() else {
            self.palette_papers.clear();
            cx.notify();
            return;
        };
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(120))
                .await;
            let result = cx
                .background_executor()
                .spawn(async move { store.palette_search(&query, PALETTE_LIMIT) })
                .await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                if this.palette_seq != seq || this.modal != Some(Modal::CommandPalette) {
                    return;
                }
                match result {
                    Ok(papers) => this.palette_papers = papers,
                    Err(e) => {
                        this.palette_papers.clear();
                        this.status_message = format!("Palette search failed: {e}");
                    }
                }
                this.palette_reset_selection = true;
                cx.notify();
            });
        });
        self.palette_task = Some(task);
        cx.notify();
    }

    /// Open the command palette.
    ///
    /// The palette starts with an empty query and takes the focus, so the
    /// user can type right away. The empty query is searched too, so
    /// the rows are the most recent papers in the whole library, not
    /// whatever page the centre pane happens to hold.
    fn open_command_palette(
        &mut self,
        _action: &OpenCommandPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal = Some(Modal::CommandPalette);
        self.command_state.update(cx, |state, cx| {
            state.set_query("", window, cx);
        });
        self.command_state.update(cx, |state, cx| {
            state.focus(window, cx);
        });
        self.palette_query_changed(String::new(), cx);
        cx.notify();
    }

    /// Close the command palette and give the focus back to the shell.
    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        let search = self
            .search
            .read_with(cx, |state, cx| state.focus_handle(cx));
        search.focus(window, cx);
        cx.notify();
    }

    /// The action behind a command-palette row.
    ///
    /// The palette reports the position of the row, not the row itself. The
    /// model has exactly two groups — "Papers" (section 0) and "Commands"
    /// (section 1) — and no ungrouped items, so the section is the group.
    /// The papers come first in `palette_actions`, the commands after them.
    fn palette_action(&self, index: IndexPath) -> Option<PaletteAction> {
        let flat = match index.section {
            0 => index.row,
            1 => self.palette_paper_count + index.row,
            _ => return None,
        };
        self.palette_actions.get(flat).cloned()
    }

    /// Run the action behind a confirmed command-palette row.
    fn run_palette_action(
        &mut self,
        index: IndexPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(action) = self.palette_action(index) else {
            return;
        };
        match action {
            PaletteAction::SelectPaper(id) => {
                self.modal = None;
                // The focus goes back to the shell, so the shortcut keeps
                // working after the palette is gone.
                let search = self
                    .search
                    .read_with(cx, |state, cx| state.focus_handle(cx));
                search.focus(window, cx);
                self.select(id, cx);
            }
            PaletteAction::AddPaper | PaletteAction::AddPaperManual => {
                self.add_error = None;
                self.add_busy = false;
                self.add_manual = action == PaletteAction::AddPaperManual;
                self.add_pdf_mode = false;
                self.modal = Some(Modal::AddPaper);
                // Every paper starts from an empty form, like "+ Add" does.
                self.add_title
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.add_doi
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.add_year
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.add_identifier
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.add_pdf_path
                    .update(cx, |state, cx| state.set_value("", window, cx));
                let focus = self
                    .add_identifier
                    .read_with(cx, |state, cx| state.focus_handle(cx));
                focus.focus(window, cx);
                cx.notify();
            }
            PaletteAction::ImportZotero => {
                // The paths stay as they were, so a failed import can be
                // corrected and retried.
                self.import_report = None;
                self.import_error = None;
                self.modal = Some(Modal::ImportZotero);
                cx.notify();
            }
            PaletteAction::Sync => {
                self.modal = Some(Modal::Sync);
                cx.notify();
            }
            PaletteAction::Settings => {
                self.modal = Some(Modal::Settings);
                cx.notify();
            }
            PaletteAction::Theme(id) => {
                // The palette is gone, so the new scheme is the whole window.
                self.modal = None;
                self.choose_theme(id, cx);
            }
            PaletteAction::CustomTheme(name) => {
                self.modal = None;
                self.choose_custom_theme(&name, cx);
            }
        }
    }

    /// Send the add-paper form to the daemon.
    fn submit_add(&mut self, cx: &mut Context<Self>) {
        let title = self
            .add_title
            .read_with(cx, |state, _| state.value().to_string());
        let doi = self
            .add_doi
            .read_with(cx, |state, _| state.value().to_string());
        let year = self
            .add_year
            .read_with(cx, |state, _| state.value().to_string());
        let title = title.trim().to_string();
        if title.is_empty() {
            self.add_error = Some("A title is required.".to_string());
            cx.notify();
            return;
        }
        let mut item = match Item::new(self.add_kind.clone(), title.clone(), now_millis()) {
            Ok(item) => item,
            Err(e) => {
                self.add_error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        let doi = doi.trim();
        if !doi.is_empty() {
            item.doi = Some(doi.to_string());
        }
        if let Ok(year) = year.trim().parse::<i32>() {
            item.year = Some(year);
            item.date = Some(year.to_string());
        }
        self.add_error = None;
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { upsert_item(&socket, item).await })
                .await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| match result {
                Ok(()) => {
                    this.modal = None;
                    this.status_message = format!("Added \"{title}\"");
                    this.reload(cx);
                }
                Err(e) => {
                    this.add_error = Some(e);
                    cx.notify();
                }
            });
        });
        self.add_task = Some(task);
    }

    /// Magic-wand submit: the daemon resolves the identifier, checks
    /// duplicates, inserts, and fetches the open-access PDF.
    fn submit_add_by_identifier(&mut self, cx: &mut Context<Self>) {
        if self.add_busy {
            return;
        }
        let identifier = self
            .add_identifier
            .read_with(cx, |state, _| state.value().to_string());
        let identifier = identifier.trim().to_string();
        if identifier.is_empty() {
            self.add_error = Some("Paste a DOI, arXiv ID, ISBN or PMID.".to_string());
            cx.notify();
            return;
        }
        self.add_error = None;
        self.add_busy = true;
        cx.notify();
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { add_by_identifier(&socket, &identifier).await })
                .await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                this.add_busy = false;
                match result {
                    Ok(outcome) => {
                        this.modal = None;
                        this.status_message = add_outcome_message(&outcome);
                        // Show the new/existing item even if a filter was
                        // active: reset to the full library first.
                        this.scope = Scope::All;
                        this.filter = ItemFilter::default();
                        this.workspace = Workspace::Library;
                        let item_id = outcome.item_id.clone();
                        this.reload(cx);
                        this.select(item_id, cx);
                    }
                    Err(e) => {
                        this.add_error = Some(e);
                        cx.notify();
                    }
                }
            });
        });
        self.add_task = Some(task);
    }

    /// Dropped-PDF submit: the daemon reads the first pages,
    /// identifies and resolves the paper, dedupes, and attaches the
    /// file — or saves a stub with it attached when identification
    /// fails. The outcome message (identified title, duplicate, or
    /// stub) lands in the status line either way.
    fn submit_add_pdf(&mut self, cx: &mut Context<Self>) {
        if self.add_busy {
            return;
        }
        let path = self
            .add_pdf_path
            .read_with(cx, |state, _| state.value().to_string());
        let path = path.trim().to_string();
        if path.is_empty() {
            self.add_error = Some("Type the path of the PDF to add.".to_string());
            cx.notify();
            return;
        }
        self.add_error = None;
        self.add_busy = true;
        cx.notify();
        let socket = socket_path();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { add_pdf(&socket, &path).await })
                .await;
            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                this.add_busy = false;
                match result {
                    Ok(outcome) => {
                        this.modal = None;
                        this.status_message = outcome.message.clone();
                        this.scope = Scope::All;
                        this.filter = ItemFilter::default();
                        this.workspace = Workspace::Library;
                        let item_id = outcome.item_id.clone();
                        this.reload(cx);
                        this.select(item_id, cx);
                    }
                    Err(e) => {
                        this.add_error = Some(e);
                        cx.notify();
                    }
                }
            });
        });
        self.add_task = Some(task);
    }

    fn action_button(
        &self,
        id: &str,
        label: &str,
        entity: Entity<ScholaraApp>,
        on_click: impl Fn(&mut ScholaraApp, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id.to_string())
            .id(format!("action-{label}"))
            .h(px(32.))
            .px(px(12.))
            .rounded_md()
            .flex_shrink_0()
            .bg(palette::button_bg())
            .hover(|style| style.bg(palette::button_hover_bg()))
            .flex()
            .items_center()
            .text_size(px(12.))
            .text_color(palette::text())
            .cursor_pointer()
            .child(label.to_string())
            .on_click(move |_, _window, cx| {
                entity.update(cx, |this, cx| on_click(this, cx));
            })
    }

    /// The left sidebar: scope, collections and tags with live counts.
    fn sidebar(&self, entity: Entity<ScholaraApp>, cx: &mut Context<Self>) -> impl IntoElement {
        let counts = &self.counts;
        let active_collection = self.filter.collection_id.clone();

        let scope_row = |id: &str, label: &str, icon: Icon, count: String, scope: Scope| {
            let entity = entity.clone();
            let active = self.scope == scope;
            div()
                .id(id.to_string())
                .id(format!("scope-{}", label))
                .h(px(30.))
                .px(px(8.))
                .rounded_md()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .overflow_hidden()
                .bg(if active {
                    palette::card_active_bg()
                } else {
                    gpui::rgba(0x00000000)
                })
                .cursor_pointer()
                .hover(|style| style.bg(palette::card_bg()))
                .child(
                    div()
                        .w(px(16.))
                        .text_color(palette::text_muted())
                        .child(icon),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(if active {
                            palette::text()
                        } else {
                            palette::text_muted()
                        })
                        .truncate()
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(palette::text_faint())
                        .child(count),
                )
                .on_click(move |_, _window, cx| {
                    let scope = scope.clone();
                    entity.update(cx, |this, cx| this.set_scope(scope, cx));
                })
        };

        // The collection tree: indent by depth, chevron expands or
        // collapses a branch, "+" creates a subcollection under the row.
        // Counts are rollup (subtree) by default, own-only when toggled.
        let tree_rows =
            scholara_models::collection_tree_rows(&self.collections, &self.collapsed_collections);
        let collection_rows = tree_rows.iter().map(|row| {
            let collection = &row.collection;
            let count = counts
                .collections
                .iter()
                .find(|c| c.collection_id == collection.id)
                .map(|c| {
                    if self.rollup_counts {
                        c.rollup_count
                    } else {
                        c.count
                    }
                })
                .unwrap_or(0);
            let entity = entity.clone();
            let id = collection.id.clone();
            let name = collection.name.clone();
            let active = active_collection.as_deref() == Some(collection.id.as_str());
            let collapsed = self.collapsed_collections.contains(&collection.id);
            let indent = 8. + (row.depth.min(6) as f32) * 14.;
            // The small actions on the row. They stop the click from
            // bubbling up, so pressing one does not also select the
            // collection.
            let toggle_entity = entity.clone();
            let toggle_id = id.clone();
            let add_entity = entity.clone();
            let add_id = id.clone();
            let add_name = name.clone();
            let rename_entity = entity.clone();
            let rename_id = id.clone();
            let rename_name = name.clone();
            let delete_entity = entity.clone();
            let delete_id = id.clone();
            let delete_name = name.clone();
            div()
                .id(format!("collection-{id}"))
                .h(px(28.))
                .pl(px(indent))
                .pr(px(8.))
                .rounded_md()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .overflow_hidden()
                .bg(if active {
                    palette::card_active_bg()
                } else {
                    gpui::rgba(0x00000000)
                })
                .cursor_pointer()
                .hover(|style| style.bg(palette::card_bg()))
                .child(
                    div()
                        .id(format!("collection-toggle-{id}"))
                        .w(px(14.))
                        .flex_shrink_0()
                        .text_size(px(10.))
                        .text_color(palette::text_faint())
                        .cursor_pointer()
                        .child(if row.has_children {
                            if collapsed { "▸" } else { "▾" }
                        } else {
                            "·"
                        })
                        .on_click(move |_, _window, cx| {
                            cx.stop_propagation();
                            toggle_entity.update(cx, |this, cx| {
                                this.toggle_collection_collapsed(toggle_id.clone(), cx);
                            });
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(if active {
                            palette::text()
                        } else {
                            palette::text_muted()
                        })
                        .truncate()
                        .child(name.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(palette::text_faint())
                        .child(count.to_string()),
                )
                .child(
                    div()
                        .id(format!("collection-add-child-{id}"))
                        .w(px(14.))
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .text_color(palette::text_faint())
                        .cursor_pointer()
                        .hover(|style| style.text_color(palette::accent()))
                        .child("+")
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            add_entity.update(cx, |this, cx| {
                                this.open_new_collection(
                                    Some((add_id.clone(), add_name.clone())),
                                    window,
                                    cx,
                                );
                            });
                        }),
                )
                .child(
                    div()
                        .id(format!("collection-rename-{id}"))
                        .w(px(14.))
                        .flex_shrink_0()
                        .text_size(px(10.))
                        .text_color(palette::text_faint())
                        .cursor_pointer()
                        .hover(|style| style.text_color(palette::accent()))
                        .child(crate::icons::pencil(12.))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            rename_entity.update(cx, |this, cx| {
                                this.open_rename_collection(
                                    rename_id.clone(),
                                    rename_name.clone(),
                                    window,
                                    cx,
                                );
                            });
                        }),
                )
                .child(
                    div()
                        .id(format!("collection-delete-{id}"))
                        .w(px(14.))
                        .flex_shrink_0()
                        .text_size(px(10.))
                        .text_color(palette::text_faint())
                        .cursor_pointer()
                        .hover(|style| style.text_color(palette::accent()))
                        .child(crate::icons::x(12.))
                        .on_click(move |_, _window, cx| {
                            cx.stop_propagation();
                            delete_entity.update(cx, |this, cx| {
                                this.confirm_delete_collection(
                                    delete_id.clone(),
                                    delete_name.clone(),
                                    cx,
                                );
                            });
                        }),
                )
                .on_click(move |_, _window, cx| {
                    entity.update(cx, |this, cx| {
                        let id = if this.filter.collection_id.as_deref() == Some(id.as_str()) {
                            None
                        } else {
                            Some(id.clone())
                        };
                        this.set_collection(id, cx);
                    });
                })
        });

        let selected_tags = self.filter.effective_tags();
        // Past the cap the sidebar says "+N more" (tooltip names them,
        // click expands) instead of silently dropping tags (#16).
        let sidebar_tag_names: Vec<String> =
            self.counts.tags.iter().map(|tag| tag.tag.clone()).collect();
        let sidebar_tag_overflow = if self.sidebar_tags_expanded {
            (sidebar_tag_names.len() > SIDEBAR_TAG_CAP).then(|| "Show fewer".to_string())
        } else {
            tag_overflow_label(sidebar_tag_names.len(), SIDEBAR_TAG_CAP)
        };
        let sidebar_tag_tooltip =
            hidden_tag_names(&sidebar_tag_names, SIDEBAR_TAG_CAP).unwrap_or_default();
        let sidebar_overflow_entity = entity.clone();
        let tag_rows = self
            .counts
            .tags
            .iter()
            .take(if self.sidebar_tags_expanded {
                usize::MAX
            } else {
                SIDEBAR_TAG_CAP
            })
            .map(|tag| {
                let entity = entity.clone();
                let name = tag.tag.clone();
                let count = tag.count;
                let dot = tag
                    .color
                    .as_deref()
                    .and_then(palette::parse_hex_color)
                    .unwrap_or_else(palette::text_faint);
                let edit_entity = entity.clone();
                let edit_name = name.clone();
                let delete_entity = entity.clone();
                let delete_name = name.clone();
                let active = selected_tags.iter().any(|t| t == &tag.tag);
                div()
                    .id(format!("tag-{name}"))
                    .h(px(26.))
                    .px(px(8.))
                    .rounded_md()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .overflow_hidden()
                    .bg(if active {
                        palette::card_active_bg()
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(16.))
                            .flex()
                            .justify_center()
                            .child(div().w(px(8.)).h(px(8.)).rounded_full().bg(dot)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(if active {
                                palette::text()
                            } else {
                                palette::text_muted()
                            })
                            .truncate()
                            .child(name.clone()),
                    )
                    .when(active, |this| {
                        this.child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette::accent())
                                .child("✓"),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_faint())
                            .child(count.to_string()),
                    )
                    .child(
                        div()
                            .id(format!("tag-edit-{name}"))
                            .w(px(16.))
                            .text_color(palette::text_faint())
                            .cursor_pointer()
                            .hover(|style| style.text_color(palette::accent()))
                            .child(crate::icons::pencil(12.))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                edit_entity.update(cx, |this, cx| {
                                    this.open_edit_tag(edit_name.clone(), count, window, cx);
                                });
                            }),
                    )
                    .child(
                        div()
                            .id(format!("tag-delete-{name}"))
                            .w(px(16.))
                            .text_color(palette::text_faint())
                            .cursor_pointer()
                            .hover(|style| style.text_color(palette::accent()))
                            .child(crate::icons::x(12.))
                            .on_click(move |_, _window, cx| {
                                cx.stop_propagation();
                                delete_entity.update(cx, |this, cx| {
                                    this.confirm_delete_tag(delete_name.clone(), count, cx);
                                });
                            }),
                    )
                    .on_click(move |_, _window, cx| {
                        entity.update(cx, |this, cx| {
                            this.toggle_tag(name.clone(), cx);
                        });
                    })
            });

        div()
            .id("sidebar-scroll")
            .w(px(248.))
            .h_full()
            // The tree keeps its width: without this the sidebar was the
            // first thing to be squeezed when the window narrowed, and its
            // rows started to print over each other.
            .flex_shrink_0()
            .bg(palette::panel_bg())
            .border_r_1()
            .border_color(palette::border())
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .p(px(12.))
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(palette::text_faint())
                    .font_weight(FontWeight::BOLD)
                    .mt(px(8.))
                    .mb(px(4.))
                    .child("LIBRARY"),
            )
            .child(scope_row(
                "scope-all",
                "All Papers",
                crate::icons::library(15.),
                counts.all.to_string(),
                Scope::All,
            ))
            .child(scope_row(
                "scope-fav",
                "Favorites",
                crate::icons::star(15.),
                counts.favorites.to_string(),
                Scope::Favorites,
            ))
            .child(scope_row(
                "scope-unfiled",
                "Unfiled",
                crate::icons::inbox(15.),
                counts.unfiled.to_string(),
                Scope::Unfiled,
            ))
            .child(scope_row(
                "scope-trash",
                "Trash",
                crate::icons::trash(15.),
                self.counts.trash.to_string(),
                Scope::Trash,
            ))
            .child(scope_row(
                "scope-queue",
                "Reading Queue",
                crate::icons::library(15.),
                counts.reading_queue.to_string(),
                Scope::ReadingQueue,
            ))
            .child(scope_row(
                "scope-retracted",
                "Retracted",
                crate::icons::inbox(15.),
                counts.retracted.to_string(),
                Scope::Retracted,
            ))
            // The records that look like the same paper — Zotero's
            // "duplicate items" view.
            .child({
                let dup_entity = entity.clone();
                let count = self.duplicate_groups.len() as i64;
                let known = self.duplicates_scanned;
                div()
                    .id("scope-duplicates")
                    .h(px(30.))
                    .px(px(8.))
                    .rounded_md()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|style| style.bg(palette::card_bg()))
                    .child(
                        div()
                            .w(px(16.))
                            .text_color(palette::text_muted())
                            .child(crate::icons::copy(15.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(palette::text_muted())
                            .truncate()
                            .child("Duplicates"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_faint())
                            .child(if known {
                                count.to_string()
                            } else {
                                "—".to_string()
                            }),
                    )
                    .on_click(move |_, _window, cx| {
                        dup_entity.update(cx, |this, cx| this.open_duplicates(cx));
                    })
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .mt(px(14.))
                    .mb(px(4.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .font_weight(FontWeight::BOLD)
                            .child("COLLECTIONS"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            // Rollup counts (subtree) vs own-only.
                            .child({
                                let toggle_entity = entity.clone();
                                div()
                                    .id("btn-collection-count-mode")
                                    .px(px(6.))
                                    .h(px(18.))
                                    .rounded_sm()
                                    .flex()
                                    .items_center()
                                    .text_size(px(10.))
                                    .text_color(palette::text_faint())
                                    .cursor_pointer()
                                    .hover(|style| style.text_color(palette::accent()))
                                    .child(if self.rollup_counts { "rollup" } else { "own" })
                                    .on_click(move |_, _window, cx| {
                                        toggle_entity.update(cx, |this, cx| {
                                            this.rollup_counts = !this.rollup_counts;
                                            cx.notify();
                                        });
                                    })
                            })
                            // Create a top-level collection.
                            .child({
                                let add_entity = entity.clone();
                                div()
                                    .id("btn-new-collection")
                                    .w(px(18.))
                                    .h(px(18.))
                                    .rounded_sm()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.))
                                    .text_color(palette::text_faint())
                                    .cursor_pointer()
                                    .hover(|style| style.text_color(palette::accent()))
                                    .child("+")
                                    .on_click(move |_, window, cx| {
                                        add_entity.update(cx, |this, cx| {
                                            this.open_new_collection(None, window, cx);
                                        });
                                    })
                            }),
                    ),
            )
            .children(collection_rows)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .mt(px(14.))
                    .mb(px(4.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .font_weight(FontWeight::BOLD)
                            .child("SAVED SEARCHES"),
                    )
                    .child({
                        let add_entity = entity.clone();
                        div()
                            .id("btn-new-saved-search")
                            .w(px(18.))
                            .h(px(18.))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.))
                            .text_color(palette::text_faint())
                            .cursor_pointer()
                            .hover(|style| style.text_color(palette::accent()))
                            .child("+")
                            .on_click(move |_, window, cx| {
                                add_entity.update(cx, |this, cx| {
                                    this.open_new_saved_search(window, cx);
                                });
                            })
                    }),
            )
            .children(self.saved_searches.iter().map(|summary| {
                let entity = entity.clone();
                let id = summary.saved_search.id.clone();
                let name = summary.saved_search.name.clone();
                let active = self.scope == Scope::SavedSearch(id.clone());
                let edit_entity = entity.clone();
                let edit_id = id.clone();
                div()
                    .id(format!("saved-search-{id}"))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded_md()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .overflow_hidden()
                    .bg(if active {
                        palette::card_active_bg()
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .cursor_pointer()
                    .hover(|style| style.bg(palette::card_bg()))
                    .child(
                        div()
                            .w(px(16.))
                            .text_color(palette::text_muted())
                            .child(crate::icons::search(14.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(if active {
                                palette::text()
                            } else {
                                palette::text_muted()
                            })
                            .truncate()
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_faint())
                            .child(summary.count.to_string()),
                    )
                    .child(
                        div()
                            .id(format!("saved-search-edit-{id}"))
                            .w(px(16.))
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .cursor_pointer()
                            .hover(|style| style.text_color(palette::accent()))
                            .child(crate::icons::pencil(12.))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                edit_entity.update(cx, |this, cx| {
                                    this.open_edit_saved_search(edit_id.clone(), window, cx);
                                });
                            }),
                    )
                    .on_click(move |_, _window, cx| {
                        entity.update(cx, |this, cx| {
                            if this.scope == Scope::SavedSearch(id.clone()) {
                                this.set_scope(Scope::All, cx);
                            } else {
                                this.filter.collection_id = None;
                                this.filter.tag = None;
                                this.filter.favorites = None;
                                this.filter.unfiled = None;
                                this.set_scope(Scope::SavedSearch(id.clone()), cx);
                            }
                        });
                    })
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .mt(px(14.))
                    .mb(px(4.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .font_weight(FontWeight::BOLD)
                            .child("FEEDS"),
                    )
                    .child({
                        let add_entity = entity.clone();
                        div()
                            .id("btn-new-feed")
                            .w(px(18.))
                            .h(px(18.))
                            .rounded_sm()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.))
                            .text_color(palette::text_faint())
                            .cursor_pointer()
                            .hover(|style| style.text_color(palette::accent()))
                            .child("+")
                            .on_click(move |_, window, cx| {
                                add_entity.update(cx, |this, cx| this.open_new_feed(window, cx));
                            })
                    }),
            )
            .children(self.feeds.iter().map(|feed| {
                let refresh_entity = entity.clone();
                let delete_entity = entity.clone();
                let open_entity = entity.clone();
                let feed_id = feed.id.clone();
                let refresh_id = feed.id.clone();
                let delete_id = feed.id.clone();
                let collection_id = feed.collection_id.clone();
                let name = feed.name.clone();
                let refresh_name = feed.name.clone();
                let delete_name = feed.name.clone();
                div()
                    .id(format!("feed-{feed_id}"))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded_md()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .overflow_hidden()
                    .hover(|style| style.bg(palette::card_bg()))
                    .child(
                        div()
                            .id(format!("feed-open-{feed_id}"))
                            .flex_1()
                            .min_w(px(0.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(palette::text_muted())
                            .truncate()
                            .child(name)
                            .on_click(move |_, _window, cx| {
                                open_entity.update(cx, |this, cx| {
                                    this.set_collection(Some(collection_id.clone()), cx)
                                });
                            }),
                    )
                    .child(
                        div()
                            .id(format!("feed-refresh-{refresh_id}"))
                            .cursor_pointer()
                            .text_size(px(11.))
                            .text_color(palette::text_faint())
                            .child("↻")
                            .on_click(move |_, _window, cx| {
                                cx.stop_propagation();
                                refresh_entity.update(cx, |this, cx| {
                                    this.refresh_feed(refresh_id.clone(), refresh_name.clone(), cx)
                                });
                            }),
                    )
                    .child(
                        div()
                            .id(format!("feed-delete-{delete_id}"))
                            .cursor_pointer()
                            .text_size(px(11.))
                            .text_color(palette::text_faint())
                            .child("✕")
                            .on_click(move |_, _window, cx| {
                                cx.stop_propagation();
                                delete_entity.update(cx, |this, cx| {
                                    this.delete_feed(delete_id.clone(), delete_name.clone(), cx)
                                });
                            }),
                    )
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .mt(px(14.))
                    .mb(px(4.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(palette::text_faint())
                            .font_weight(FontWeight::BOLD)
                            .child("TAGS"),
                    )
                    // Multi-tag mode: papers must carry all selected
                    // tags, or any one of them.
                    .child(
                        div().flex().flex_row().gap(px(2.)).children(
                            [(SearchMatchMode::All, "All"), (SearchMatchMode::Any, "Any")]
                                .into_iter()
                                .map(|(mode, label)| {
                                    let mode_entity = entity.clone();
                                    let active = self.filter.tag_mode == mode;
                                    div()
                                        .id(format!("btn-tag-mode-{label}"))
                                        .px(px(7.))
                                        .h(px(18.))
                                        .rounded_sm()
                                        .flex()
                                        .items_center()
                                        .text_size(px(10.))
                                        .bg(if active {
                                            palette::card_active_bg()
                                        } else {
                                            gpui::rgba(0x00000000)
                                        })
                                        .text_color(if active {
                                            palette::text()
                                        } else {
                                            palette::text_faint()
                                        })
                                        .cursor_pointer()
                                        .hover(|style| style.text_color(palette::accent()))
                                        .child(label)
                                        .on_click(move |_, _window, cx| {
                                            mode_entity.update(cx, |this, cx| {
                                                this.set_tag_mode(mode, cx);
                                            });
                                        })
                                }),
                        ),
                    ),
            )
            .when(!selected_tags.is_empty(), |this| {
                let clear_entity = entity.clone();
                this.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(8.))
                        .mb(px(2.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(format!(
                                    "{} tag{} selected ({})",
                                    selected_tags.len(),
                                    if selected_tags.len() == 1 { "" } else { "s" },
                                    self.filter.tag_mode.as_str(),
                                )),
                        )
                        .child(
                            div()
                                .id("btn-clear-tags")
                                .text_size(px(11.))
                                .text_color(palette::accent())
                                .cursor_pointer()
                                .child("Clear")
                                .on_click(move |_, _window, cx| {
                                    clear_entity.update(cx, |this, cx| {
                                        this.clear_tag_filter(cx);
                                    });
                                }),
                        ),
                )
            })
            .children(tag_rows)
            .when_some(sidebar_tag_overflow, |this, label| {
                let entity = sidebar_overflow_entity.clone();
                let tooltip = sidebar_tag_tooltip.clone();
                this.child(
                    div()
                        .id("sidebar-tags-more")
                        .h(px(26.))
                        .px(px(8.))
                        .rounded_md()
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .text_color(palette::accent())
                        .cursor_pointer()
                        .hover(|style| style.text_color(palette::text()))
                        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                        .child(label)
                        .on_click(move |_, _window, cx| {
                            entity.update(cx, |this, cx| {
                                this.sidebar_tags_expanded = !this.sidebar_tags_expanded;
                                cx.notify();
                            });
                        }),
                )
            })
            // The group: where this library meets the others. The
            // connection is remembered on the device, so the everyday work
            // is one click.
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(palette::text_faint())
                    .font_weight(FontWeight::BOLD)
                    .mt(px(14.))
                    .mb(px(4.))
                    .child("GROUP"),
            )
            .child({
                let group_path = self
                    .sync_path
                    .read_with(cx, |state, _| state.value().to_string());
                let set_up = !group_path.trim().is_empty();
                let sync_entity = entity.clone();
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded_md()
                    .bg(palette::card_bg())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .text_size(px(11.))
                                    .text_color(palette::text())
                                    .truncate()
                                    .child(if set_up {
                                        self.sync_transport.label().to_string()
                                    } else {
                                        "Not set up".to_string()
                                    }),
                            )
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .text_size(px(10.))
                                    .text_color(palette::text_faint())
                                    .truncate()
                                    .child(if set_up {
                                        group_path.clone()
                                    } else {
                                        "Open Sync to join a group".to_string()
                                    }),
                            ),
                    )
                    .when(set_up, |this| {
                        this.child(
                            div()
                                .id("btn-sync-group")
                                .h(px(24.))
                                .rounded_sm()
                                .bg(palette::button_bg())
                                .hover(|style| style.bg(palette::button_hover_bg()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.))
                                .text_color(palette::text())
                                .cursor_pointer()
                                .child("Sync now")
                                .on_click(move |_, _window, cx| {
                                    sync_entity.update(cx, |this, cx| this.run_sync(cx));
                                }),
                        )
                    })
            })
    }

    /// The centre workspace: the tab strip plus the active view.
    fn workspace_view(
        &self,
        entity: Entity<ScholaraApp>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let library_tab = self.tab(
            "Library",
            self.workspace == Workspace::Library,
            "tab-library",
            entity.clone(),
            |this: &mut ScholaraApp, _cx| this.workspace = Workspace::Library,
        );

        let pdf_tab = self.pdf.as_ref().map(|pane| {
            let title = pane.read(cx).title();
            self.tab(
                title,
                self.workspace == Workspace::Pdf,
                "tab-pdf",
                entity.clone(),
                |this: &mut ScholaraApp, _cx| this.workspace = Workspace::Pdf,
            )
        });

        let content: gpui::Div = match self.workspace {
            Workspace::Library => self.library(entity.clone(), cx),
            Workspace::Pdf => match &self.pdf {
                Some(pane) => div().child(pane.clone()),
                None => div().child(
                    div()
                        .p(px(16.))
                        .text_size(px(12.))
                        .text_color(palette::text_faint())
                        .child("No document is open."),
                ),
            },
        };

        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(30.))
                    .px(px(8.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .overflow_hidden()
                    .border_b_1()
                    .border_color(palette::border())
                    .child(library_tab)
                    .when(pdf_tab.is_some(), |this| this.child(pdf_tab.unwrap())),
            )
            .child(content)
    }

    /// A workspace tab.
    fn tab(
        &self,
        label: impl Into<gpui::SharedString>,
        active: bool,
        id: &str,
        entity: Entity<ScholaraApp>,
        action: impl Fn(&mut ScholaraApp, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let label: gpui::SharedString = label.into();
        div()
            .id(id.to_string())
            .h(px(22.))
            .px(px(10.))
            .rounded_sm()
            // A PDF can have a very long file name. The tab keeps its place
            // in the bar and cuts the name off with an ellipsis instead of
            // pushing the other tabs out of the window.
            .max_w(px(220.))
            .overflow_hidden()
            .bg(if active {
                palette::card_active_bg()
            } else {
                gpui::rgba(0x00000000)
            })
            .flex()
            .items_center()
            .text_size(px(11.))
            .text_color(if active {
                palette::text()
            } else {
                palette::text_muted()
            })
            .cursor_pointer()
            .child(div().min_w(px(0.)).truncate().child(label))
            .on_click(move |_, _window, cx| {
                entity.update(cx, |this, cx| action(this, cx));
            })
    }

    /// The centre pane: the library list.
    fn library(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> gpui::Div {
        if self.scope == Scope::Trash {
            return self.trash_view(entity);
        }
        let selected_id = self.selected.as_ref().map(|i| i.id.clone());
        let title = match &self.scope {
            Scope::All => "Library".to_string(),
            Scope::Favorites => "Favorites".to_string(),
            Scope::Unfiled => "Unfiled".to_string(),
            // Handled by `trash_view` above.
            Scope::Trash => "Trash".to_string(),
            Scope::ReadingQueue => "Reading Queue".to_string(),
            Scope::Retracted => "Retracted".to_string(),
            Scope::SavedSearch(id) => self
                .saved_searches
                .iter()
                .find(|s| &s.saved_search.id == id)
                .map(|s| s.saved_search.name.clone())
                .unwrap_or_else(|| "Saved search".to_string()),
        };

        let cards = self.items.iter().map(|item| {
            let entity = entity.clone();
            let check_entity = entity.clone();
            let id = item.id.clone();
            let check_id = item.id.clone();
            let checked = self.checked_ids.iter().any(|checked| checked == &item.id);
            let active = selected_id.as_deref() == Some(item.id.as_str());
            div()
                .id(format!("item-{id}"))
                .id(format!("item-{}", item.id))
                .w_full()
                .p(px(12.))
                .mb(px(8.))
                .rounded_lg()
                .bg(if active {
                    palette::card_active_bg()
                } else {
                    palette::card_bg()
                })
                .border_1()
                .border_color(if active {
                    palette::accent()
                } else {
                    palette::border()
                })
                .cursor_pointer()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(8.))
                        // Tick box for multi-delete; clicking it must not
                        // also select the paper.
                        .child(
                            div()
                                .id(format!("check-{check_id}"))
                                .size(px(18.))
                                .flex_shrink_0()
                                .rounded_sm()
                                .border_1()
                                .border_color(if checked {
                                    palette::accent()
                                } else {
                                    palette::text_faint()
                                })
                                .bg(if checked {
                                    palette::accent()
                                } else {
                                    gpui::rgba(0x00000000)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(palette::on_accent())
                                .child(if checked { "✓" } else { "" })
                                .on_click(move |_, _window, cx| {
                                    cx.stop_propagation();
                                    check_entity.update(cx, |this, cx| {
                                        this.toggle_checked(check_id.clone(), cx)
                                    });
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(13.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(palette::text())
                                .line_height(px(18.))
                                // A very long title takes two lines and no more.
                                .line_clamp(2)
                                .child(item.title.clone()),
                        ),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .text_size(px(11.))
                        .text_color(palette::text_muted())
                        .truncate()
                        .child(item_meta(item)),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(4.))
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded_sm()
                                .bg(palette::button_bg())
                                .text_size(px(10.))
                                .text_color(palette::text_muted())
                                .child(format!("{} · P{}", item.reading_status, item.priority)),
                        )
                        .when(item.retracted, |this| {
                            this.child(
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded_sm()
                                    .bg(palette::code_bg())
                                    .text_size(px(10.))
                                    .text_color(palette::accent())
                                    .child("RETRACTED"),
                            )
                        })
                        .children(item.tags.iter().take(CARD_TAG_CAP).map(|tag| {
                            let (bg, text) =
                                palette::tag_chip_colors(self.tag_color(tag).as_deref());
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded_sm()
                                .max_w(px(160.))
                                .overflow_hidden()
                                .bg(bg)
                                .text_size(px(10.))
                                .text_color(text)
                                .child(div().min_w(px(0.)).truncate().child(format!("#{tag}")))
                        }))
                        .when_some(
                            tag_overflow_label(item.tags.len(), CARD_TAG_CAP),
                            |this, label| {
                                let tooltip =
                                    hidden_tag_names(&item.tags, CARD_TAG_CAP).unwrap_or_default();
                                this.child(
                                    div()
                                        .id(format!("item-tags-more-{}", item.id))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded_sm()
                                        .bg(palette::button_bg())
                                        .text_size(px(10.))
                                        .text_color(palette::accent())
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tooltip.clone()).build(window, cx)
                                        })
                                        .child(label),
                                )
                            },
                        ),
                )
                .on_click(move |_, _window, cx| {
                    tracing::info!(item = %id, "library card clicked");
                    entity.update(cx, |this, cx| this.select(id.clone(), cx));
                })
        });

        let header = div()
            .h(px(44.))
            .px(px(16.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .overflow_hidden()
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .min_w(px(0.))
                    .truncate()
                    .child(format!("{title} · {} papers", self.counts.all)),
            )
            .when(!self.items.is_empty(), |this| {
                this.child(self.settings_button(
                    "btn-select-all".into(),
                    "Select all",
                    entity.clone(),
                    |this, cx| this.select_all_checked(cx),
                ))
            })
            .when(!self.checked_ids.is_empty(), |this| {
                let count = self.checked_ids.len();
                this.child(self.settings_button(
                    "btn-delete-checked".into(),
                    &format!("Move {count} to trash"),
                    entity.clone(),
                    |this, cx| this.confirm_delete_checked(cx),
                ))
                .child(self.settings_button(
                    "btn-deselect-all".into(),
                    "Deselect all",
                    entity.clone(),
                    |this, cx| this.deselect_all_checked(cx),
                ))
            })
            .child(self.sort_control(entity.clone()));

        // Passage hits inside PDFs, above the paper cards: the exact
        // page and snippet that matched, not just the paper.
        let hits_section = (!self.full_text_hits.is_empty()).then(|| {
            let rows = self.full_text_hits.iter().map(|hit| {
                let entity = entity.clone();
                let item_id = hit.item_id.clone();
                let hit_page = hit.page;
                let page_label = hit
                    .page
                    .map(|p| format!("p. {}", p + 1))
                    .unwrap_or_default();
                div()
                    .id(format!("full-text-hit-{}", hit.chunk_id))
                    .w_full()
                    .p(px(10.))
                    .mb(px(6.))
                    .rounded_lg()
                    .bg(palette::card_bg())
                    .border_1()
                    .border_color(palette::border())
                    .cursor_pointer()
                    .hover(|style| style.bg(palette::card_active_bg()))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(palette::accent())
                            .child(format!("{} · {}", hit.title, page_label)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .child(hit.snippet.clone()),
                    )
                    .on_click(move |_, _window, cx| {
                        entity.update(cx, |this, cx| {
                            this.open_passage(item_id.clone(), hit_page, cx)
                        });
                    })
            });
            div()
                .w_full()
                .max_w(px(720.))
                .mb(px(12.))
                .child(
                    div()
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(palette::text_faint())
                        .mb(px(6.))
                        .child("IN PDFs"),
                )
                .children(rows)
        });

        let mut body = div()
            .id("library-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p(px(16.))
            .when_some(hits_section, |this, section| this.child(section))
            .child(div().w_full().max_w(px(720.)).children(cards).when(
                self.next_cursor.is_some(),
                |this| {
                    let entity = entity.clone();
                    this.child(
                        div()
                            .id("load-more")
                            .mt(px(4.))
                            .px(px(12.))
                            .h(px(30.))
                            .rounded_md()
                            .bg(palette::button_bg())
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(palette::text_muted())
                            .child("Load more")
                            .on_click(move |_, _window, cx| {
                                entity.update(cx, |this, cx| this.load_more(cx));
                            }),
                    )
                },
            ));

        if self.items.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .py(px(48.))
                    .child(
                        div()
                            .size(px(56.))
                            .rounded_lg()
                            .bg(palette::logo_badge_bg())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(ImageSource::Render(self.logo.clone()))
                                    .w(px(46.))
                                    .h(px(46.)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(palette::text_muted())
                            .child(empty_state_text(self)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_faint())
                            .child("Add a paper, or import a Zotero export, to fill your library."),
                    ),
            );
        }

        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .child(header)
            .child(div().w_full().border_b_1().border_color(palette::border()))
            .child(body)
    }

    /// The centre pane in the Trash scope: trashed papers, most
    /// recently trashed first, each with Restore and Delete
    /// permanently. Permanent delete asks first (see `purge_modal`).
    fn trash_view(&self, entity: Entity<ScholaraApp>) -> gpui::Div {
        let cards = self.trash_items.iter().map(|item| {
            let restore_entity = entity.clone();
            let purge_entity = entity.clone();
            let id = item.id.clone();
            let title = item.title.clone();
            let purge_id = id.clone();
            let purge_title = title.clone();
            div()
                .id(format!("trash-item-{id}"))
                .w_full()
                .p(px(12.))
                .mb(px(8.))
                .rounded_lg()
                .bg(palette::card_bg())
                .border_1()
                .border_color(palette::border())
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(palette::text())
                        .line_height(px(18.))
                        .line_clamp(2)
                        .child(item.title.clone()),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .text_size(px(11.))
                        .text_color(palette::text_muted())
                        .truncate()
                        .child(item_meta(item)),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.))
                                .text_color(palette::text_faint())
                                .truncate()
                                .child(format!("Trashed {}", trashed_date(item.updated_at))),
                        )
                        .child(
                            div()
                                .id(format!("btn-restore-{id}"))
                                .h(px(28.))
                                .px(px(10.))
                                .rounded_md()
                                .flex_shrink_0()
                                .bg(palette::button_bg())
                                .hover(|style| style.bg(palette::button_hover_bg()))
                                .flex()
                                .items_center()
                                .text_size(px(11.))
                                .text_color(palette::text())
                                .cursor_pointer()
                                .child("Restore")
                                .on_click(move |_, _window, cx| {
                                    restore_entity.update(cx, |this, cx| {
                                        this.restore_trashed(id.clone(), title.clone(), cx);
                                    });
                                }),
                        )
                        .child(
                            div()
                                .id(format!("btn-purge-{purge_id}"))
                                .h(px(28.))
                                .px(px(10.))
                                .rounded_md()
                                .flex_shrink_0()
                                .bg(palette::button_bg())
                                .hover(|style| style.bg(palette::button_hover_bg()))
                                .flex()
                                .items_center()
                                .text_size(px(11.))
                                .text_color(palette::accent())
                                .cursor_pointer()
                                .child("Delete permanently")
                                .on_click(move |_, _window, cx| {
                                    purge_entity.update(cx, |this, cx| {
                                        this.confirm_purge(
                                            purge_id.clone(),
                                            purge_title.clone(),
                                            cx,
                                        );
                                    });
                                }),
                        ),
                )
        });

        let header = div()
            .h(px(44.))
            .px(px(16.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .overflow_hidden()
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .min_w(px(0.))
                    .truncate()
                    .child(format!("Trash · {} papers", self.counts.trash)),
            )
            .when(self.counts.trash > 0, |this| {
                this.child(self.action_button(
                    "btn-empty-trash",
                    "Empty trash",
                    entity.clone(),
                    |this, cx| this.confirm_empty_trash(cx),
                ))
            });

        let mut body = div()
            .id("trash-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p(px(16.))
            .child(div().w_full().max_w(px(720.)).children(cards).when(
                self.trash_next_cursor.is_some(),
                |this| {
                    let entity = entity.clone();
                    this.child(
                        div()
                            .id("trash-load-more")
                            .mt(px(4.))
                            .px(px(12.))
                            .h(px(30.))
                            .rounded_md()
                            .bg(palette::button_bg())
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(palette::text_muted())
                            .child("Load more")
                            .on_click(move |_, _window, cx| {
                                entity.update(cx, |this, cx| this.load_more_trash(cx));
                            }),
                    )
                },
            ));

        if self.trash_items.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .py(px(48.))
                    .child(
                        div()
                            .size(px(56.))
                            .rounded_lg()
                            .bg(palette::logo_badge_bg())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(palette::text_muted())
                            .child(crate::icons::trash(28.)),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(palette::text_muted())
                            .child("The trash is empty."),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(palette::text_faint())
                            .child(
                                "Papers you delete land here first, so a misclick is never final.",
                            ),
                    ),
            );
        }

        div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .child(header)
            .child(div().w_full().border_b_1().border_color(palette::border()))
            .child(body)
    }

    /// The sort control in the library header.
    ///
    /// The buttons set `ItemFilter::sort`, which is what the keyset query
    /// actually orders by — the label can no longer drift from the query.
    fn sort_control(&self, entity: Entity<ScholaraApp>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_faint())
                    .child("Sort"),
            )
            .children(SORTS.iter().map(|(sort, label)| {
                let entity = entity.clone();
                let active = self.filter.sort == *sort;
                div()
                    .id(SharedString::from(format!("sort-{label}")))
                    .h(px(24.))
                    .px(px(8.))
                    .rounded_sm()
                    .bg(if active {
                        palette::button_hover_bg()
                    } else {
                        palette::button_bg()
                    })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(if active {
                        palette::text()
                    } else {
                        palette::text_muted()
                    })
                    .child(*label)
                    .on_click(move |_, _window, cx| {
                        entity.update(cx, |this, cx| {
                            this.filter.sort = *sort;
                            this.reload(cx);
                        });
                    })
            }))
    }

    /// The right inspector pane.
    fn inspector(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.selected {
            // An empty inspector is a chance to show what the app is.
            None => div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(
                    div()
                        .size(px(52.))
                        .rounded_lg()
                        .bg(palette::logo_badge_bg())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            img(ImageSource::Render(self.logo.clone()))
                                .w(px(42.))
                                .h(px(42.)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(palette::text_muted())
                        .child("Select a paper to see its details."),
                ),
            Some(item) => div().child(self.inspector_body(item, entity.clone())),
        };

        div()
            .id("inspector-scroll")
            .w(px(340.))
            .h_full()
            // Like the sidebar, the inspector holds its width and the
            // workspace in the middle gives way.
            .flex_shrink_0()
            .bg(palette::panel_bg())
            .border_l_1()
            .border_color(palette::border())
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .p(px(16.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .mb(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("Details"),
                    )
                    .when(self.selected.is_some(), |this| {
                        let entity = entity.clone();
                        this.child(
                            div()
                                .id("btn-edit-item")
                                .h(px(26.))
                                .px(px(10.))
                                .rounded_md()
                                .bg(palette::button_bg())
                                .hover(|style| style.bg(palette::button_hover_bg()))
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .text_size(px(11.))
                                .text_color(palette::text())
                                .cursor_pointer()
                                .child(crate::icons::pencil(12.))
                                .child("Edit")
                                .on_click(move |_, window, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.open_edit_item(window, cx);
                                    });
                                }),
                        )
                    }),
            )
            .child(content)
    }

    /// The body of the inspector for one selected item.
    fn inspector_body(&self, item: &Item, entity: Entity<ScholaraApp>) -> impl IntoElement {
        let favorite = self
            .items
            .iter()
            .find(|i| i.id == item.id)
            .map(|i| i.is_favorite)
            .unwrap_or(false);
        let (reading_status, priority, retracted) = self
            .items
            .iter()
            .find(|i| i.id == item.id)
            .map(|i| (i.reading_status.clone(), i.priority, i.retracted))
            .unwrap_or_else(|| ("unread".into(), 0, false));

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .line_height(px(19.))
                    .child(item.title.clone()),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child(creator_line(item)),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(palette::text_faint())
                    .child(venue_line(item)),
            );

        // Rich bibliographic details, one row per recorded field.
        let details = detail_rows(item);
        if !details.is_empty() {
            body = body.child(
                div()
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(palette::text_faint())
                    .mt(px(6.))
                    .child("DETAILS"),
            );
            for (label, value) in details {
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.))
                        .child(
                            div()
                                .w(px(76.))
                                .flex_shrink_0()
                                .text_size(px(10.))
                                .text_color(palette::text_faint())
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.))
                                .text_color(palette::text())
                                .child(value),
                        ),
                );
            }
        }

        // The abstract, when the source recorded one.
        if let Some(abstract_text) = &item.abstract_text {
            let text = abstract_text.clone();
            body = body
                .child(
                    div()
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(palette::text_faint())
                        .mt(px(6.))
                        .child("ABSTRACT"),
                )
                .child(
                    div()
                        .id("abstract-block")
                        .w_full()
                        .max_h(px(120.))
                        .overflow_y_scroll()
                        .p(px(8.))
                        .rounded_md()
                        .bg(palette::code_bg())
                        .border_1()
                        .border_color(palette::border())
                        .text_size(px(10.))
                        .text_color(palette::text_muted())
                        .child(text),
                );
        }

        // Star and delete act on the selected paper.
        let star_entity = entity.clone();
        body = body.child(
            div().w_full().flex().flex_row().gap(px(6.)).child(
                div()
                    .id("btn-star")
                    .h(px(26.))
                    .px(px(10.))
                    .rounded_md()
                    .bg(if favorite {
                        palette::button_hover_bg()
                    } else {
                        palette::button_bg()
                    })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(if favorite {
                        palette::accent()
                    } else {
                        palette::text_muted()
                    })
                    .gap(px(5.))
                    .child(crate::icons::star(12.))
                    .child(if favorite { "Starred" } else { "Star" })
                    .on_click(move |_, _window, cx| {
                        star_entity.update(cx, |this, cx| this.toggle_favorite(cx));
                    }),
            ),
        );

        if retracted {
            body = body.child(
                div()
                    .w_full()
                    .p(px(8.))
                    .rounded_md()
                    .bg(palette::code_bg())
                    .border_1()
                    .border_color(palette::accent())
                    .text_size(px(11.))
                    .text_color(palette::accent())
                    .child("Retraction notice recorded — check the publisher page before citing."),
            );
        }

        {
            let entity = entity.clone();
            body = body.child(
                div()
                    .id("btn-check-retraction")
                    .h(px(26.))
                    .px(px(10.))
                    .rounded_md()
                    .bg(palette::button_bg())
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child("Check retraction notices")
                    .on_click(move |_, _window, cx| {
                        entity.update(cx, |this, cx| this.check_retraction(cx));
                    }),
            );
        }
        body = body.child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(palette::text_faint())
                .mt(px(6.))
                .child("READING"),
        );
        body = body.child(
            div().flex().flex_row().flex_wrap().gap(px(6.)).children(
                [
                    ("unread", "Unread"),
                    ("reading", "Reading"),
                    ("read", "Read"),
                ]
                .into_iter()
                .map(|(value, label)| {
                    let entity = entity.clone();
                    let active = reading_status == value;
                    div()
                        .id(format!("reading-{value}"))
                        .h(px(26.))
                        .px(px(10.))
                        .rounded_md()
                        .bg(if active {
                            palette::button_hover_bg()
                        } else {
                            palette::button_bg()
                        })
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(if active {
                            palette::accent()
                        } else {
                            palette::text_muted()
                        })
                        .child(label)
                        .on_click(move |_, _window, cx| {
                            entity.update(cx, |this, cx| this.set_reading(Some(value), None, cx));
                        })
                }),
            ),
        );
        body = body.child(div().flex().flex_row().flex_wrap().gap(px(6.)).children(
            (0_i64..=3).map(|value| {
                let entity = entity.clone();
                let active = priority == value;
                div()
                    .id(format!("priority-{value}"))
                    .h(px(26.))
                    .px(px(10.))
                    .rounded_md()
                    .bg(if active {
                        palette::button_hover_bg()
                    } else {
                        palette::button_bg()
                    })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(if active {
                        palette::accent()
                    } else {
                        palette::text_muted()
                    })
                    .child(format!("Priority {value}"))
                    .on_click(move |_, _window, cx| {
                        entity.update(cx, |this, cx| this.set_reading(None, Some(value), cx));
                    })
            }),
        ));

        // Tags: coloured chips with remove, an add box, and suggestions
        // from the existing vocabulary.
        body = body.child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(palette::text_faint())
                .mt(px(6.))
                .child("TAGS"),
        );
        let inspector_tag_overflow = if self.inspector_tags_expanded {
            (item.tags.len() > INSPECTOR_TAG_CAP).then(|| "Show fewer".to_string())
        } else {
            tag_overflow_label(item.tags.len(), INSPECTOR_TAG_CAP)
        };
        let inspector_overflow_entity = entity.clone();
        body = body.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.))
                .children(
                    item.tags
                        .iter()
                        .take(if self.inspector_tags_expanded {
                            usize::MAX
                        } else {
                            INSPECTOR_TAG_CAP
                        })
                        .map(|tag| {
                            let (bg, text) =
                                palette::tag_chip_colors(self.tag_color(tag).as_deref());
                            let remove_entity = entity.clone();
                            let remove_tag = tag.clone();
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.))
                                .px(px(7.))
                                .py(px(2.))
                                .rounded_sm()
                                .max_w(px(180.))
                                .overflow_hidden()
                                .bg(bg)
                                .text_size(px(10.))
                                .text_color(text)
                                .child(div().min_w(px(0.)).truncate().child(format!("#{tag}")))
                                .child(
                                    div()
                                        .id(format!("tag-remove-{tag}"))
                                        .cursor_pointer()
                                        .child("✕")
                                        .on_click(move |_, _window, cx| {
                                            remove_entity.update(cx, |this, cx| {
                                                this.change_selected_tags(
                                                    remove_tag.clone(),
                                                    false,
                                                    cx,
                                                );
                                            });
                                        }),
                                )
                        }),
                )
                .when_some(inspector_tag_overflow, |this, label| {
                    let entity = inspector_overflow_entity.clone();
                    this.child(
                        div()
                            .id("inspector-tags-more")
                            .px(px(7.))
                            .py(px(2.))
                            .rounded_sm()
                            .bg(palette::button_bg())
                            .text_size(px(10.))
                            .text_color(palette::accent())
                            .cursor_pointer()
                            .child(label)
                            .on_click(move |_, _window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.inspector_tags_expanded = !this.inspector_tags_expanded;
                                    cx.notify();
                                });
                            }),
                    )
                }),
        );
        body = body.child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Input::new(&self.tag_input).h(px(28.))),
                )
                .child(
                    self.action_button("btn-add-tag", "Add tag", entity.clone(), |this, cx| {
                        this.add_tag_to_selected(cx)
                    }),
                ),
        );
        let all_suggestions: Vec<String> = self
            .counts
            .tags
            .iter()
            .map(|t| t.tag.clone())
            .filter(|t| !item.tags.iter().any(|x| x.eq_ignore_ascii_case(t)))
            .collect();
        let suggestions: Vec<String> = all_suggestions.iter().take(8).cloned().collect();
        let suggestion_overflow = tag_overflow_label(all_suggestions.len(), 8);
        let suggestion_tooltip = hidden_tag_names(&all_suggestions, 8).unwrap_or_default();
        if !suggestions.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(suggestions.iter().map(|tag| {
                        let (bg, text) = palette::tag_chip_colors(self.tag_color(tag).as_deref());
                        let add_entity = entity.clone();
                        let add_tag = tag.clone();
                        div()
                            .id(format!("tag-suggest-{tag}"))
                            .px(px(7.))
                            .py(px(2.))
                            .rounded_sm()
                            .bg(bg)
                            .text_size(px(10.))
                            .text_color(text)
                            .cursor_pointer()
                            .child(format!("+ #{tag}"))
                            .on_click(move |_, _window, cx| {
                                add_entity.update(cx, |this, cx| {
                                    this.change_selected_tags(add_tag.clone(), true, cx);
                                });
                            })
                    }))
                    .when_some(suggestion_overflow, |this, label| {
                        let tooltip = suggestion_tooltip.clone();
                        this.child(
                            div()
                                .id("tag-suggestions-more")
                                .px(px(7.))
                                .py(px(2.))
                                .rounded_sm()
                                .bg(palette::button_bg())
                                .text_size(px(10.))
                                .text_color(palette::accent())
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tooltip.clone()).build(window, cx)
                                })
                                .child(label),
                        )
                    }),
            );
        }

        body = body.child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(palette::text_faint())
                .mt(px(6.))
                .child("RELATED"),
        );
        if self.related.is_empty() {
            body = body.child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child("No related papers yet"),
            );
        } else {
            body = body.child(div().flex().flex_col().gap(px(4.)).children(
                self.related.iter().map(|rel| {
                    let select_entity = entity.clone();
                    let unlink_entity = entity.clone();
                    let rel_id = rel.id.clone();
                    let unlink_id = rel.id.clone();
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id(format!("related-{rel_id}"))
                                .flex_1()
                                .min_w(px(0.))
                                .cursor_pointer()
                                .text_size(px(11.))
                                .text_color(palette::accent())
                                .truncate()
                                .child(rel.title.clone())
                                .on_click(move |_, _window, cx| {
                                    select_entity
                                        .update(cx, |this, cx| this.select(rel_id.clone(), cx));
                                }),
                        )
                        .child(
                            div()
                                .id(format!("related-unlink-{unlink_id}"))
                                .cursor_pointer()
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child("✕")
                                .on_click(move |_, _window, cx| {
                                    unlink_entity.update(cx, |this, cx| {
                                        this.change_related(unlink_id.clone(), false, cx)
                                    });
                                }),
                        )
                }),
            ));
        }
        {
            let candidates: Vec<ItemSummary> = self
                .items
                .iter()
                .filter(|candidate| {
                    candidate.id != item.id
                        && !self.related.iter().any(|rel| rel.id == candidate.id)
                })
                .take(5)
                .cloned()
                .collect();
            if !candidates.is_empty() {
                body = body.child(
                    div()
                        .text_size(px(10.))
                        .text_color(palette::text_faint())
                        .child("Link a paper from this list:"),
                );
                body = body.child(div().flex().flex_col().gap(px(4.)).children(
                    candidates.iter().map(|candidate| {
                        let entity = entity.clone();
                        let candidate_id = candidate.id.clone();
                        div()
                            .id(format!("related-link-{candidate_id}"))
                            .cursor_pointer()
                            .text_size(px(11.))
                            .text_color(palette::text_muted())
                            .truncate()
                            .child(format!("+ {}", candidate.title))
                            .on_click(move |_, _window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.change_related(candidate_id.clone(), true, cx)
                                });
                            })
                    }),
                ));
            }
        }

        body = body.child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(palette::text_faint())
                .mt(px(6.))
                .child("CITATION"),
        );

        // Style picker: the five hand-written styles in scholara-bib.
        // The chips set `citation_style`, which is what the formatted
        // text and both copy buttons below read, so they cannot drift.
        body = body.child(div().flex().flex_row().flex_wrap().gap(px(4.)).children(
            scholara_bib::Style::ALL.iter().map(|style| {
                let entity = entity.clone();
                let style = *style;
                let active = self.citation_style == style;
                div()
                    .id(SharedString::from(format!("cite-style-{}", style.as_str())))
                    .h(px(24.))
                    .px(px(8.))
                    .rounded_sm()
                    .bg(if active {
                        palette::button_hover_bg()
                    } else {
                        palette::button_bg()
                    })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(if active {
                        palette::text()
                    } else {
                        palette::text_muted()
                    })
                    .child(style.label())
                    .on_click(move |_, _window, cx| {
                        entity.update(cx, |this, cx| {
                            this.citation_style = style;
                            cx.notify();
                        });
                    })
            }),
        ));

        let in_text = scholara_bib::format_citation(item, self.citation_style);
        let bibliography_entry = scholara_bib::format_bibliography_entry(item, self.citation_style);
        body = body.child(
            div()
                .w_full()
                .p(px(8.))
                .rounded_md()
                .bg(palette::code_bg())
                .border_1()
                .border_color(palette::border())
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(palette::text())
                        .child(in_text.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(palette::text_muted())
                        .child(bibliography_entry.clone()),
                ),
        );

        // Copy buttons put the in-text citation / bibliography entry
        // for the picked style on the clipboard (cite-while-you-write
        // by paste; there is no word-processor plugin yet).
        body = body.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .justify_center()
                .gap(px(6.))
                .child(
                    Clipboard::new("copy-citation")
                        .label("Copy citation")
                        .value(in_text),
                )
                .child(
                    Clipboard::new("copy-bibliography")
                        .label("Copy bibliography")
                        .value(bibliography_entry),
                ),
        );

        body = body.child(
            div()
                .w_full()
                .p(px(8.))
                .rounded_md()
                .bg(palette::code_bg())
                .border_1()
                .border_color(palette::border())
                .text_size(px(10.))
                .text_color(palette::text_muted())
                .font_family(self.fonts.mono.clone())
                .child(citation_text(item)),
        );

        // The copy button puts the BibLaTeX entry on the clipboard.
        body = body.child(
            div().w_full().flex().justify_center().child(
                Clipboard::new("export-bibtex")
                    .label("Copy BibLaTeX")
                    .value(citation_text(item)),
            ),
        );

        body = body.child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(palette::text_faint())
                .mt(px(6.))
                .child("NOTES"),
        );

        // The notes are editable and saved through the daemon.
        let note_entity = entity.clone();
        body = body
            .child(
                div()
                    .w_full()
                    .p(px(8.))
                    .rounded_md()
                    .bg(palette::code_bg())
                    .border_1()
                    .border_color(palette::border())
                    .child(Textarea::new(&self.note_editor).h(px(72.))),
            )
            .child(
                div().w_full().flex().justify_end().child(
                    div()
                        .id("btn-save-note")
                        .h(px(26.))
                        .px(px(10.))
                        .rounded_md()
                        .bg(palette::button_bg())
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(palette::text())
                        .child("Save note")
                        .on_click(move |_, _window, cx| {
                            note_entity.update(cx, |this, cx| this.save_note(cx));
                        }),
                ),
            );

        body = body.child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(palette::text_faint())
                .mt(px(6.))
                .child("ATTACHMENTS"),
        );

        // Each attachment opens its blob in the native PDF tab.
        if self.attachments.is_empty() {
            body = body.child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child("No attachments yet"),
            );
        } else {
            body = body.child(div().flex().flex_col().gap(px(4.)).children(
                self.attachments.iter().map(|attachment| {
                    let entity = entity.clone();
                    let hash = attachment.blob_hash.clone();
                    let downloaded = attachment.downloaded;
                    let filename = if downloaded {
                        attachment.filename.clone()
                    } else {
                        format!("{} (not downloaded)", attachment.filename)
                    };
                    div()
                        .id(SharedString::from(format!("att-{}", attachment.id)))
                        .w_full()
                        .px(px(8.))
                        .py(px(4.))
                        .rounded_sm()
                        .bg(palette::code_bg())
                        .border_1()
                        .border_color(palette::border())
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(palette::text_muted())
                                .child(filename),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(palette::accent())
                                .child(if downloaded { "Open" } else { "Sync to fetch" }),
                        )
                        .on_click(move |_, _window, cx| {
                            let Some(hash) = hash.clone() else {
                                return;
                            };
                            entity.update(cx, |this, cx| {
                                let Some(store) = this.store.clone() else {
                                    return;
                                };
                                let path = store.blob_path(&hash);
                                this.open_pdf(path, cx);
                            });
                        })
                }),
            ));
        }

        let attach_entity = entity.clone();
        body = body.child(
            div().w_full().flex().justify_end().child(
                div()
                    .id("btn-attach")
                    .h(px(26.))
                    .px(px(10.))
                    .rounded_md()
                    .bg(palette::button_bg())
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(palette::text())
                    .child("+ Attach PDF")
                    .on_click(move |_, _window, cx| {
                        attach_entity.update(cx, |this, cx| {
                            this.modal = Some(Modal::AttachPdf);
                            cx.notify();
                        });
                    }),
            ),
        );

        let delete_entity = entity.clone();
        body = body.child(
            div().w_full().flex().justify_end().child(
                div()
                    .id("btn-delete")
                    .h(px(26.))
                    .px(px(10.))
                    .rounded_md()
                    .bg(palette::button_bg())
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child("Delete")
                    .on_click(move |_, _window, cx| {
                        delete_entity.update(cx, |this, cx| this.confirm_delete_selected(cx));
                    }),
            ),
        );

        body
    }
}

/// The command palette list's max height, in pixels.
///
/// `gpui-component`'s `Command::max_h` caps the scrollable list only (the
/// search input sits above it). A fixed cap that lands mid-row leaves the
/// bottom row half-clipped with no visible scrollbar, which is what the
/// old fixed 360px did once the theme commands were added: with four
/// papers the "Theme: Midnight" row was cut in half. Size the cap to the
/// rows actually present — two group headings, one separator, the list's
/// own padding, and one row per paper/command, estimated generously from
/// the component's row padding (`py_1p5` + `text_sm`) — and cap it so a
/// large library still scrolls instead of filling the window.
fn palette_list_max_h(paper_count: usize, command_count: usize) -> f32 {
    const HEADING_H: f32 = 30.;
    const SEPARATOR_H: f32 = 10.;
    const LIST_PADDING_H: f32 = 8.;
    const ROW_H: f32 = 36.;
    const MAX_H: f32 = 540.;
    let rows = (paper_count + command_count) as f32;
    (LIST_PADDING_H + 2. * HEADING_H + SEPARATOR_H + rows * ROW_H).min(MAX_H)
}

/// "Authors · 2023 · Venue, 211" — the mockup's metadata line.
fn item_meta(item: &ItemSummary) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !item.creators.is_empty() {
        parts.push(item.creators.clone());
    }
    if let Some(year) = item.year {
        parts.push(year.to_string());
    }
    if let Some(container) = &item.container_title {
        parts.push(container.clone());
    } else {
        parts.push(item.item_type.as_str());
    }
    parts.join(" · ")
}

/// The inspector's author line.
fn creator_line(item: &Item) -> String {
    if item.creators.is_empty() {
        return "Unknown author".to_string();
    }
    item.creators
        .iter()
        .map(|c| c.display())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Venue / DOI line: container · date · DOI.
fn venue_line(item: &Item) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(container) = &item.container_title {
        parts.push(container.clone());
    }
    if let Some(date) = &item.date {
        parts.push(date.clone());
    } else if let Some(year) = item.year {
        parts.push(year.to_string());
    }
    if let Some(doi) = &item.doi {
        parts.push(format!("DOI: {doi}"));
    }
    if parts.is_empty() {
        "No venue or DOI recorded".to_string()
    } else {
        parts.join(" · ")
    }
}

/// Label/value rows for the inspector DETAILS section.
fn detail_rows(item: &Item) -> Vec<(&'static str, String)> {
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    let mut push = |label: &'static str, value: &Option<String>| {
        if let Some(v) = value
            && !v.trim().is_empty()
        {
            rows.push((label, v.clone()));
        }
    };
    push("Journal", &item.container_title);
    push("Volume", &item.volume);
    push("Issue", &item.issue);
    push("Pages", &item.pages);
    push("Publisher", &item.publisher);
    push("Edition", &item.edition);
    push("ISBN", &item.isbn);
    push("ISSN", &item.issn);
    push("DOI", &item.doi);
    push("arXiv", &item.arxiv_id);
    push("PMID", &item.pmid);
    push("URL", &item.url);
    push("Date", &item.date);
    rows
}

/// One-line status for a finished magic-wand add.
fn add_outcome_message(outcome: &AddIdentifierOutcome) -> String {
    let pdf = match &outcome.pdf {
        PdfStatus::Downloaded { source, .. } => format!(" · PDF attached ({source})"),
        PdfStatus::NoOpenAccess => " · no open-access PDF found".to_string(),
        PdfStatus::Failed { .. } => " · PDF download failed — metadata saved".to_string(),
        PdfStatus::Skipped => String::new(),
    };
    if outcome.duplicate {
        format!("Already in library — \"{}\"{pdf}", outcome.title)
    } else {
        format!("Added \"{}\"{pdf}", outcome.title)
    }
}

/// The BibLaTeX entry for one paper, from the one real exporter
/// (`scholara-bib`): correct entry type per item kind, stable
/// author+year cite keys, `and`-joined authors, DOI/URL/date carried
/// through. On the (currently unreachable) export error, fall back to a
/// minimal entry so the inspector always shows something copyable.
fn citation_text(item: &Item) -> String {
    scholara_bib::export_biblatex(std::slice::from_ref(item)).unwrap_or_else(|_| {
        format!(
            "@misc{{{},\n  title = {{{}}},\n}}",
            slug(&item.title),
            item.title
        )
    })
}

/// A BibLaTeX key from a title.
fn slug(title: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// Why the list is empty.
fn empty_state_text(app: &ScholaraApp) -> String {
    if let Some(error) = &app.error {
        return format!("Could not read the library: {error}");
    }
    if app.store.is_none() {
        return format!(
            "No library at {}. Pass --db <path> to point at a library.sqlite.",
            app.db_path.display()
        );
    }
    if app.filter.query.is_some() {
        return "No papers match this search.".to_string();
    }
    "This library is empty.".to_string()
}

/// Send a paper to the daemon over IPC.
///
/// The daemon is the only writer of `library.sqlite`, so the desktop app
/// never opens the database for writing itself.
async fn upsert_item(socket: &Path, item: Item) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let mut client = scholara_ipc::Client::connect(socket)
            .await
            .map_err(|e| e.to_string())?;
        client
            .request("library.upsert", serde_json::json!({ "item": item }))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    })
}

/// Run one request against the daemon over IPC.
///
/// Every mutation the desktop app performs goes through here, so the daemon
/// stays the single writer of the library.
async fn daemon_request(
    socket: &Path,
    method: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let mut client = scholara_ipc::Client::connect(socket)
            .await
            .map_err(|e| e.to_string())?;
        client
            .request(method, params)
            .await
            .map_err(|e| e.to_string())
    })
}

/// Magic-wand add through the daemon.
async fn add_by_identifier(
    socket: &Path,
    identifier: &str,
) -> Result<AddIdentifierOutcome, String> {
    let value = daemon_request(
        socket,
        "library.add_by_identifier",
        serde_json::json!({ "identifier": identifier, "download_pdf": true }),
    )
    .await?;
    serde_json::from_value(value["outcome"].clone()).map_err(|e| e.to_string())
}

/// Dropped-PDF add through the daemon.
async fn add_pdf(socket: &Path, path: &str) -> Result<AddPdfOutcome, String> {
    let value = daemon_request(
        socket,
        "library.add_pdf",
        serde_json::json!({ "path": path }),
    )
    .await?;
    serde_json::from_value(value["outcome"].clone()).map_err(|e| e.to_string())
}

/// Star or unstar a paper.
async fn set_favorite(socket: &Path, id: &str, favorite: bool) -> Result<(), String> {
    daemon_request(
        socket,
        "library.favorite.set",
        serde_json::json!({ "id": id, "favorite": favorite }),
    )
    .await
    .map(|_| ())
}

/// Set reading status/priority through the daemon.
async fn set_reading_state(
    socket: &Path,
    id: &str,
    status: Option<&str>,
    priority: Option<i64>,
) -> Result<(), String> {
    daemon_request(
        socket,
        "library.reading.set",
        serde_json::json!({"id": id, "status": status, "priority": priority}),
    )
    .await
    .map(|_| ())
}

/// Check one paper for retraction notices through the daemon.
async fn check_retraction(
    socket: &Path,
    id: &str,
) -> Result<scholara_models::RetractionCheck, String> {
    let value = daemon_request(
        socket,
        "library.retraction.check",
        serde_json::json!({"id": id}),
    )
    .await?;
    serde_json::from_value(value["result"].clone()).map_err(|e| e.to_string())
}

/// Link/unlink related papers through the daemon.
async fn change_related(socket: &Path, id: &str, other_id: &str, link: bool) -> Result<(), String> {
    let method = if link {
        "library.related.link"
    } else {
        "library.related.unlink"
    };
    daemon_request(
        socket,
        method,
        serde_json::json!({"id": id, "other_id": other_id, "now_millis": now_millis()}),
    )
    .await
    .map(|_| ())
}

async fn add_feed(socket: &Path, name: &str, url: &str) -> Result<Feed, String> {
    let value = daemon_request(
        socket,
        "library.feeds.add",
        serde_json::json!({"name": name, "url": url, "now_millis": now_millis()}),
    )
    .await?;
    serde_json::from_value(value["feed"].clone()).map_err(|e| e.to_string())
}
async fn refresh_feed(
    socket: &Path,
    id: &str,
) -> Result<scholara_models::FeedRefreshReport, String> {
    let value = daemon_request(
        socket,
        "library.feeds.refresh",
        serde_json::json!({"id": id}),
    )
    .await?;
    serde_json::from_value(value["report"].clone()).map_err(|e| e.to_string())
}
async fn delete_feed(socket: &Path, id: &str) -> Result<(), String> {
    daemon_request(
        socket,
        "library.feeds.delete",
        serde_json::json!({"id": id}),
    )
    .await
    .map(|_| ())
}

/// Delete a paper (move it to the trash).
async fn delete_item(socket: &Path, id: &str) -> Result<(), String> {
    daemon_request(
        socket,
        "library.delete",
        serde_json::json!({ "id": id, "now_millis": now_millis() }),
    )
    .await
    .map(|_| ())
}

/// Move many papers to the trash: `(deleted, failed ids)`.
async fn delete_many_items(
    socket: &Path,
    ids: &[String],
) -> Result<(Vec<String>, Vec<String>), String> {
    let value = daemon_request(
        socket,
        "library.delete_many",
        serde_json::json!({ "ids": ids, "now_millis": now_millis() }),
    )
    .await?;
    let deleted = value["deleted"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let failed = value["failed"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    Ok((deleted, failed))
}

/// Restore a trashed paper to the library.
async fn restore_item(socket: &Path, id: &str) -> Result<(), String> {
    daemon_request(
        socket,
        "library.restore",
        serde_json::json!({ "id": id, "now_millis": now_millis() }),
    )
    .await
    .map(|_| ())
}

/// Permanently delete a trashed paper. Trash-only on the daemon side.
async fn delete_item_permanent(socket: &Path, id: &str) -> Result<(), String> {
    daemon_request(
        socket,
        "library.delete_permanent",
        serde_json::json!({ "id": id, "now_millis": now_millis() }),
    )
    .await
    .map(|_| ())
}

/// The UTC date a paper was trashed, `YYYY-MM-DD`, from its
/// `updated_at` millis. No date crate rides along for one label: the
/// civil-from-days conversion is a few lines of arithmetic.
fn trashed_date(now_millis: i64) -> String {
    let days = now_millis.div_euclid(86_400_000);
    // Howard Hinnant's civil_from_days, shifted so day 0 is 1970-01-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Create or rename a collection.
async fn upsert_collection(socket: &Path, collection: &Collection, now: i64) -> Result<(), String> {
    daemon_request(
        socket,
        "library.collections.upsert",
        serde_json::json!({ "collection": collection, "now_millis": now }),
    )
    .await
    .map(|_| ())
}

/// Cycle to the next saved-search field (the dialog's field picker).
fn next_search_field(field: SearchField) -> SearchField {
    use SearchField::*;
    match field {
        Title => Creator,
        Creator => Tag,
        Tag => Collection,
        Collection => ItemType,
        ItemType => Year,
        Year => Doi,
        Doi => Container,
        Container => Publisher,
        Publisher => Abstract,
        Abstract => Favorite,
        Favorite => Unfiled,
        Unfiled => HasPdf,
        HasPdf => ReadingStatus,
        ReadingStatus => Priority,
        Priority => Retracted,
        Retracted => Title,
    }
}

/// Cycle to the next saved-search operator.
fn next_search_operator(op: SearchOperator) -> SearchOperator {
    use SearchOperator::*;
    match op {
        Contains => Is,
        Is => IsNot,
        IsNot => StartsWith,
        StartsWith => GreaterThan,
        GreaterThan => LessThan,
        LessThan => IsEmpty,
        IsEmpty => IsNotEmpty,
        IsNotEmpty => Contains,
    }
}

/// Save a saved search through the daemon.
async fn upsert_saved_search(socket: &Path, search: &SavedSearch, now: i64) -> Result<(), String> {
    daemon_request(
        socket,
        "library.saved_searches.upsert",
        serde_json::json!({ "saved_search": search, "now_millis": now }),
    )
    .await
    .map(|_| ())
}

/// Delete a saved search through the daemon.
async fn delete_saved_search(socket: &Path, id: &str, now: i64) -> Result<(), String> {
    daemon_request(
        socket,
        "library.saved_searches.delete",
        serde_json::json!({ "id": id, "now_millis": now }),
    )
    .await
    .map(|_| ())
}

/// Rename/merge/recolour a tag through the daemon. Colour `None`
/// clears it (the dialog always sends its choice explicitly).
async fn update_tag(
    socket: &Path,
    name: &str,
    new_name: &str,
    color: Option<&str>,
    now: i64,
) -> Result<TagOutcome, String> {
    let value = daemon_request(
        socket,
        "library.tags.update",
        serde_json::json!({
            "name": name, "new_name": new_name, "color": color, "now_millis": now,
        }),
    )
    .await?;
    serde_json::from_value(value).map_err(|e| e.to_string())
}

/// Delete a tag through the daemon.
async fn delete_tag(socket: &Path, name: &str, now: i64) -> Result<TagOutcome, String> {
    let value = daemon_request(
        socket,
        "library.tags.delete",
        serde_json::json!({ "name": name, "now_millis": now }),
    )
    .await?;
    serde_json::from_value(value).map_err(|e| e.to_string())
}

/// Replace one paper's tags through the daemon; returns the updated item.
async fn set_item_tags(
    socket: &Path,
    id: &str,
    tags: Vec<String>,
    now: i64,
) -> Result<Item, String> {
    let value = daemon_request(
        socket,
        "library.item.tags.set",
        serde_json::json!({ "id": id, "tags": tags, "now_millis": now }),
    )
    .await?;
    serde_json::from_value(value["item"].clone()).map_err(|e| e.to_string())
}

/// Empty the trash through the daemon; returns papers purged.
async fn empty_trash(socket: &Path, now: i64) -> Result<usize, String> {
    let value = daemon_request(
        socket,
        "library.trash.empty",
        serde_json::json!({ "now_millis": now }),
    )
    .await?;
    Ok(value["emptied"].as_u64().unwrap_or(0) as usize)
}

/// Parse the creators textarea (`Family, Given` per line), reusing the
/// existing creator identity/role when a name is unchanged.
fn parse_creators_text(text: &str, existing: &[Creator]) -> Result<Vec<Creator>, String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (family, given) = match line.split_once(',') {
            Some((f, g)) => (f.trim().to_owned(), g.trim().to_owned()),
            None => (line.to_owned(), String::new()),
        };
        if family.is_empty() {
            return Err(format!("creator line {line:?} needs a family name"));
        }
        if let Some(found) = existing
            .iter()
            .find(|c| c.family_name == family && c.given_name == given)
        {
            out.push(found.clone());
        } else {
            out.push(Creator {
                id: ulid(),
                given_name: given,
                family_name: family,
                role: "author".into(),
            });
        }
    }
    Ok(out)
}

/// Save metadata through the daemon; returns the updated item.
async fn update_item_metadata(
    socket: &Path,
    id: &str,
    patch: &ItemMetadataPatch,
    now: i64,
) -> Result<Item, String> {
    let value = daemon_request(
        socket,
        "library.item.update",
        serde_json::json!({ "id": id, "patch": patch, "now_millis": now }),
    )
    .await?;
    serde_json::from_value(value["item"].clone()).map_err(|e| e.to_string())
}

/// Delete a collection. The papers in it stay in the library.
async fn delete_collection(socket: &Path, id: &str, now: i64) -> Result<(), String> {
    daemon_request(
        socket,
        "library.collections.delete",
        serde_json::json!({ "id": id, "now_millis": now }),
    )
    .await
    .map(|_| ())
}

/// Save the body of a note.
async fn upsert_note(
    socket: &Path,
    note_id: &str,
    item_id: &str,
    body: &str,
    now: i64,
) -> Result<(), String> {
    daemon_request(
        socket,
        "library.note.upsert",
        serde_json::json!({
            "note": {
                "id": note_id,
                "item_id": item_id,
                "body": body,
                "created_at": now,
                "updated_at": now,
            }
        }),
    )
    .await
    .map(|_| ())
}

/// Copy a PDF into the blob store and attach it to a paper.
async fn attach_pdf(socket: &Path, item_id: &str, path: &str) -> Result<Attachment, String> {
    let value = daemon_request(
        socket,
        "library.attachment.add",
        serde_json::json!({ "item_id": item_id, "path": path }),
    )
    .await?;
    serde_json::from_value(value["attachment"].clone()).map_err(|e| e.to_string())
}

/// Exchange the op log with a peer file, a shared folder or a group repo.
///
/// Returns `(applied, skipped, exported)`.
async fn run_sync(
    socket: &Path,
    path: &str,
    transport: SyncTransport,
    remote: &str,
    branch: &str,
    username: &str,
    password: &str,
) -> Result<(u64, u64, u64), String> {
    let value = daemon_request(
        socket,
        "library.sync.run",
        serde_json::json!({
            "path": path,
            "transport": transport.id(),
            "remote": remote,
            "branch": branch,
            "username": username,
            "password": password,
        }),
    )
    .await?;
    let applied = value["applied"].as_u64().unwrap_or(0);
    let skipped = value["skipped"].as_u64().unwrap_or(0);
    let exported = value["exported"].as_u64().unwrap_or(0);
    Ok((applied, skipped, exported))
}

/// Probe the WebDAV collection through the daemon (no sync).
async fn test_sync_connection(
    socket: &Path,
    url: &str,
    username: &str,
    password: &str,
) -> Result<(), String> {
    daemon_request(
        socket,
        "library.sync.test",
        serde_json::json!({
            "transport": "webdav",
            "remote": url,
            "username": username,
            "password": password,
        }),
    )
    .await?;
    Ok(())
}

/// Import a Zotero library through the daemon.
///
/// The daemon owns `library.sqlite`, so the app never opens the Zotero
/// database itself — it only names the two files.
async fn import_zotero(
    socket: &Path,
    zotero_sqlite: &str,
    zotero_storage: &str,
) -> Result<ImportReport, String> {
    let value = daemon_request(
        socket,
        "library.zotero.import",
        serde_json::json!({
            "zotero_sqlite": zotero_sqlite,
            "zotero_storage": zotero_storage,
        }),
    )
    .await?;
    serde_json::from_value(value).map_err(|e| e.to_string())
}

/// A fresh ULID for a note.
fn ulid() -> String {
    ulid::Ulid::new().to_string()
}

#[cfg(test)]
mod citation_tests {
    use super::{
        CARD_TAG_CAP, SETTINGS_PANEL_H, citation_text, hidden_tag_names, palette_list_max_h,
        settings_panel_h, tag_overflow_label, trashed_date,
    };
    use scholara_models::{Creator, ItemType};

    fn creator(family: &str, given: &str) -> Creator {
        Creator {
            id: family.to_lowercase(),
            given_name: given.to_owned(),
            family_name: family.to_owned(),
            role: "author".to_owned(),
        }
    }

    #[test]
    fn book_exports_as_book_with_and_joined_authors_and_doi() {
        let mut item =
            scholara_models::Item::new(ItemType::Book, "Structure and Interpretation", 1).unwrap();
        item.year = Some(1996);
        item.doi = Some("10.1000/sicp".into());
        item.creators.push(creator("Abelson", "Harold"));
        item.creators.push(creator("Sussman", "Gerald Jay"));

        let out = citation_text(&item);
        assert!(out.contains("@book{abelson1996structure"), "got:\n{out}");
        assert!(out.contains(" and "), "authors not `and`-joined:\n{out}");
        assert!(out.contains("10.1000/sicp"), "doi dropped:\n{out}");
        assert!(out.contains("1996"), "year dropped:\n{out}");
    }

    #[test]
    fn palette_list_fits_a_small_library_without_clipping_a_row() {
        // The smoke library: 4 papers, 4 commands + 3 theme commands.
        // The old fixed 360px cap cut the first theme row in half.
        assert!(palette_list_max_h(4, 7) > 360.);
        // Every row fits: the cap grows with the row count...
        assert!(palette_list_max_h(5, 7) > palette_list_max_h(4, 7));
        // ...but a large library scrolls instead of filling the window.
        assert_eq!(palette_list_max_h(500, 7), 540.);
    }

    #[test]
    fn tag_overflow_summarises_only_what_the_cap_hides() {
        // At or under the cap everything shows; no chip.
        assert_eq!(tag_overflow_label(0, CARD_TAG_CAP), None);
        assert_eq!(tag_overflow_label(CARD_TAG_CAP, CARD_TAG_CAP), None);
        // Past it, the chip counts exactly the hidden tags.
        assert_eq!(
            tag_overflow_label(CARD_TAG_CAP + 3, CARD_TAG_CAP).as_deref(),
            Some("+3 more")
        );
        let tags: Vec<String> = (0..8).map(|i| format!("tag{i}")).collect();
        assert_eq!(
            hidden_tag_names(&tags, CARD_TAG_CAP).as_deref(),
            Some("#tag5, #tag6, #tag7")
        );
        assert_eq!(hidden_tag_names(&tags[..CARD_TAG_CAP], CARD_TAG_CAP), None);
    }

    #[test]
    fn settings_panel_fits_the_default_window_and_shrinks_below_it() {
        // The default 1440x900 window gets the full panel, which is tall
        // enough for every section plus Close (the old 560px cap was not).
        assert_eq!(settings_panel_h(900.), SETTINGS_PANEL_H);
        // A taller window does not stretch the panel further.
        assert_eq!(settings_panel_h(1200.), SETTINGS_PANEL_H);
        // A shorter window shrinks the panel to the space under the top
        // bar and dialog padding, so the footer stays on-screen and the
        // body scrolls instead.
        assert_eq!(settings_panel_h(700.), 700. - 56. - 48.);
        assert_eq!(settings_panel_h(100.), 0.);
    }

    #[test]
    fn trashed_date_is_the_utc_calendar_date() {
        assert_eq!(trashed_date(0), "1970-01-01");
        // 2023-11-14T22:13:20Z, and the last millisecond of that day.
        assert_eq!(trashed_date(1_700_000_000_000), "2023-11-14");
        assert_eq!(trashed_date(1_700_006_399_999), "2023-11-14");
        assert_eq!(trashed_date(1_700_006_400_000), "2023-11-15");
        // A leap day.
        assert_eq!(trashed_date(1_709_164_800_000), "2024-02-29");
    }

    #[test]
    fn preprint_never_exports_as_article() {
        let mut item =
            scholara_models::Item::new(ItemType::Preprint, "Attention Is All You Need", 1).unwrap();
        item.year = Some(2017);
        item.creators.push(creator("Vaswani", "Ashish"));

        let out = citation_text(&item);
        assert!(!out.contains("@article"), "preprint mislabelled:\n{out}");
        assert!(out.contains("@misc{vaswani2017attention"), "got:\n{out}");
    }
}

/// Headless window-behaviour tests (issue #15).
///
/// These run the real root entity in gpui-pre's `TestAppContext` — a
/// `TestPlatform` window with no display server, GPU or PDFium — seeded
/// with a throwaway library of fake papers. They cover the wiring the
/// pure-helper tests cannot: the window opens and renders the library,
/// the `ctrl-k` binding reaches the palette action through the key
/// context, typing in the palette searches the whole library, and a
/// confirmation dialog opens over the workspace.
///
/// `#[gpui::test]` and `TestAppContext` exist only behind gpui-pre
/// 0.3.14's `test-support` feature, enabled as a dev-dependency of this
/// crate; the release binary does not link it.
#[cfg(test)]
mod window_tests {
    use super::*;
    use gpui::TestAppContext;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Point settings at a throwaway config dir (once per test process)
    /// with update checks off, so constructing the app neither touches
    /// the developer's real `settings.json` nor spawns the network
    /// update-check loop.
    fn isolate_settings() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let dir = std::env::temp_dir()
                .join(format!("scholara-ui-test-config-{}", std::process::id()));
            // SAFETY: set once, before any app reads settings, to the
            // same value for every test in this process.
            unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir) };
            let settings = settings::Settings {
                updates: settings::UpdateSettings {
                    check: false,
                    ..Default::default()
                },
                ..Default::default()
            };
            settings::save(&settings).expect("write isolated test settings");
        });
    }

    /// A seeded library file with fake papers, in its own temp dir.
    /// Returns the database path and the seeded item ids, in title order.
    fn seeded_library(titles: &[&str]) -> (PathBuf, Vec<String>) {
        isolate_settings();
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "scholara-ui-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create test library dir");
        let db_path = dir.join("library.sqlite");
        let mut db = scholara_db::LibraryDb::open_rw(&db_path).expect("create test library");
        let mut ids = Vec::new();
        for (i, title) in titles.iter().enumerate() {
            let mut item = Item::new(
                ItemType::Preprint,
                (*title).to_owned(),
                1_700_000_000_000 + i as i64,
            )
            .expect("fake item");
            item.year = Some(2024);
            item.tags = vec!["fake".to_owned()];
            db.insert_item(&item).expect("seed fake paper");
            ids.push(item.id);
        }
        drop(db);
        (db_path, ids)
    }

    fn test_fonts() -> AppFonts {
        AppFonts {
            ui: "DejaVu Sans".into(),
            mono: "DejaVu Sans Mono".into(),
        }
    }

    /// Force one full render pass of the test window.
    fn redraw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn window_opens_and_renders_the_seeded_library(cx: &mut TestAppContext) {
        let (db_path, _ids) = seeded_library(&["Fake Alpha Paper", "Fake Beta Paper"]);
        cx.update(gpui_component::init);
        let (app, cx) = cx.add_window_view(|window, cx| {
            ScholaraApp::new(db_path, test_fonts(), None, window, cx)
        });
        cx.run_until_parked();
        redraw(cx);

        let (titles, all_count, modal, error) = app.update(cx, |app, _cx| {
            (
                app.items
                    .iter()
                    .map(|item| item.title.clone())
                    .collect::<Vec<_>>(),
                app.counts.all,
                app.modal,
                app.error.clone(),
            )
        });
        assert_eq!(error, None);
        assert_eq!(modal, None);
        assert_eq!(all_count, 2, "sidebar count comes from the seeded store");
        assert_eq!(titles.len(), 2);
        assert!(titles.iter().any(|t| t == "Fake Alpha Paper"), "{titles:?}");
        assert!(titles.iter().any(|t| t == "Fake Beta Paper"), "{titles:?}");
    }

    #[gpui::test]
    fn ctrl_k_opens_the_palette_and_typing_searches_the_library(cx: &mut TestAppContext) {
        let (db_path, _ids) = seeded_library(&["Fake Alpha Paper", "Fake Beta Paper"]);
        cx.update(gpui_component::init);
        let (app, cx) = cx.add_window_view(|window, cx| {
            ScholaraApp::new(db_path, test_fonts(), None, window, cx)
        });
        cx.run_until_parked();
        redraw(cx);

        // Focus the global search first, as a user who clicked it would:
        // the palette binding lives in the root "Scholara" key context and
        // must still fire while an input holds focus.
        let app_for_focus = app.clone();
        cx.update(|window, cx| {
            app_for_focus.update(cx, |app, cx| {
                let focus = app.search.read_with(cx, |state, cx| state.focus_handle(cx));
                focus.focus(window, cx);
            });
        });
        cx.simulate_keystrokes("ctrl-k");
        cx.run_until_parked();
        redraw(cx);

        let modal = app.update(cx, |app, _cx| app.modal);
        assert_eq!(modal, Some(Modal::CommandPalette));

        // Typing goes to the palette's own query field; after the 120 ms
        // debounce the whole-library search answers with the Beta paper
        // only (issue #14's behaviour, through the real window).
        cx.simulate_input("beta");
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(250));
        cx.run_until_parked();
        redraw(cx);

        let (query, papers) = app.update(cx, |app, _cx| {
            (
                app.palette_query.clone(),
                app.palette_papers
                    .iter()
                    .map(|item| item.title.clone())
                    .collect::<Vec<_>>(),
            )
        });
        assert_eq!(query, "beta");
        assert_eq!(papers, vec!["Fake Beta Paper".to_owned()]);
    }

    #[gpui::test]
    fn settings_custom_theme_editor_and_backup_render(cx: &mut TestAppContext) {
        let (db_path, _ids) = seeded_library(&["Fake Alpha Paper"]);
        cx.update(gpui_component::init);
        let (app, cx) = cx.add_window_view(|window, cx| {
            ScholaraApp::new(db_path, test_fonts(), None, window, cx)
        });
        cx.run_until_parked();
        redraw(cx);

        // Open Settings and the custom-theme editor: the draft previews
        // live and every role gets a hex field and a picker.
        app.update(cx, |app, cx| {
            app.modal = Some(Modal::Settings);
            app.open_new_theme(cx);
        });
        redraw(cx);
        let (modal, draft_name, hex_fields, pickers) = app.update(cx, |app, _cx| {
            (
                app.modal,
                app.theme_draft.as_ref().map(|draft| draft.name.clone()),
                app.theme_hex_inputs.len(),
                app.theme_pickers.len(),
            )
        });
        assert_eq!(modal, Some(Modal::Settings));
        assert!(draft_name.is_some(), "editor draft is open");
        assert_eq!(hex_fields, THEME_ROLES.len());
        assert_eq!(pickers, THEME_ROLES.len());

        // Save persists to the isolated settings file and applies;
        // deleting it falls back to the built-in. Cleaned up either way
        // so other tests see the settings they expect.
        app.update(cx, |app, cx| app.save_theme_draft(cx));
        redraw(cx);
        let (active, stored) = app.update(cx, |app, _cx| {
            (
                app.active_custom_theme.clone(),
                settings::load().custom_themes.len(),
            )
        });
        assert!(active.is_some(), "saved theme is active");
        assert!(stored >= 1, "saved theme persisted");
        if let Some(name) = active {
            app.update(cx, |app, cx| app.delete_custom_theme(&name, cx));
        }
        redraw(cx);
        let active_after = app.update(cx, |app, _cx| app.active_custom_theme.clone());
        assert_eq!(active_after, None, "delete falls back to the built-in");
    }

    #[gpui::test]
    fn multi_check_delete_confirmation_lists_every_paper(cx: &mut TestAppContext) {
        let (db_path, ids) = seeded_library(&["Fake Alpha Paper", "Fake Beta Paper"]);
        cx.update(gpui_component::init);
        let (app, cx) = cx.add_window_view(|window, cx| {
            ScholaraApp::new(db_path, test_fonts(), None, window, cx)
        });
        cx.run_until_parked();
        redraw(cx);

        app.update(cx, |app, cx| {
            app.toggle_checked(ids[0].clone(), cx);
            app.deselect_all_checked(cx);
            assert!(app.checked_ids.is_empty(), "deselect all unticks");
            app.select_all_checked(cx);
            assert_eq!(app.checked_ids.len(), ids.len(), "select all ticks shown");
            for id in &ids {
                assert!(app.checked_ids.contains(id));
            }
            app.confirm_delete_checked(cx);
        });
        redraw(cx);
        let (modal, targets) =
            app.update(cx, |app, _cx| (app.modal, app.delete_many_targets.clone()));
        assert_eq!(modal, Some(Modal::DeletePaper));
        let targets = targets.expect("multi-delete targets");
        assert_eq!(targets.len(), 2);
        assert!(targets.iter().any(|(_, title)| title == "Fake Alpha Paper"));
        assert!(targets.iter().any(|(_, title)| title == "Fake Beta Paper"));
    }

    #[gpui::test]
    fn delete_confirmation_dialog_opens_over_the_workspace(cx: &mut TestAppContext) {
        let (db_path, ids) = seeded_library(&["Fake Alpha Paper"]);
        cx.update(gpui_component::init);
        let (app, cx) = cx.add_window_view(|window, cx| {
            ScholaraApp::new(db_path, test_fonts(), None, window, cx)
        });
        cx.run_until_parked();
        redraw(cx);

        // The same call the inspector's trash button makes (issue #13):
        // trashing asks first, naming the paper.
        app.update(cx, |app, cx| {
            app.confirm_delete_paper(ids[0].clone(), "Fake Alpha Paper".into(), None, cx);
        });
        redraw(cx);

        let (modal, target) = app.update(cx, |app, _cx| (app.modal, app.delete_target.clone()));
        assert_eq!(modal, Some(Modal::DeletePaper));
        assert_eq!(
            target,
            Some((ids[0].clone(), "Fake Alpha Paper".to_owned()))
        );
    }
}
