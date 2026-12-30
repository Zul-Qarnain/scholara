//! The native PDF tab of the desktop app.
//!
//! A document is opened through the [`scholara_pdf::PdfBackend`] seam (PDFium
//! when the shared library is present), rasterized on a background thread and
//! shown in the centre workspace. Highlights are written back to the library
//! as `annotations` rows through `scholara-ipc` — the desktop app never opens
//! the database for writing (AGENTS.md §3.2).

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{Context, Entity, MouseButton, Render, Subscription, Task, Window, div, px};
use gpui_component::clipboard::Clipboard;
use gpui_component::input::{Input, InputEvent, InputState};
use scholara_models::Annotation;
use scholara_pdf::{
    OutlineEntry, PdfBackend, PdfError, PdfTileCache, RenderedPage, TextChar, TextLine,
};

use crate::palette;

/// Zoom levels the toolbar offers.
const ZOOM_STEPS: &[f32] = &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];

/// The index of 100% in [`ZOOM_STEPS`] (Ctrl/Cmd+0 lands here).
const ZOOM_RESET: usize = 2;

/// Colour new highlights are saved with (hex; rendered translucent).
const HIGHLIGHT_COLOR: &str = "#38bdf8";

/// Highlight colours offered in the reader toolbar.
const HIGHLIGHT_COLORS: &[&str] = &["#38bdf8", "#facc15", "#4ade80", "#f472b6", "#fb923c"];

/// One find-in-PDF match: its page and the union box of its glyphs
/// (PDF points), drawn as an overlay when that page is shown.
#[derive(Debug, Clone)]
struct FindMatch {
    page: u32,
    rect: [f32; 4],
}

/// A zoom command from the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfZoom {
    In,
    Out,
    Reset,
}

/// Map a keystroke to a zoom command: Ctrl (or Cmd, via `platform`)
/// plus `+`/`=` zooms in, `-`/`_` out, `0` resets to 100%. Plain keys
/// never zoom — they belong to text fields and the palette.
pub fn zoom_action(key: &str, control: bool, platform: bool) -> Option<PdfZoom> {
    if !control && !platform {
        return None;
    }
    match key {
        "+" | "=" | "KP_Add" => Some(PdfZoom::In),
        "-" | "_" | "KP_Subtract" => Some(PdfZoom::Out),
        "0" | ")" | "KP_0" => Some(PdfZoom::Reset),
        _ => None,
    }
}

/// A PDF open in the centre workspace.
pub struct PdfPane {
    path: PathBuf,
    /// The open document. `None` while it is loading or after a failure.
    doc: Option<Box<dyn PdfBackend>>,
    page: u32,
    page_count: usize,
    /// Index into [`ZOOM_STEPS`].
    zoom: usize,
    /// PNG of the current page on disk, ready for `img()`.
    image_path: Option<PathBuf>,
    image_size: (u32, u32),
    /// The zoom the current raster was rendered at. Highlight overlays
    /// are scaled by this, not the requested zoom: during a re-render
    /// the old image is still on screen at the old scale.
    rendered_scale: f32,
    /// Extracted text of the current page.
    page_text: String,
    /// The current page's text lines with their PDF-point bounding
    /// boxes: the clickable rows the highlights are grounded in.
    lines: Vec<TextLine>,
    /// The item this document belongs to, for the saved highlights.
    item_id: Option<String>,
    /// Highlights stored for this document (loaded on open, appended
    /// on save) — drawn as overlays and listed under the page text.
    annotations: Vec<Annotation>,
    status: String,
    error: Option<String>,
    /// 32 MB LRU of rendered pages.
    cache: PdfTileCache,
    /// The in-flight open. Dropping a `Task` cancels it, so we keep it.
    task: Option<Task<()>>,
    /// The in-flight rasterization. It is detached on purpose: a queued
    /// re-render replaces this handle from inside the running task's own
    /// callback, and dropping a task cancels it.
    render_task: Option<Task<()>>,
    /// Set when a render is requested while one is already in flight.
    pending_render: bool,
    /// Glyphs of the current page (find overlays / selection grounding).
    chars: Vec<TextChar>,
    /// Document outline (bookmarks), loaded on open.
    outline: Vec<OutlineEntry>,
    show_outline: bool,
    /// Selected extracted-line range (anchor, focus), for highlighting.
    selection: Option<(usize, usize)>,
    dragging: bool,
    /// Colour for the next highlight (one of HIGHLIGHT_COLORS).
    selected_color: &'static str,
    /// Annotation being comment-edited, if any.
    editing: Option<String>,
    /// Comment text waiting to be pushed into the input (needs Window).
    pending_comment: Option<String>,
    /// Lazily created inputs (InputState::new needs a Window, which
    /// only render has) and their Enter subscriptions.
    page_input: Option<Entity<InputState>>,
    find_input: Option<Entity<InputState>>,
    comment_input: Option<Entity<InputState>>,
    _input_subs: Vec<Subscription>,
    /// Find-in-PDF state.
    find_query: String,
    find_matches: Vec<FindMatch>,
    find_index: usize,
}

impl PdfPane {
    /// Open `path` and start rendering its first page.
    pub fn open(path: PathBuf, item_id: Option<String>, cx: &mut Context<Self>) -> Self {
        Self::open_at(path, item_id, 0, cx)
    }

    /// Open at a remembered page (clamped once the page count is known).
    pub fn open_at(
        path: PathBuf,
        item_id: Option<String>,
        start_page: u32,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut pane = Self {
            path,
            doc: None,
            page: start_page,
            page_count: 0,
            zoom: 2,
            image_path: None,
            image_size: (0, 0),
            rendered_scale: 1.0,
            page_text: String::new(),
            lines: Vec::new(),
            item_id,
            annotations: Vec::new(),
            status: "Opening document…".to_string(),
            error: None,
            cache: PdfTileCache::new(),
            task: None,
            render_task: None,
            pending_render: false,
            chars: Vec::new(),
            outline: Vec::new(),
            show_outline: false,
            selection: None,
            dragging: false,
            selected_color: HIGHLIGHT_COLOR,
            editing: None,
            pending_comment: None,
            page_input: None,
            find_input: None,
            comment_input: None,
            _input_subs: Vec::new(),
            find_query: String::new(),
            find_matches: Vec::new(),
            find_index: 0,
        };
        pane.load(cx);
        pane
    }

    /// The document's file name, for the tab label.
    pub fn title(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "document.pdf".to_string())
    }

    /// Open the document and count its pages.
    fn load(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { open_document(&path) })
                .await;

            let _ = this.update(cx, |this: &mut PdfPane, cx| {
                match result {
                    Ok((doc, pages, outline)) => {
                        this.doc = Some(doc);
                        this.page_count = pages;
                        this.outline = outline;
                        if pages > 0 && this.page as usize >= pages {
                            this.page = (pages - 1) as u32;
                        }
                        this.status = format!("{pages} page(s)");
                        this.error = None;
                        // The document is open: rasterize the first page
                        // and load the highlights already stored for it.
                        this.render_page(cx);
                        this.load_annotations(cx);
                        cx.notify();
                    }
                    Err(e) => {
                        this.error = Some(e.to_string());
                        this.status = "Could not open the document".to_string();
                        cx.notify();
                    }
                }
            });
        });
        self.task = Some(task);
    }

    /// Rasterize the current page at the current zoom.
    fn render_page(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.take() else {
            // A rasterization is already in flight: remember the request so
            // the newest page and zoom are rendered once it completes.
            self.pending_render = true;
            return;
        };
        let page = self.page;
        let scale = ZOOM_STEPS[self.zoom];
        let path = self.path.clone();
        let status = self.status.clone();
        let item = self.path.to_string_lossy().to_string();
        let scale_pct = (scale * 100.0) as u32;
        // The 32 MB LRU cache travels with the render: the rasterized page
        // stays in memory, so coming back to it does not hit PDFium again.
        let mut cache = std::mem::take(&mut self.cache);

        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    // Text is extracted whether or not rasterizing works:
                    // with the pure-Rust fallback (no PDFium, issue #18)
                    // the page is text-only, and clearing the text on a
                    // render failure would throw away the one thing the
                    // fallback provides.
                    let (text, lines, chars) = match doc.extract_text(page) {
                        Ok(extracted) => {
                            let lines = extracted
                                .lines()
                                .into_iter()
                                .filter(|l| !l.text.trim().is_empty())
                                .collect();
                            (extracted.text, lines, extracted.chars)
                        }
                        Err(_) => (String::new(), Vec::new(), Vec::new()),
                    };
                    let rendered = cache.page_tile_rendered_auto(&item, page, scale_pct, || {
                        doc.render_page(page, scale)
                    });
                    match rendered {
                        Ok(rendered) => {
                            let size = (rendered.width, rendered.height);
                            match write_page_png(&path, page, scale, rendered) {
                                Ok(file) => Ok((
                                    doc,
                                    cache,
                                    Some((file, size)),
                                    text,
                                    lines,
                                    chars,
                                    scale,
                                    None,
                                )),
                                Err(e) => Err((doc, cache, e)),
                            }
                        }
                        Err(e) => Ok((
                            doc,
                            cache,
                            None,
                            text,
                            lines,
                            chars,
                            scale,
                            Some(e.to_string()),
                        )),
                    }
                })
                .await;

            let _ = this.update(cx, |this: &mut PdfPane, cx| {
                match result {
                    Ok((doc, cache, image, text, lines, chars, rendered_scale, render_error)) => {
                        this.doc = Some(doc);
                        this.cache = cache;
                        // No image in text-only mode: the extracted text
                        // below is the page, and the error line explains
                        // why (PDFium missing) instead of hiding it.
                        this.image_path = image.as_ref().map(|(file, _)| file.clone());
                        if let Some((_, size)) = image {
                            this.image_size = size;
                        }
                        this.rendered_scale = rendered_scale;
                        this.page_text = text;
                        this.lines = lines;
                        this.chars = chars;
                        this.error = render_error;
                        this.status = status;
                        cx.notify();
                    }
                    Err((doc, cache, e)) => {
                        this.doc = Some(doc);
                        this.cache = cache;
                        // No stale lines may be saved against this page.
                        this.lines.clear();
                        this.page_text.clear();
                        this.chars.clear();
                        this.error = Some(e.to_string());
                        cx.notify();
                    }
                }
                if this.pending_render {
                    this.pending_render = false;
                    this.render_page(cx);
                }
            });
        });
        // Detach the previous handle first: a queued re-render replaces it
        // from inside the running task's own callback, and dropping a task
        // cancels it.
        if let Some(previous) = self.render_task.take() {
            previous.detach();
        }
        self.render_task = Some(task);
    }

    /// Bytes held by the page-tile cache.
    pub fn cache_used_bytes(&self) -> usize {
        self.cache.used_bytes()
    }

    /// Drop every cached page tile.
    pub fn clear_cache(&mut self, cx: &mut Context<Self>) {
        self.cache = scholara_pdf::PdfTileCache::new();
        self.status = "Page cache cleared".to_string();
        cx.notify();
    }

    /// Move to another page.
    pub fn goto_page(&mut self, page: u32, cx: &mut Context<Self>) {
        if page as usize >= self.page_count {
            return;
        }
        self.page = page;
        // Remember where reading stopped (fire-and-forget).
        if let Some(item_id) = self.item_id.clone() {
            let socket = socket_path();
            std::thread::spawn(move || {
                let _ = set_last_read_page(&socket, &item_id, page);
            });
        }
        // The previous page's lines must not be savable against the new
        // page while its re-render is in flight.
        self.lines.clear();
        self.page_text.clear();
        self.chars.clear();
        self.selection = None;
        self.render_page(cx);
    }

    /// Next page, if there is one.
    pub fn next_page(&mut self, cx: &mut Context<Self>) {
        if ((self.page + 1) as usize) < self.page_count {
            self.goto_page(self.page + 1, cx);
        }
    }

    /// Previous page, if there is one.
    pub fn prev_page(&mut self, cx: &mut Context<Self>) {
        if self.page > 0 {
            self.goto_page(self.page - 1, cx);
        }
    }

    /// Zoom in or out.
    pub fn zoom_by(&mut self, delta: i32, cx: &mut Context<Self>) {
        let next = self.zoom as i32 + delta;
        if next < 0 || next as usize >= ZOOM_STEPS.len() {
            return;
        }
        self.zoom = next as usize;
        self.render_page(cx);
    }

    /// The zoom factor currently in use.
    pub fn zoom_factor(&self) -> f32 {
        ZOOM_STEPS[self.zoom]
    }

    /// Back to 100% (Ctrl/Cmd+0).
    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        if self.zoom == ZOOM_RESET {
            return;
        }
        self.zoom = ZOOM_RESET;
        self.render_page(cx);
    }

    /// Load this document's stored highlights from the daemon.
    ///
    /// Fire-and-forget on failure: an older daemon without the list
    /// method simply leaves the pane with no overlays, and saving a new
    /// highlight still works (the overlays then show this session's).
    fn load_annotations(&mut self, cx: &mut Context<Self>) {
        let (Some(item_id), socket) = (self.item_id.clone(), socket_path()) else {
            return;
        };
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load_annotations(&socket, &item_id).await })
                .await;
            let _ = this.update(cx, |this: &mut PdfPane, cx| {
                if let Ok(anns) = result {
                    // Merge, don't replace: a highlight saved while this
                    // load was in flight must survive it.
                    let loaded: std::collections::HashSet<String> =
                        anns.iter().map(|a| a.id.clone()).collect();
                    let extras: Vec<Annotation> = this
                        .annotations
                        .iter()
                        .filter(|a| !loaded.contains(&a.id))
                        .cloned()
                        .collect();
                    let mut merged = anns;
                    merged.extend(extras);
                    merged.sort_by_key(|a| (a.page.unwrap_or(-1), a.created_at));
                    this.annotations = merged;
                    cx.notify();
                }
            });
        });
        // Detach the previous handle first: dropping a Task cancels it,
        // and this slot is shared with highlight saves.
        if let Some(previous) = self.task.take() {
            previous.detach();
        }
        self.task = Some(task);
    }

    /// Highlight the selected lines, or the first line when nothing
    /// is selected (the one-click toolbar path).
    pub fn save_highlight(&mut self, cx: &mut Context<Self>) {
        let (a, b) = self.selection.map(normalize_range).unwrap_or((0, 0));
        self.save_highlight_range(a, b, cx);
    }

    /// Highlight extracted lines `a..=b` of the current page: one
    /// annotation whose bbox holds one rect per line, in the chosen
    /// colour. Written through the daemon (single-writer rule); the
    /// annotation then syncs like any other.
    fn save_highlight_range(&mut self, a: usize, b: usize, cx: &mut Context<Self>) {
        let Some(item_id) = self.item_id.clone() else {
            self.status = "Open the PDF from a paper to save highlights".to_string();
            cx.notify();
            return;
        };
        let Some(selected) = self.lines.get(a..=b) else {
            self.status = "This page has no text to highlight".to_string();
            cx.notify();
            return;
        };
        let text: String = selected
            .iter()
            .map(|l| l.text.trim())
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(500)
            .collect();
        if text.trim().is_empty() {
            self.status = "This page has no text to highlight".to_string();
            cx.notify();
            return;
        }
        let rects: Vec<[f32; 4]> = selected
            .iter()
            .map(|l| [l.bbox.left, l.bbox.top, l.bbox.right, l.bbox.bottom])
            .collect();
        let bbox = serde_json::to_string(&rects).unwrap_or_else(|_| "[]".to_string());
        let page = self.page;
        if self
            .annotations
            .iter()
            .any(|x| x.page == Some(page as i32) && x.bbox == bbox && x.text == text)
        {
            self.status = "That passage is already highlighted".to_string();
            cx.notify();
            return;
        }
        let now = now_millis();
        let annotation = Annotation {
            id: ulid(),
            item_id,
            chunk_id: None,
            page: Some(page as i32),
            bbox,
            text,
            note: String::new(),
            color: Some(self.selected_color.to_string()),
            created_at: now,
            updated_at: now,
        };
        self.upsert_annotation(annotation, "Highlight saved", cx);
    }

    /// Save (insert or update) one annotation through the daemon and
    /// mirror it locally on success.
    fn upsert_annotation(&mut self, annotation: Annotation, verb: &str, cx: &mut Context<Self>) {
        let socket = socket_path();
        let saved = annotation.clone();
        let verb = verb.to_string();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { save_annotation(&socket, annotation).await })
                .await;
            let _ = this.update(cx, |this: &mut PdfPane, cx| {
                match result {
                    Ok(()) => {
                        if let Some(existing) =
                            this.annotations.iter_mut().find(|x| x.id == saved.id)
                        {
                            *existing = saved;
                        } else {
                            this.annotations.push(saved);
                        }
                        this.annotations
                            .sort_by_key(|x| (x.page.unwrap_or(-1), x.created_at));
                        this.status = format!("{verb} ({} total)", this.annotations.len());
                    }
                    Err(e) => this.status = format!("Could not save: {e}"),
                }
                cx.notify();
            });
        });
        if let Some(previous) = self.task.take() {
            previous.detach();
        }
        self.task = Some(task);
    }

    /// Delete one highlight through the daemon (tombstone syncs).
    fn delete_annotation(&mut self, id: String, cx: &mut Context<Self>) {
        let socket = socket_path();
        let delete_id = id.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { delete_annotation(&socket, &delete_id).await })
                .await;
            let _ = this.update(cx, |this: &mut PdfPane, cx| {
                match result {
                    Ok(()) => {
                        this.annotations.retain(|x| x.id != id);
                        if this.editing.as_deref() == Some(id.as_str()) {
                            this.editing = None;
                        }
                        this.status = "Highlight deleted".to_string();
                    }
                    Err(e) => this.status = format!("Could not delete: {e}"),
                }
                cx.notify();
            });
        });
        if let Some(previous) = self.task.take() {
            previous.detach();
        }
        self.task = Some(task);
    }

    /// Pick a highlight colour; recolours the annotation being edited.
    fn pick_color(&mut self, color: &'static str, cx: &mut Context<Self>) {
        self.selected_color = color;
        if let Some(id) = self.editing.clone()
            && let Some(mut ann) = self.annotations.iter().find(|x| x.id == id).cloned()
        {
            ann.color = Some(color.to_string());
            ann.updated_at = now_millis();
            self.upsert_annotation(ann, "Highlight recoloured", cx);
        }
        cx.notify();
    }

    /// Start editing an annotation's comment.
    fn edit_annotation(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(ann) = self.annotations.iter().find(|x| x.id == id) {
            self.pending_comment = Some(ann.note.clone());
            self.editing = Some(id);
            if let Some(page) = ann.page
                && page >= 0
                && page as u32 != self.page
            {
                self.goto_page(page as u32, cx);
            }
            cx.notify();
        }
    }

    /// Save the comment input onto the annotation being edited.
    fn save_comment(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(input)) = (self.editing.clone(), self.comment_input.clone()) else {
            return;
        };
        let note = input.read_with(cx, |state, _| state.value().to_string());
        if let Some(mut ann) = self.annotations.iter().find(|x| x.id == id).cloned() {
            ann.note = note.trim().to_string();
            ann.updated_at = now_millis();
            self.editing = None;
            self.upsert_annotation(ann, "Comment saved", cx);
        }
    }

    /// Jump to the page typed in the page input (1-based).
    fn jump_to_typed_page(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.page_input.clone() else {
            return;
        };
        let value = input.read_with(cx, |state, _| state.value().to_string());
        match parse_page_input(&value, self.page_count) {
            Some(page) => self.goto_page(page, cx),
            None => {
                self.status = format!("Type a page between 1 and {}", self.page_count.max(1));
                cx.notify();
            }
        }
    }

    /// Find the typed query across every page's extracted glyphs.
    fn run_find(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.find_input.clone() else {
            return;
        };
        let query = input
            .read_with(cx, |state, _| state.value().to_string())
            .trim()
            .to_string();
        if query.is_empty() {
            self.find_matches.clear();
            self.find_query.clear();
            cx.notify();
            return;
        }
        let Some(doc) = self.doc.take() else {
            self.status = "Still rendering — try Find again in a moment".to_string();
            cx.notify();
            return;
        };
        let pages = self.page_count;
        self.find_query = query.clone();
        self.status = format!("Searching for \u{201c}{query}\u{201d}…");
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut matches = Vec::new();
                    for page in 0..pages as u32 {
                        if let Ok(text) = doc.extract_text(page) {
                            for rect in find_in_chars(&text.chars, &query) {
                                matches.push(FindMatch { page, rect });
                            }
                        }
                        if matches.len() >= 1000 {
                            break;
                        }
                    }
                    (doc, matches)
                })
                .await;
            let _ = this.update(cx, |this: &mut PdfPane, cx| {
                let (doc, matches) = result;
                this.doc = Some(doc);
                this.find_matches = matches;
                this.find_index = 0;
                if this.find_matches.is_empty() {
                    this.status = format!("No matches for \u{201c}{}\u{201d}", this.find_query);
                    cx.notify();
                } else {
                    this.status = format!(
                        "{} match(es) for \u{201c}{}\u{201d}",
                        this.find_matches.len(),
                        this.find_query
                    );
                    let page = this.find_matches[0].page;
                    if page != this.page {
                        this.goto_page(page, cx);
                    } else {
                        cx.notify();
                    }
                }
                if this.pending_render {
                    this.pending_render = false;
                    this.render_page(cx);
                }
            });
        });
        if let Some(previous) = self.render_task.take() {
            previous.detach();
        }
        self.render_task = Some(task);
    }

    /// Step to the next/previous find match (wrapping), jumping pages.
    fn step_find(&mut self, delta: i32, cx: &mut Context<Self>) {
        if self.find_matches.is_empty() {
            return;
        }
        let len = self.find_matches.len() as i32;
        self.find_index = (self.find_index as i32 + delta).rem_euclid(len) as usize;
        let page = self.find_matches[self.find_index].page;
        self.status = format!(
            "Match {} of {} (page {})",
            self.find_index + 1,
            len,
            page + 1
        );
        if page != self.page {
            self.goto_page(page, cx);
        } else {
            cx.notify();
        }
    }

    /// Create the toolbar inputs on first render (needs a Window).
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page_input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Page"));
            self._input_subs
                .push(cx.subscribe(&input, |this, _, event, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.jump_to_typed_page(cx);
                    }
                }));
            self.page_input = Some(input);
        }
        if self.find_input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in PDF"));
            self._input_subs
                .push(cx.subscribe(&input, |this, _, event, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.run_find(cx);
                    }
                }));
            self.find_input = Some(input);
        }
        if self.comment_input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Comment…"));
            self._input_subs
                .push(cx.subscribe(&input, |this, _, event, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_comment(cx);
                    }
                }));
            self.comment_input = Some(input);
        }
        if let (Some(note), Some(input)) = (self.pending_comment.take(), self.comment_input.clone())
        {
            input.update(cx, |state, cx| state.set_value(note, window, cx));
        }
    }
}

impl Render for PdfPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        let entity = cx.entity();
        let toolbar = div()
            .h(px(36.))
            .px(px(10.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            // The toolbar is one line tall, so nothing in it may wrap.
            .overflow_hidden()
            .border_b_1()
            .border_color(palette::border())
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(palette::text_muted())
                    .child(format!(
                        "Page {} / {}",
                        self.page + 1,
                        self.page_count.max(1)
                    )),
            )
            .child(self.tool_button_el(
                crate::icons::chevron_left(14.),
                "prev-page",
                entity.clone(),
                |pane, cx| pane.prev_page(cx),
            ))
            .child(self.tool_button_el(
                crate::icons::chevron_right(14.),
                "next-page",
                entity.clone(),
                |pane, cx| pane.next_page(cx),
            ))
            .child(
                self.tool_button("−", "zoom-out", entity.clone(), |pane, cx| {
                    pane.zoom_by(-1, cx)
                }),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_faint())
                    .child(format!("{:.0}%", self.zoom_factor() * 100.0)),
            )
            .child(
                self.tool_button("+", "zoom-in", entity.clone(), |pane, cx| {
                    pane.zoom_by(1, cx)
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.))
                    .text_color(palette::text_faint())
                    // The status is the first thing to give up room.
                    .truncate()
                    .child(self.status.clone()),
            )
            .child(
                self.tool_button_el(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(crate::icons::highlighter(13.))
                        .child("Highlight"),
                    "save-highlight",
                    entity.clone(),
                    |pane, cx| pane.save_highlight(cx),
                ),
            );

        // Second row: page jump, find-in-PDF, highlight colours, outline.
        let mut toolbar2 = div()
            .h(px(36.))
            .px(px(10.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .overflow_hidden()
            .border_b_1()
            .border_color(palette::border());
        if let Some(input) = &self.page_input {
            toolbar2 = toolbar2.child(div().w(px(64.)).child(Input::new(input).h(px(26.))));
        }
        toolbar2 = toolbar2
            .child(
                self.tool_button("Go", "page-jump", entity.clone(), |pane, cx| {
                    pane.jump_to_typed_page(cx)
                }),
            )
            .child(div().w(px(6.)));
        if let Some(input) = &self.find_input {
            toolbar2 = toolbar2.child(div().w(px(170.)).child(Input::new(input).h(px(26.))));
        }
        toolbar2 = toolbar2
            .child(
                self.tool_button("Find", "find-run", entity.clone(), |pane, cx| {
                    pane.run_find(cx)
                }),
            )
            .child(
                self.tool_button("‹", "find-prev", entity.clone(), |pane, cx| {
                    pane.step_find(-1, cx)
                }),
            )
            .child(
                self.tool_button("›", "find-next", entity.clone(), |pane, cx| {
                    pane.step_find(1, cx)
                }),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(palette::text_faint())
                    .child(if self.find_matches.is_empty() {
                        String::new()
                    } else {
                        format!("{}/{}", self.find_index + 1, self.find_matches.len())
                    }),
            )
            .child(div().flex_1());
        for color in HIGHLIGHT_COLORS {
            let color = *color;
            let swatch_entity = entity.clone();
            let selected = self.selected_color == color;
            toolbar2 = toolbar2.child(
                div()
                    .id(format!("hl-color-{color}"))
                    .w(px(18.))
                    .h(px(18.))
                    .rounded_sm()
                    .bg(highlight_rgba(Some(color)))
                    .border_1()
                    .border_color(if selected {
                        palette::text()
                    } else {
                        palette::border()
                    })
                    .cursor_pointer()
                    .on_click(move |_, _window, cx| {
                        swatch_entity.update(cx, |pane, cx| pane.pick_color(color, cx));
                    }),
            );
        }
        if !self.outline.is_empty() {
            toolbar2 = toolbar2.child(self.tool_button(
                "Outline",
                "toggle-outline",
                entity.clone(),
                |pane, cx| {
                    pane.show_outline = !pane.show_outline;
                    cx.notify();
                },
            ));
        }

        // Both axes scroll: at high zoom the rasterized page is wider
        // than the pane. Children align to the start (so nothing is
        // centred into the unreachable overflow) and centre themselves
        // with auto margins when they are narrower than the pane.
        let mut body = div()
            .id("pdf-page-scroll")
            .flex_1()
            .overflow_y_scroll()
            .overflow_x_scroll()
            .p(px(16.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(10.));

        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .w_full()
                    .p(px(12.))
                    .rounded_md()
                    .bg(palette::code_bg())
                    .border_1()
                    .border_color(palette::border())
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .child(error.clone()),
            );
        }

        if self.show_outline && !self.outline.is_empty() {
            let mut panel = div()
                .w_full()
                .max_w(px(760.))
                .mx_auto()
                .p(px(10.))
                .rounded_md()
                .bg(palette::card_bg())
                .border_1()
                .border_color(palette::border())
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(palette::text_faint())
                        .child("OUTLINE"),
                );
            for (i, entry) in self.outline.iter().enumerate() {
                let entry_entity = entity.clone();
                let page = entry.page;
                panel = panel.child(
                    div()
                        .id(format!("outline-{i}"))
                        .pl(px(6. + entry.depth as f32 * 14.))
                        .py(px(2.))
                        .rounded_sm()
                        .text_size(px(11.))
                        .text_color(palette::text_muted())
                        .cursor_pointer()
                        .hover(|style| style.bg(palette::button_hover_bg()))
                        .child(match page {
                            Some(p) => format!("{}  ·  p. {}", entry.title, p + 1),
                            None => entry.title.clone(),
                        })
                        .on_click(move |_, _window, cx| {
                            if let Some(p) = page {
                                entry_entity.update(cx, |pane, cx| pane.goto_page(p, cx));
                            }
                        }),
                );
            }
            body = body.child(panel);
        }

        if let Some(image) = &self.image_path {
            // The frame is exactly the rasterized page; saved highlights
            // for this page are drawn back onto it at their stored
            // PDF-point boxes, scaled by the zoom the page was
            // rasterized at.
            let scale = self.rendered_scale;
            let mut framed = div()
                .relative()
                .w(px(self.image_size.0 as f32))
                .h(px(self.image_size.1 as f32))
                .mx_auto()
                .flex_shrink_0()
                .border_1()
                .border_color(palette::border())
                .child(gpui::img(image.clone()));
            for ann in &self.annotations {
                if ann.page != Some(self.page as i32) {
                    continue;
                }
                let color = highlight_rgba(ann.color.as_deref());
                for (x, y, w, h) in overlay_rects(&ann.bbox, scale) {
                    framed = framed.child(
                        div()
                            .absolute()
                            .left(px(x))
                            .top(px(y))
                            .w(px(w))
                            .h(px(h))
                            .bg(color)
                            .border_1()
                            .border_color(color),
                    );
                }
            }
            // Find matches on this page (orange; current match outlined).
            for (i, m) in self.find_matches.iter().enumerate() {
                if m.page != self.page {
                    continue;
                }
                let [l, t, r, b] = m.rect;
                let current = i == self.find_index;
                framed = framed.child(
                    div()
                        .absolute()
                        .left(px(l * scale))
                        .top(px(t * scale))
                        .w(px((r - l).max(1.0) * scale))
                        .h(px((b - t).max(1.0) * scale))
                        .bg(gpui::rgba(0xfb92_3c59))
                        .border_1()
                        .border_color(if current {
                            gpui::rgba(0xfb92_3cff)
                        } else {
                            gpui::rgba(0xfb92_3c59)
                        }),
                );
            }
            body = body.child(framed);
        }

        if !self.lines.is_empty() {
            // Selectable extracted text: click/drag lines (Shift-click
            // extends), then Highlight saves the range; Copy puts the
            // whole page text on the clipboard.
            let (sel_a, sel_b) = self
                .selection
                .map(normalize_range)
                .unwrap_or((usize::MAX, usize::MAX));
            let text_box = div()
                .w_full()
                .max_w(px(760.))
                .mx_auto()
                .p(px(10.))
                .rounded_md()
                .bg(palette::code_bg())
                .border_1()
                .border_color(palette::border())
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(10.))
                                .text_color(palette::text_faint())
                                .child(
                                    "PAGE TEXT — click/drag lines to select, Shift-click extends, then Highlight",
                                ),
                        )
                        .child(
                            Clipboard::new("copy-page-text")
                                .label("Copy page text")
                                .value(self.page_text.clone()),
                        ),
                );
            let mut lines_box = div()
                .text_size(px(11.))
                .text_color(palette::text_muted())
                .font_family(mono_family(cx))
                .flex()
                .flex_col();
            for (i, line) in self.lines.iter().enumerate() {
                let down_entity = entity.clone();
                let move_entity = entity.clone();
                let click_entity = entity.clone();
                let selected = i >= sel_a && i <= sel_b;
                lines_box = lines_box.child(
                    div()
                        .id(format!("pdf-line-{i}"))
                        .w_full()
                        .px(px(4.))
                        .rounded_sm()
                        .cursor_pointer()
                        .when(selected, |d| d.bg(palette::button_hover_bg()))
                        .hover(|style| style.bg(palette::button_hover_bg()))
                        .child(line.text.clone())
                        .on_mouse_down(MouseButton::Left, move |event, _window, cx| {
                            if event.modifiers.shift {
                                return;
                            }
                            down_entity.update(cx, |pane, cx| {
                                pane.selection = Some((i, i));
                                pane.dragging = true;
                                cx.notify();
                            });
                        })
                        .on_mouse_move(move |event, _window, cx| {
                            if event.pressed_button != Some(MouseButton::Left) {
                                return;
                            }
                            move_entity.update(cx, |pane, cx| {
                                if pane.dragging
                                    && let Some((anchor, focus)) = pane.selection
                                    && focus != i
                                {
                                    pane.selection = Some((anchor, i));
                                    cx.notify();
                                }
                            });
                        })
                        .on_click(move |event, _window, cx| {
                            let shift = event.modifiers().shift;
                            click_entity.update(cx, |pane, cx| {
                                pane.dragging = false;
                                if shift {
                                    let anchor = pane.selection.map(|(a, _)| a).unwrap_or(i);
                                    pane.selection = Some((anchor, i));
                                } else if let Some(range) = pane.selection {
                                    // A drag already chose a range; the
                                    // trailing click must not collapse it.
                                    let (a, b) = normalize_range(range);
                                    if !(a < b && i >= a && i <= b) {
                                        pane.selection = Some((i, i));
                                    }
                                } else {
                                    pane.selection = Some((i, i));
                                }
                                cx.notify();
                            });
                        }),
                );
            }
            body = body.child(text_box.child(lines_box));
        } else if !self.page_text.is_empty() {
            body = body.child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .p(px(10.))
                    .rounded_md()
                    .bg(palette::code_bg())
                    .border_1()
                    .border_color(palette::border())
                    .text_size(px(11.))
                    .text_color(palette::text_muted())
                    .font_family(mono_family(cx))
                    .child(self.page_text.clone()),
            );
        }

        if !self.annotations.is_empty() || self.editing.is_some() {
            let mut list = div()
                .w_full()
                .max_w(px(760.))
                .mx_auto()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(palette::text_faint())
                        .child(format!("HIGHLIGHTS ({})", self.annotations.len())),
                );
            if self.editing.is_some() {
                let mut editor = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .p(px(8.))
                    .rounded_sm()
                    .bg(palette::card_bg())
                    .border_1()
                    .border_color(palette::border());
                if let Some(input) = &self.comment_input {
                    editor = editor.child(div().flex_1().child(Input::new(input).h(px(28.))));
                }
                editor = editor
                    .child(self.tool_button(
                        "Save comment",
                        "save-comment",
                        entity.clone(),
                        |pane, cx| pane.save_comment(cx),
                    ))
                    .child(self.tool_button(
                        "Cancel",
                        "cancel-comment",
                        entity.clone(),
                        |pane, cx| {
                            pane.editing = None;
                            cx.notify();
                        },
                    ));
                list = list.child(editor);
            }
            for ann in &self.annotations {
                let page = ann.page.unwrap_or(0).max(0) as u32;
                let row_entity = entity.clone();
                let edit_entity = entity.clone();
                let delete_entity = entity.clone();
                let edit_id = ann.id.clone();
                let delete_id = ann.id.clone();
                let snippet: String = ann.text.chars().take(90).collect();
                let note = ann.note.clone();
                list = list.child(
                    div()
                        .id(format!("highlight-{}", ann.id))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded_sm()
                        .bg(palette::card_bg())
                        .cursor_pointer()
                        .hover(|style| style.bg(palette::button_hover_bg()))
                        .child(
                            div()
                                .w(px(12.))
                                .h(px(12.))
                                .flex_shrink_0()
                                .rounded_sm()
                                .bg(highlight_rgba(ann.color.as_deref())),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(10.))
                                .text_color(palette::text_faint())
                                .child(format!("p. {}", page + 1)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(palette::text_muted())
                                        .child(snippet),
                                )
                                .when(!note.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.))
                                            .text_color(palette::text_faint())
                                            .child(format!("\u{201c}{note}\u{201d}")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id(format!("hl-edit-{}", ann.id))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded_sm()
                                .text_size(px(10.))
                                .text_color(palette::accent())
                                .cursor_pointer()
                                .child("Edit")
                                .on_click(move |_, _window, cx| {
                                    cx.stop_propagation();
                                    edit_entity.update(cx, |pane, cx| {
                                        pane.edit_annotation(edit_id.clone(), cx)
                                    });
                                }),
                        )
                        .child(
                            div()
                                .id(format!("hl-delete-{}", ann.id))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded_sm()
                                .text_size(px(10.))
                                .text_color(palette::text_faint())
                                .cursor_pointer()
                                .child("Delete")
                                .on_click(move |_, _window, cx| {
                                    cx.stop_propagation();
                                    delete_entity.update(cx, |pane, cx| {
                                        pane.delete_annotation(delete_id.clone(), cx)
                                    });
                                }),
                        )
                        .on_click(move |_, _window, cx| {
                            row_entity.update(cx, |pane, cx| pane.goto_page(page, cx));
                        }),
                );
            }
            body = body.child(list);
        }

        div()
            .size_full()
            .bg(palette::app_bg())
            .flex()
            .flex_col()
            .child(toolbar)
            .child(toolbar2)
            .child(body)
    }
}

impl PdfPane {
    /// A small toolbar button.
    fn tool_button(
        &self,
        label: &str,
        id: &str,
        entity: Entity<PdfPane>,
        action: impl Fn(&mut PdfPane, &mut Context<PdfPane>) + 'static,
    ) -> impl IntoElement {
        self.tool_button_el(label.to_string(), id, entity, action)
    }

    fn tool_button_el(
        &self,
        content: impl IntoElement + 'static,
        id: &str,
        entity: Entity<PdfPane>,
        action: impl Fn(&mut PdfPane, &mut Context<PdfPane>) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id.to_string())
            .h(px(24.))
            .px(px(8.))
            .rounded_sm()
            .flex_shrink_0()
            .bg(palette::button_bg())
            .flex()
            .items_center()
            .text_size(px(11.))
            .text_color(palette::text())
            .cursor_pointer()
            .child(content)
            .on_click(move |_, _window, cx| {
                entity.update(cx, |pane, cx| action(pane, cx));
            })
    }
}

/// The monospace family in use, for the extracted text.
fn mono_family(cx: &mut Context<PdfPane>) -> gpui::SharedString {
    gpui_component::theme::Theme::global(cx)
        .mono_font_family
        .clone()
}

/// Open a document with the best available backend.
type OpenedDocument = (Box<dyn PdfBackend>, usize, Vec<OutlineEntry>);

fn open_document(path: &Path) -> Result<OpenedDocument, PdfError> {
    // PDFium when its shared library loads; otherwise the pure-Rust
    // text-only fallback (issue #18), so the reader still opens the
    // document — page count, text, find — and says rendering needs
    // PDFium instead of refusing to open the file at all.
    let doc = scholara_pdf::open_best(path)?;
    let pages = doc.page_count();
    let outline = doc.outline();
    Ok((doc, pages, outline))
}

/// Parse a typed 1-based page number; `None` outside 1..=count.
fn parse_page_input(value: &str, page_count: usize) -> Option<u32> {
    let n: u32 = value.trim().parse().ok()?;
    if n >= 1 && (n as usize) <= page_count {
        Some(n - 1)
    } else {
        None
    }
}

/// Order a selection (anchor, focus) as (first, last).
fn normalize_range(range: (usize, usize)) -> (usize, usize) {
    if range.0 <= range.1 {
        range
    } else {
        (range.1, range.0)
    }
}

/// Every case-insensitive occurrence of `query` in a page's glyphs,
/// as the union box of the matched glyphs (PDF points).
fn find_in_chars(chars: &[TextChar], query: &str) -> Vec<[f32; 4]> {
    let pat: Vec<char> = query.chars().collect();
    if pat.is_empty() || pat.len() > chars.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + pat.len() <= chars.len() {
        if chars[i..i + pat.len()]
            .iter()
            .zip(pat.iter())
            .all(|(c, p)| c.ch.to_lowercase().eq(p.to_lowercase()))
        {
            let mut rect = [
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            ];
            for c in &chars[i..i + pat.len()] {
                rect[0] = rect[0].min(c.bbox.left);
                rect[1] = rect[1].min(c.bbox.top);
                rect[2] = rect[2].max(c.bbox.right);
                rect[3] = rect[3].max(c.bbox.bottom);
            }
            out.push(rect);
            i += pat.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Every stored highlight box scaled into display pixels.
fn overlay_rects(bbox: &str, scale: f32) -> Vec<(f32, f32, f32, f32)> {
    let Ok(rects) = serde_json::from_str::<Vec<[f32; 4]>>(bbox) else {
        return Vec::new();
    };
    if scale <= 0.0 {
        return Vec::new();
    }
    rects
        .into_iter()
        .filter(|[l, t, r, b]| r > l && b > t)
        .map(|[l, t, r, b]| (l * scale, t * scale, (r - l) * scale, (b - t) * scale))
        .collect()
}

/// A stored `#rrggbb` highlight colour at ~35% opacity, for drawing the
/// overlay. Anything unparseable falls back to the default sky.
fn highlight_rgba(color: Option<&str>) -> gpui::Rgba {
    let hex = color.unwrap_or(HIGHLIGHT_COLOR).trim_start_matches('#');
    match parse_hex6(hex) {
        Some((r, g, b)) => gpui::rgba((r << 24) | (g << 16) | (b << 8) | 0x59),
        None => gpui::rgba(0x38bd_f859),
    }
}

/// Parse a `#rrggbb` colour body into its bytes. Byte-sliced (with a
/// UTF-8 check), so a stored non-ASCII colour can never panic a slice
/// index the way `&hex[0..2]` on `str` could.
fn parse_hex6(hex: &str) -> Option<(u32, u32, u32)> {
    let bytes = hex.as_bytes();
    if bytes.len() != 6 {
        return None;
    }
    let byte = |s: &[u8]| u32::from_str_radix(core::str::from_utf8(s).ok()?, 16).ok();
    Some((
        byte(&bytes[0..2])?,
        byte(&bytes[2..4])?,
        byte(&bytes[4..6])?,
    ))
}

/// Write the rendered page to a PNG file the UI can display.
fn write_page_png(
    path: &Path,
    page: u32,
    scale: f32,
    rendered: RenderedPage,
) -> Result<PathBuf, PdfError> {
    let size = (rendered.width, rendered.height);
    let actual = rendered.rgba.len();
    let image = image::RgbaImage::from_raw(size.0, size.1, rendered.rgba).ok_or_else(|| {
        PdfError::InvalidBitmap {
            expected: RenderedPage::expected_len(size.0, size.1).unwrap_or(0),
            actual,
        }
    })?;

    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document".to_string());
    let out = std::env::temp_dir().join(format!(
        "scholara-pdf-{stem}-{page}-{}.png",
        (scale * 100.0) as u32
    ));
    image
        .save(&out)
        .map_err(|e| PdfError::Backend(format!("could not write the page image: {e}")))?;
    Ok(out)
}

/// Send an annotation to the daemon.
async fn save_annotation(socket: &Path, annotation: Annotation) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let mut client = scholara_ipc::Client::connect(socket)
            .await
            .map_err(|e| e.to_string())?;
        client
            .request(
                "library.annotation.upsert",
                serde_json::json!({
                    "annotation": annotation,
                    "now_millis": now_millis(),
                }),
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    })
}

/// Delete an annotation through the daemon.
async fn delete_annotation(socket: &Path, id: &str) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let mut client = scholara_ipc::Client::connect(socket)
            .await
            .map_err(|e| e.to_string())?;
        client
            .request("library.annotation.delete", serde_json::json!({ "id": id }))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    })
}

/// Tell the daemon the last-read page (blocking; call off the UI thread).
fn set_last_read_page(socket: &Path, item_id: &str, page: u32) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let mut client = scholara_ipc::Client::connect(socket)
            .await
            .map_err(|e| e.to_string())?;
        client
            .request(
                "library.reading.set_page",
                serde_json::json!({ "id": item_id, "page": page }),
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    })
}

/// Load an item's stored annotations from the daemon.
async fn load_annotations(socket: &Path, item_id: &str) -> Result<Vec<Annotation>, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let mut client = scholara_ipc::Client::connect(socket)
            .await
            .map_err(|e| e.to_string())?;
        let v = client
            .request(
                "library.annotations.list",
                serde_json::json!({ "id": item_id }),
            )
            .await
            .map_err(|e| e.to_string())?;
        serde_json::from_value(v["annotations"].clone()).map_err(|e| e.to_string())
    })
}

/// The daemon socket, following the CLI convention.
///
/// The desktop binary uses the same path to find (and to start) the daemon.
pub fn socket_path() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("scholara.sock");
    }
    let user = std::env::var("USER").unwrap_or_else(|_| "0".into());
    PathBuf::from(format!("/tmp/scholara-{user}.sock"))
}

/// Unix millis.
pub(crate) fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

/// A fresh ULID for an annotation.
fn ulid() -> String {
    ulid::Ulid::new().to_string()
}

#[cfg(test)]
mod tests {
    use super::{
        PdfZoom, find_in_chars, highlight_rgba, normalize_range, overlay_rects, parse_page_input,
        zoom_action,
    };
    use scholara_pdf::{BBox, TextChar};

    #[test]
    fn zoom_keys_need_a_modifier() {
        assert_eq!(zoom_action("=", true, false), Some(PdfZoom::In));
        assert_eq!(zoom_action("+", true, false), Some(PdfZoom::In));
        assert_eq!(zoom_action("+", false, true), Some(PdfZoom::In));
        assert_eq!(zoom_action("-", true, false), Some(PdfZoom::Out));
        assert_eq!(zoom_action("_", false, true), Some(PdfZoom::Out));
        assert_eq!(zoom_action("0", true, false), Some(PdfZoom::Reset));
        // Shift+0 is ")" on US layouts; numpad keys report KP_ names.
        assert_eq!(zoom_action(")", true, false), Some(PdfZoom::Reset));
        assert_eq!(zoom_action("KP_Add", true, false), Some(PdfZoom::In));
        assert_eq!(zoom_action("KP_Subtract", true, false), Some(PdfZoom::Out));
        assert_eq!(zoom_action("KP_0", false, true), Some(PdfZoom::Reset));
        // Plain keys belong to text fields and the palette.
        assert_eq!(zoom_action("+", false, false), None);
        assert_eq!(zoom_action("-", false, false), None);
        assert_eq!(zoom_action("0", false, false), None);
        assert_eq!(zoom_action("x", true, false), None);
    }

    #[test]
    fn page_jump_input_is_one_based_and_bounded() {
        assert_eq!(parse_page_input("1", 10), Some(0));
        assert_eq!(parse_page_input(" 10 ", 10), Some(9));
        assert_eq!(parse_page_input("0", 10), None);
        assert_eq!(parse_page_input("11", 10), None);
        assert_eq!(parse_page_input("abc", 10), None);
        assert_eq!(parse_page_input("", 10), None);
    }

    #[test]
    fn multi_line_highlight_draws_every_rect() {
        assert_eq!(
            overlay_rects("[[0,0,10,5],[0,10,8,15]]", 2.0),
            vec![(0.0, 0.0, 20.0, 10.0), (0.0, 20.0, 16.0, 10.0)]
        );
        assert!(overlay_rects("[]", 1.0).is_empty());
        assert_eq!(normalize_range((5, 2)), (2, 5));
        assert_eq!(normalize_range((2, 5)), (2, 5));
    }

    #[test]
    fn find_in_chars_grounds_matches_in_glyph_boxes() {
        let chars: Vec<TextChar> = "a Cat cat"
            .chars()
            .enumerate()
            .map(|(i, ch)| TextChar {
                ch,
                bbox: BBox {
                    left: i as f32 * 5.0,
                    top: 0.0,
                    right: i as f32 * 5.0 + 5.0,
                    bottom: 10.0,
                },
            })
            .collect();
        let hits = find_in_chars(&chars, "cat");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0], [10.0, 0.0, 25.0, 10.0]);
        assert!(find_in_chars(&chars, "").is_empty());
    }

    #[test]
    fn highlight_colour_parses_hex_with_alpha() {
        // #38bdf8 at ~35% opacity: RRGGBBAA packing.
        assert_eq!(highlight_rgba(Some("#38bdf8")), gpui::rgba(0x38bd_f859));
        assert_eq!(highlight_rgba(Some("#ff0000")), gpui::rgba(0xff00_0059));
        // Unparseable and missing colours fall back to the default sky.
        assert_eq!(highlight_rgba(Some("banana")), gpui::rgba(0x38bd_f859));
        assert_eq!(highlight_rgba(None), gpui::rgba(0x38bd_f859));
    }
}
