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

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    Context, Entity, FontWeight, Render, SharedString, Subscription, Task, Window, div, px,
};
use gpui_component::input::{Input, InputEvent, InputState};

use scholara_models::{Annotation, Collection, Item, ItemFilter, ItemSummary, Note, SidebarCounts};

use crate::library::LibraryStore;
use crate::palette;
use crate::pdf::PdfPane;

/// Rows fetched per keyset page. The list never loads the whole library.
const PAGE_SIZE: usize = 50;

/// Which sidebar scope is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every non-trashed item.
    All,
    /// Starred items only.
    Favorites,
    /// Items that belong to no collection.
    Unfiled,
}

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
    /// The families that are actually installed on this machine.
    fonts: AppFonts,
    /// The open PDF, if any.
    pdf: Option<Entity<PdfPane>>,
    /// The document to open at start-up (`--pdf`).
    pdf_path: Option<PathBuf>,
    /// What the centre workspace shows.
    workspace: Workspace,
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
            fonts,
            pdf: None,
            pdf_path,
            workspace: Workspace::Library,
        };

        // Typing in the global search re-filters the library list.
        let subscription = cx.subscribe(&app.search, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                let value = this
                    .search
                    .read_with(cx, |state, _| state.value().to_string());
                this.filter.query = (!value.trim().is_empty()).then(|| value.trim().to_string());
                this.reload(cx);
            }
        });

        app._search_subscription = Some(subscription);
        if let Some(path) = app.pdf_path.clone() {
            app.open_pdf(path, cx);
        }
        app.reload(cx);
        app
    }

    /// Open a PDF in the centre workspace.
    fn open_pdf(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !path.exists() {
            self.status_message = format!("No such PDF: {}", path.display());
            cx.notify();
            return;
        }
        let item_id = self.selected.as_ref().map(|item| item.id.clone());
        let shown = path.clone();
        let pane = cx.new(|cx| PdfPane::open(path, item_id, cx));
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

        let task = cx.spawn(async move |this, cx| {
            // SQLite reads must not block the UI thread.
            let result = cx
                .background_executor()
                .spawn(async move {
                    let counts = store.counts();
                    let collections = store.collections();
                    let page = store.page(None, PAGE_SIZE, &filter);
                    (counts, collections, page)
                })
                .await;

            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                let (counts, collections, page) = result;
                match (counts, collections, page) {
                    (Ok(counts), Ok(collections), Ok(page)) => {
                        this.counts = counts;
                        this.collections = collections;
                        this.items = page.items;
                        this.next_cursor = page.next_cursor;
                        this.error = None;
                    }
                    (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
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

        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { store.page(Some(&cursor), PAGE_SIZE, &filter) })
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

    /// Switch the library scope (All / Favorites / Unfiled).
    fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.scope = scope;
        self.filter.collection_id = None;
        self.filter.tag = None;
        self.filter.favorites = match scope {
            Scope::Favorites => Some(true),
            _ => None,
        };
        self.filter.unfiled = match scope {
            Scope::Unfiled => Some(true),
            _ => None,
        };
        self.reload(cx);
    }

    /// Filter by collection.
    fn set_collection(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.scope = Scope::All;
        self.filter.favorites = None;
        self.filter.unfiled = None;
        self.filter.collection_id = id;
        self.reload(cx);
    }

    /// Filter by tag.
    fn set_tag(&mut self, tag: Option<String>, cx: &mut Context<Self>) {
        self.scope = Scope::All;
        self.filter.favorites = None;
        self.filter.unfiled = None;
        self.filter.tag = tag;
        self.reload(cx);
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
                    (item, notes, annotations)
                })
                .await;

            let _ = this.update(cx, |this: &mut ScholaraApp, cx| {
                let (item, notes, annotations) = result;
                tracing::info!(item = %log_id, ok = item.is_ok(), "item loaded");
                if let Ok(item) = item {
                    this.selected = item;
                    this.notes = notes.unwrap_or_default();
                    this.annotations = annotations.unwrap_or_default();
                    cx.notify();
                }
            });
        });
        self.load_task = Some(task);
    }
}

impl Render for ScholaraApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let search = self.search.clone();

        div()
            .size_full()
            .bg(palette::app_bg())
            .text_color(palette::text())
            .font_family(self.fonts.ui.clone())
            .flex()
            .flex_col()
            .child(self.top_bar(entity.clone(), search, cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(self.sidebar(entity.clone(), cx))
                    .child(self.workspace_view(entity.clone(), cx))
                    .child(self.inspector(entity.clone(), cx)),
            )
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
        let version = env!("CARGO_PKG_VERSION");

        div()
            .h(px(56.))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .px(px(16.))
            .bg(palette::bar_bg())
            .child(
                // Brand
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(28.))
                            .rounded_md()
                            .bg(palette::accent())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(gpui::rgb(0x06121c))
                            .font_weight(FontWeight::BOLD)
                            .child("S"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::BOLD)
                                    .child("Scholara"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(palette::text_faint())
                                    .child(format!("v{version} · local-first · Rust")),
                            ),
                    ),
            )
            .child(
                // Global search
                div()
                    .flex_1()
                    .max_w(px(420.))
                    .mx(px(12.))
                    .child(Input::new(&search).h(px(32.))),
            )
            .child(
                // Actions
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        self.action_button("btn-add", "+ Add", entity.clone(), |this, cx| {
                            this.status_message =
                                "Add paper — DOI / arXiv / PDF import lands in the next milestone"
                                    .into();
                            cx.notify();
                        }),
                    )
                    .child(
                        self.action_button("btn-sync", "Sync", entity.clone(), |this, cx| {
                            this.status_message = "Sync — no remote configured".into();
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .size(px(32.))
                            .rounded_md()
                            .bg(palette::button_bg())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(palette::text_muted())
                            .text_size(px(14.))
                            .child("⚙"),
                    ),
            )
            .when(!self.status_message.is_empty(), |this| {
                this.child(
                    div()
                        .h(px(24.))
                        .w_full()
                        .px(px(16.))
                        .bg(palette::bar_bg())
                        .border_t_1()
                        .border_color(palette::border())
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .text_color(palette::text_muted())
                        .child(self.status_message.clone()),
                )
            })
    }

    /// A flat, clickable button.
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
            .bg(palette::button_bg())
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
    fn sidebar(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> impl IntoElement {
        let counts = &self.counts;
        let active_collection = self.filter.collection_id.clone();
        let active_tag = self.filter.tag.clone();

        let scope_row = |id: &str, label: &str, icon: &str, count: i64, scope: Scope| {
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
                .bg(if active {
                    palette::card_active_bg()
                } else {
                    gpui::rgba(0x00000000)
                })
                .cursor_pointer()
                .child(
                    div()
                        .w(px(16.))
                        .text_color(palette::text_muted())
                        .child(icon.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(if active {
                            palette::text()
                        } else {
                            palette::text_muted()
                        })
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(palette::text_faint())
                        .child(count.to_string()),
                )
                .on_click(move |_, _window, cx| {
                    entity.update(cx, |this, cx| this.set_scope(scope, cx));
                })
        };

        let collection_rows = self.collections.iter().map(|collection| {
            let count = counts
                .collections
                .iter()
                .find(|c| c.collection_id == collection.id)
                .map(|c| c.count)
                .unwrap_or(0);
            let entity = entity.clone();
            let id = collection.id.clone();
            let name = collection.name.clone();
            let active = active_collection.as_deref() == Some(collection.id.as_str());
            div()
                .id(format!("collection-{id}"))
                .id(format!("collection-{}", collection.id))
                .h(px(28.))
                .px(px(8.))
                .rounded_md()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .bg(if active {
                    palette::card_active_bg()
                } else {
                    gpui::rgba(0x00000000)
                })
                .cursor_pointer()
                .child(
                    div()
                        .w(px(16.))
                        .text_color(palette::text_muted())
                        .child("▸".to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(if active {
                            palette::text()
                        } else {
                            palette::text_muted()
                        })
                        .child(name.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(palette::text_faint())
                        .child(count.to_string()),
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

        let tag_rows = self.counts.tags.iter().take(24).map(|tag| {
            let entity = entity.clone();
            let name = tag.tag.clone();
            let active = active_tag.as_deref() == Some(tag.tag.as_str());
            div()
                .id(format!("tag-{name}"))
                .id(format!("tag-{}", tag.tag))
                .h(px(26.))
                .px(px(8.))
                .rounded_md()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .bg(if active {
                    palette::card_active_bg()
                } else {
                    gpui::rgba(0x00000000)
                })
                .cursor_pointer()
                .child(
                    div()
                        .w(px(16.))
                        .text_color(palette::text_muted())
                        .child("#".to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(if active {
                            palette::text()
                        } else {
                            palette::text_muted()
                        })
                        .child(name.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(palette::text_faint())
                        .child(tag.count.to_string()),
                )
                .on_click(move |_, _window, cx| {
                    entity.update(cx, |this, cx| {
                        let tag = if this.filter.tag.as_deref() == Some(name.as_str()) {
                            None
                        } else {
                            Some(name.clone())
                        };
                        this.set_tag(tag, cx);
                    });
                })
        });

        div()
            .id("sidebar-scroll")
            .w(px(248.))
            .h_full()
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
                "▤",
                counts.all,
                Scope::All,
            ))
            .child(scope_row(
                "scope-fav",
                "Favorites",
                "★",
                counts.favorites,
                Scope::Favorites,
            ))
            .child(scope_row(
                "scope-unfiled",
                "Unfiled",
                "▭",
                counts.unfiled,
                Scope::Unfiled,
            ))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(palette::text_faint())
                    .font_weight(FontWeight::BOLD)
                    .mt(px(14.))
                    .mb(px(4.))
                    .child("COLLECTIONS"),
            )
            .children(collection_rows)
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(palette::text_faint())
                    .font_weight(FontWeight::BOLD)
                    .mt(px(14.))
                    .mb(px(4.))
                    .child("TAGS"),
            )
            .children(tag_rows)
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
        div()
            .id(id.to_string())
            .h(px(22.))
            .px(px(10.))
            .rounded_sm()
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
            .child(label.into())
            .on_click(move |_, _window, cx| {
                entity.update(cx, |this, cx| action(this, cx));
            })
    }

    /// The centre pane: the library list.
    fn library(&self, entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> gpui::Div {
        let selected_id = self.selected.as_ref().map(|i| i.id.clone());
        let title = match self.scope {
            Scope::All => "Library".to_string(),
            Scope::Favorites => "Favorites".to_string(),
            Scope::Unfiled => "Unfiled".to_string(),
        };

        let cards = self.items.iter().map(|item| {
            let entity = entity.clone();
            let id = item.id.clone();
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
                        .text_size(px(13.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(palette::text())
                        .line_height(px(18.))
                        .child(item.title.clone()),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .text_size(px(11.))
                        .text_color(palette::text_muted())
                        .child(item_meta(item)),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(4.))
                        .children(item.tags.iter().take(5).map(|tag| {
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded_sm()
                                .bg(palette::tag_bg())
                                .text_size(px(10.))
                                .text_color(palette::tag_text())
                                .child(format!("#{tag}"))
                        })),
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
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child(format!("{title} · {} papers", self.counts.all)),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child("Sorted by: Year ↓"),
            );

        let mut body = div()
            .id("library-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p(px(16.))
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
                    .p(px(24.))
                    .text_size(px(12.))
                    .text_color(palette::text_faint())
                    .child(empty_state_text(self)),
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

    /// The right inspector pane.
    fn inspector(&self, _entity: Entity<ScholaraApp>, _cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.selected {
            None => div().child(
                div()
                    .p(px(16.))
                    .text_size(px(12.))
                    .text_color(palette::text_faint())
                    .child("Select a paper to see its details."),
            ),
            Some(item) => div().child(self.inspector_body(item)),
        };

        div()
            .id("inspector-scroll")
            .w(px(340.))
            .h_full()
            .bg(palette::panel_bg())
            .border_l_1()
            .border_color(palette::border())
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .p(px(16.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .mb(px(10.))
                    .child("Details"),
            )
            .child(content)
    }

    /// The body of the inspector for one selected item.
    fn inspector_body(&self, item: &Item) -> impl IntoElement {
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

        if !item.tags.is_empty() {
            body = body.child(div().flex().flex_row().flex_wrap().gap(px(6.)).children(
                item.tags.iter().map(|tag| {
                    div()
                        .px(px(7.))
                        .py(px(2.))
                        .rounded_sm()
                        .bg(palette::tag_bg())
                        .text_size(px(10.))
                        .text_color(palette::tag_text())
                        .child(format!("#{tag}"))
                }),
            ));
        }

        body = body.child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(palette::text_faint())
                .mt(px(6.))
                .child("CITATION"),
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

        body = body.child(
            div()
                .w_full()
                .h(px(28.))
                .rounded_md()
                .border_1()
                .border_color(palette::accent())
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .text_color(palette::accent())
                .child("[⌘ Export BibLaTeX]"),
        );

        body = body.child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(palette::text_faint())
                .mt(px(6.))
                .child("NOTES"),
        );

        body = body.child(
            div()
                .w_full()
                .min_h(px(72.))
                .p(px(8.))
                .rounded_md()
                .bg(palette::code_bg())
                .border_1()
                .border_color(palette::border())
                .text_size(px(10.))
                .text_color(palette::text_muted())
                .font_family(self.fonts.mono.clone())
                .child(if self.notes.is_empty() {
                    "Key findings …".to_string()
                } else {
                    self.notes
                        .iter()
                        .map(|n| n.body.clone())
                        .collect::<Vec<_>>()
                        .join("\n")
                }),
        );

        body = body.child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .text_color(palette::text_faint())
                .mt(px(6.))
                .child("ATTACHMENTS"),
        );

        body = body.child(
            div()
                .text_size(px(11.))
                .text_color(palette::text_muted())
                .child("No attachments yet — + Attach PDF"),
        );

        body
    }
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
    parts.push(item.item_type.as_str());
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

/// Venue / DOI line.
fn venue_line(item: &Item) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(date) = &item.date {
        parts.push(date.clone());
    }
    if let Some(doi) = &item.doi {
        parts.push(format!("DOI: {doi}"));
    }
    if let Some(url) = &item.url {
        parts.push(url.clone());
    }
    if parts.is_empty() {
        "No venue or DOI recorded".to_string()
    } else {
        parts.join(" · ")
    }
}

/// A readable BibLaTeX-ish citation block.
fn citation_text(item: &Item) -> String {
    let authors = creator_line(item);
    let year = item.year.map(|y| y.to_string()).unwrap_or_default();
    format!(
        "@article{{{},\n  title = {{{}}},\n  author = {{{}}},\n  year = {{{}}},\n}}",
        slug(&item.title),
        item.title,
        authors,
        year
    )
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
