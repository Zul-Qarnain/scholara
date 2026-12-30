//! The native PDF tab of the desktop app.
//!
//! A document is opened through the [`scholara_pdf::PdfBackend`] seam (PDFium
//! when the shared library is present), rasterized on a background thread and
//! shown in the centre workspace. Highlights are written back to the library
//! as `annotations` rows through `scholara-ipc` — the desktop app never opens
//! the database for writing (AGENTS.md §3.2).

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{Context, Entity, Render, Task, Window, div, px};
use scholara_models::Annotation;
use scholara_pdf::{PdfBackend, PdfError, PdfTileCache, RenderedPage, TextLine};

use crate::palette;

/// Zoom levels the toolbar offers.
const ZOOM_STEPS: &[f32] = &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];

/// The index of 100% in [`ZOOM_STEPS`] (Ctrl/Cmd+0 lands here).
const ZOOM_RESET: usize = 2;

/// Colour new highlights are saved with (hex; rendered translucent).
const HIGHLIGHT_COLOR: &str = "#38bdf8";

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
                    Ok((doc, pages)) => {
                        this.doc = Some(doc);
                        this.page_count = pages;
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
                    let rendered =
                        match cache.page_tile_rendered_auto(&item, page, scale_pct, || {
                            doc.render_page(page, scale)
                        }) {
                            Ok(rendered) => rendered,
                            Err(e) => return Err((doc, cache, e)),
                        };
                    let size = (rendered.width, rendered.height);
                    let file = match write_page_png(&path, page, scale, rendered) {
                        Ok(file) => file,
                        Err(e) => return Err((doc, cache, e)),
                    };
                    let (text, lines) = match doc.extract_text(page) {
                        Ok(extracted) => {
                            let lines = extracted
                                .lines()
                                .into_iter()
                                .filter(|l| !l.text.trim().is_empty())
                                .collect();
                            (extracted.text, lines)
                        }
                        Err(_) => (String::new(), Vec::new()),
                    };
                    Ok((doc, cache, file, size, text, lines, scale))
                })
                .await;

            let _ = this.update(cx, |this: &mut PdfPane, cx| {
                match result {
                    Ok((doc, cache, file, size, text, lines, rendered_scale)) => {
                        this.doc = Some(doc);
                        this.cache = cache;
                        this.image_path = Some(file);
                        this.image_size = size;
                        this.rendered_scale = rendered_scale;
                        this.page_text = text;
                        this.lines = lines;
                        this.error = None;
                        this.status = status;
                        cx.notify();
                    }
                    Err((doc, cache, e)) => {
                        this.doc = Some(doc);
                        this.cache = cache;
                        // No stale lines may be saved against this page.
                        this.lines.clear();
                        this.page_text.clear();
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

    /// Highlight the first text line of the current page.
    ///
    /// The extracted-text rows are clickable for the same thing on any
    /// line; this toolbar button keeps the one-click path.
    pub fn save_highlight(&mut self, cx: &mut Context<Self>) {
        self.save_highlight_line(0, cx);
    }

    /// Highlight the `idx`-th extracted line of the current page.
    ///
    /// The annotation carries that line's own text and its bounding box
    /// in PDF points, and is drawn back onto the page as an overlay.
    /// Written through the daemon: the desktop app never opens
    /// `library.sqlite` for writing.
    fn save_highlight_line(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(item_id) = self.item_id.clone() else {
            self.status = "Open the PDF from a paper to save highlights".to_string();
            cx.notify();
            return;
        };
        let Some(line) = self.lines.get(idx) else {
            self.status = "This page has no text to highlight".to_string();
            cx.notify();
            return;
        };
        let text: String = line.text.trim().chars().take(280).collect();
        if text.is_empty() {
            self.status = "This page has no text to highlight".to_string();
            cx.notify();
            return;
        }
        let bbox = serde_json::to_string(&vec![[
            line.bbox.left,
            line.bbox.top,
            line.bbox.right,
            line.bbox.bottom,
        ]])
        .unwrap_or_else(|_| "[]".to_string());

        let page = self.page;
        if self
            .annotations
            .iter()
            .any(|a| a.page == Some(page as i32) && a.bbox == bbox && a.text == text)
        {
            self.status = "That line is already highlighted".to_string();
            cx.notify();
            return;
        }
        let socket = socket_path();
        let now = now_millis();
        let annotation = Annotation {
            id: ulid(),
            item_id: item_id.clone(),
            chunk_id: None,
            page: Some(page as i32),
            bbox,
            text: text.clone(),
            note: String::new(),
            color: Some(HIGHLIGHT_COLOR.to_string()),
            created_at: now,
            updated_at: now,
        };
        let saved = annotation.clone();

        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { save_annotation(&socket, annotation).await })
                .await;

            let _ = this.update(cx, |this: &mut PdfPane, cx| {
                match result {
                    Ok(()) => {
                        this.annotations.push(saved);
                        this.annotations
                            .sort_by_key(|a| (a.page.unwrap_or(-1), a.created_at));
                        this.status = format!("Highlight saved ({} total)", this.annotations.len());
                    }
                    Err(e) => this.status = format!("Could not save the highlight: {e}"),
                }
                cx.notify();
            });
        });
        // Detach the previous handle first: dropping a Task cancels it,
        // and a rapid second click must not cancel the first save.
        if let Some(previous) = self.task.take() {
            previous.detach();
        }
        self.task = Some(task);
    }
}

impl Render for PdfPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                let Some((x, y, w, h)) = overlay_rect(&ann.bbox, scale) else {
                    continue;
                };
                let color = highlight_rgba(ann.color.as_deref());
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
            body = body.child(framed);
        }

        if !self.lines.is_empty() {
            // One clickable row per extracted line: clicking a line saves
            // it as a highlight grounded in that line's own box.
            let mut text_box = div()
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
                .flex()
                .flex_col();
            for (i, line) in self.lines.iter().enumerate() {
                let line_entity = entity.clone();
                text_box = text_box.child(
                    div()
                        .id(format!("pdf-line-{i}"))
                        .w_full()
                        .px(px(4.))
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|style| style.bg(palette::button_hover_bg()))
                        .child(line.text.clone())
                        .on_click(move |_, _window, cx| {
                            line_entity.update(cx, |pane, cx| pane.save_highlight_line(i, cx));
                        }),
                );
            }
            body = body.child(text_box);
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

        if !self.annotations.is_empty() {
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
            for ann in &self.annotations {
                let page = ann.page.unwrap_or(0).max(0) as u32;
                let row_entity = entity.clone();
                let snippet: String = ann.text.chars().take(90).collect();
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
                                .flex_shrink_0()
                                .text_size(px(10.))
                                .text_color(palette::text_faint())
                                .child(format!("p. {}", page + 1)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(11.))
                                .text_color(palette::text_muted())
                                .child(snippet),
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
fn open_document(path: &Path) -> Result<(Box<dyn PdfBackend>, usize), PdfError> {
    // `scholara-pdf` is compiled with its `pdfium` feature, so the native
    // backend is always available here; it still needs the PDFium shared
    // library at RUN time.
    match scholara_pdf::pdfium_backend::PdfiumBackend::open(path) {
        Ok(doc) => {
            let pages = doc.page_count();
            Ok((Box::new(doc), pages))
        }
        Err(e) => Err(PdfError::BackendUnavailable(format!(
            "{e} (install the PDFium shared library, e.g. libpdfium.so on LD_LIBRARY_PATH)"
        ))),
    }
}

/// One stored highlight box (`[[left, top, right, bottom]]` in PDF
/// points) scaled into display pixels at the page's raster zoom.
/// `None` for an unparseable or empty box (older rows saved `"[]"`).
fn overlay_rect(bbox: &str, scale: f32) -> Option<(f32, f32, f32, f32)> {
    let rects: Vec<[f32; 4]> = serde_json::from_str(bbox).ok()?;
    let [left, top, right, bottom] = *rects.first()?;
    if scale <= 0.0 || right <= left || bottom <= top {
        return None;
    }
    Some((
        left * scale,
        top * scale,
        (right - left) * scale,
        (bottom - top) * scale,
    ))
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
    use super::{PdfZoom, highlight_rgba, overlay_rect, zoom_action};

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
    fn overlay_rect_scales_pdf_points_to_display_pixels() {
        assert_eq!(
            overlay_rect("[[10,20,110,60]]", 2.0),
            Some((20.0, 40.0, 200.0, 80.0))
        );
        assert_eq!(
            overlay_rect("[[10,20,110,60]]", 0.5),
            Some((5.0, 10.0, 50.0, 20.0))
        );
        // Legacy rows saved an empty box; inverted/zero boxes draw nothing.
        assert_eq!(overlay_rect("[]", 1.0), None);
        assert_eq!(overlay_rect("not json", 1.0), None);
        assert_eq!(overlay_rect("[[10,20,10,60]]", 1.0), None);
        assert_eq!(overlay_rect("[[10,20,110,60]]", 0.0), None);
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
