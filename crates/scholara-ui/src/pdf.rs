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
use scholara_pdf::{PdfBackend, PdfError, PdfTileCache, RenderedPage};

use crate::palette;

/// Zoom levels the toolbar offers.
const ZOOM_STEPS: &[f32] = &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];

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
    /// Extracted text of the current page.
    page_text: String,
    /// The item this document belongs to, for the saved highlights.
    item_id: Option<String>,
    /// How many highlights are stored for this document.
    highlights: usize,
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
        let mut pane = Self {
            path,
            doc: None,
            page: 0,
            page_count: 0,
            zoom: 2,
            image_path: None,
            image_size: (0, 0),
            page_text: String::new(),
            item_id,
            highlights: 0,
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
                        this.status = format!("{pages} page(s)");
                        this.error = None;
                        // The document is open: rasterize the first page.
                        this.render_page(cx);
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
                    let text = doc.extract_text(page).map(|t| t.text).unwrap_or_default();
                    Ok((doc, cache, file, size, text))
                })
                .await;

            let _ = this.update(cx, |this: &mut PdfPane, cx| {
                match result {
                    Ok((doc, cache, file, size, text)) => {
                        this.doc = Some(doc);
                        this.cache = cache;
                        this.image_path = Some(file);
                        this.image_size = size;
                        this.page_text = text;
                        this.error = None;
                        this.status = status;
                        cx.notify();
                    }
                    Err((doc, cache, e)) => {
                        this.doc = Some(doc);
                        this.cache = cache;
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

    /// Save the first paragraph of the current page as a highlight.
    ///
    /// The annotation is written through the daemon: the desktop app never
    /// opens `library.sqlite` for writing.
    pub fn save_highlight(&mut self, cx: &mut Context<Self>) {
        let Some(item_id) = self.item_id.clone() else {
            self.status = "Open the PDF from a paper to save highlights".to_string();
            cx.notify();
            return;
        };
        let text = highlight_text(&self.page_text);
        if text.is_empty() {
            self.status = "This page has no text to highlight".to_string();
            cx.notify();
            return;
        }

        let page = self.page;
        let socket = socket_path();
        let now = now_millis();
        let annotation = Annotation {
            id: ulid(),
            item_id: item_id.clone(),
            chunk_id: None,
            page: Some(page as i32),
            bbox: "[]".to_string(),
            text: text.clone(),
            note: String::new(),
            color: Some("#38bdf8".to_string()),
            created_at: now,
            updated_at: now,
        };

        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { save_annotation(&socket, annotation).await })
                .await;

            let _ = this.update(cx, |this: &mut PdfPane, cx| {
                match result {
                    Ok(()) => {
                        this.highlights += 1;
                        this.status = format!("Highlight saved ({} total)", this.highlights);
                    }
                    Err(e) => this.status = format!("Could not save the highlight: {e}"),
                }
                cx.notify();
            });
        });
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

        let mut body = div()
            .id("pdf-page-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p(px(16.))
            .flex()
            .flex_col()
            .items_center()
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
            body = body.child(
                div()
                    .w(px(self.image_size.0 as f32))
                    .h(px(self.image_size.1 as f32))
                    .border_1()
                    .border_color(palette::border())
                    .child(gpui::img(image.clone())),
            );
        }

        if !self.page_text.is_empty() {
            body = body.child(
                div()
                    .w_full()
                    .max_w(px(760.))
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

/// The first paragraph of the page text, used as the highlight body.
fn highlight_text(page_text: &str) -> String {
    let trimmed = page_text.trim();
    match trimmed.split("\n\n").next() {
        Some(first) => first.trim().chars().take(280).collect(),
        None => String::new(),
    }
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
