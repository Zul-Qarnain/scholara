//! PDF rendering seam for the native reader (AGENTS.md §4, Step 4).
//!
//! This crate is the *only* place where Scholara talks to a PDF rasterizer.
//! The GPU reader in `scholara-ui` depends on the [`PdfBackend`] trait, not on
//! a concrete renderer, so the reader can be unit-tested on machines without
//! any native PDF library installed.
//!
//! # Backends
//!
//! * **Native path — [`PdfiumBackend`]** (feature `pdfium`, enabled by
//!   default). Rasterizes and extracts text through `pdfium-render`. The
//!   PDFium *shared library* is required at **run time only**; compiling this
//!   crate never needs it. Build with `--no-default-features` to drop the
//!   native path entirely.
//! * **Fallback path — [`pure::PureRustBackend`]** (issue #18). A
//!   dependency-light pure-Rust extractor (only `flate2`, already in the
//!   workspace tree) that provides page count and text when the PDFium
//!   shared library is missing, so indexing, identification and the
//!   reader's text view keep working. It cannot rasterize:
//!   `render_page` returns [`PdfError::BackendUnavailable`], and
//!   [`PdfBackend::text_only`] says so up front. [`open_best`] picks
//!   PDFium when it loads and this backend when it does not
//!   (`SCHOLARA_PDF_BACKEND=pure|pdfium` forces one side, for tests and
//!   support). A full pure-Rust *rasterizer* remains future work, scoped
//!   in `docs/FEATURE_GAP.md`.
//! * **Test path — [`fake::FakeBackend`]**. A deterministic in-memory backend
//!   that implements the very same trait without linking PDFium. Every unit
//!   test in this crate runs against it, so `cargo test -p scholara-pdf` works
//!   on a machine with no PDFium at all.
//!
//! # Coordinates
//!
//! Text bounding boxes are expressed in **PDF points** (1/72 inch) with the
//! origin at the **top-left** corner of the page and `y` growing downwards —
//! i.e. screen-style coordinates, so the GPU reader can map a hit-test
//! straight onto pixels. The native backend converts PDFium's bottom-left
//! origin into this convention.
//!
//! # Memory
//!
//! Rendered pages are RGBA8 buffers. They are cached through
//! [`PdfTileCache`], a 32 MB LRU tile cache (AGENTS.md §3.4 RAM discipline).
//! The LRU itself lives in `scholara-ai` ([`scholara_ai::TileCache`]) and is
//! re-used here rather than duplicated; inactive PDF tabs must hold 0 MB of
//! bitmaps, so callers drop their [`PdfTileCache`] when a tab is closed.

use std::path::Path;

use thiserror::Error;

pub use scholara_ai::{TileCache, TileKey};

pub mod pure;
pub use pure::PureRustBackend;

/// Byte budget for the LRU page-tile cache (32 MB, AGENTS.md §3.4).
pub const TILE_CACHE_CAP_BYTES: usize = 32 * 1024 * 1024;

/// Everything that can go wrong while loading, rendering or reading a PDF.
#[derive(Debug, Error)]
pub enum PdfError {
    /// The PDF file could not be read.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// The backend is not usable on this machine (e.g. no PDFium shared library).
    #[error("pdf backend unavailable: {0}")]
    BackendUnavailable(String),
    /// The backend failed while rendering or extracting text.
    #[error("pdf backend failure: {0}")]
    Backend(String),
    /// The requested page does not exist.
    #[error("page {page} is out of range (document has {page_count} page(s))")]
    PageOutOfRange {
        /// The requested (0-based) page index.
        page: u32,
        /// Number of pages in the document.
        page_count: usize,
    },
    /// The requested render scale is not usable.
    #[error("invalid render scale {0} (must be finite and > 0)")]
    InvalidScale(f32),
    /// A rendered buffer did not match its announced pixel dimensions.
    #[error("invalid bitmap: expected {expected} bytes, got {actual}")]
    InvalidBitmap {
        /// Expected buffer length in bytes.
        expected: usize,
        /// Actual buffer length in bytes.
        actual: usize,
    },
}

/// An axis-aligned rectangle in PDF points, origin top-left, `y` downwards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BBox {
    /// Left edge.
    pub left: f32,
    /// Top edge.
    pub top: f32,
    /// Right edge.
    pub right: f32,
    /// Bottom edge.
    pub bottom: f32,
}

impl BBox {
    /// Width in points (never negative).
    #[must_use]
    pub fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    /// Height in points (never negative).
    #[must_use]
    pub fn height(&self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    /// Is the point (in the same coordinate space) inside the box?
    #[must_use]
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

/// One glyph of a page, with the box it occupies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextChar {
    /// The character itself.
    pub ch: char,
    /// Where the character sits on the page.
    pub bbox: BBox,
}

/// A visual line of text (a run of glyphs sharing a baseline).
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    /// The line's text.
    pub text: String,
    /// Bounding box covering the whole line.
    pub bbox: BBox,
}

impl TextLine {
    fn from_chars(chars: &[TextChar]) -> Self {
        let mut left = f32::INFINITY;
        let mut top = f32::INFINITY;
        let mut right = f32::NEG_INFINITY;
        let mut bottom = f32::NEG_INFINITY;
        let mut text = String::with_capacity(chars.len());
        for c in chars {
            left = left.min(c.bbox.left);
            top = top.min(c.bbox.top);
            right = right.max(c.bbox.right);
            bottom = bottom.max(c.bbox.bottom);
            text.push(c.ch);
        }
        Self {
            text,
            bbox: BBox {
                left,
                top,
                right,
                bottom,
            },
        }
    }
}

/// The text of a single page plus the position of every glyph.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageText {
    /// The page text, in reading order.
    pub text: String,
    /// One entry per glyph, in reading order.
    pub chars: Vec<TextChar>,
}

/// Vertical tolerance (in points) used when grouping glyphs into lines.
const LINE_TOLERANCE: f32 = 3.0;

impl PageText {
    /// Build a page text from its raw parts.
    #[must_use]
    pub fn new(text: String, chars: Vec<TextChar>) -> Self {
        Self { text, chars }
    }

    /// Is there no text at all?
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.chars.is_empty()
    }

    /// Group the glyphs into visual lines, preserving reading order.
    #[must_use]
    pub fn lines(&self) -> Vec<TextLine> {
        let mut lines: Vec<TextLine> = Vec::new();
        let mut current: Vec<TextChar> = Vec::new();
        let mut anchor = 0.0f32;
        for c in &self.chars {
            let center = (c.bbox.top + c.bbox.bottom) / 2.0;
            if !current.is_empty() && (center - anchor).abs() > LINE_TOLERANCE {
                lines.push(TextLine::from_chars(&current));
                current.clear();
            }
            if current.is_empty() {
                anchor = center;
            }
            current.push(*c);
        }
        if !current.is_empty() {
            lines.push(TextLine::from_chars(&current));
        }
        lines
    }

    /// Every non-overlapping occurrence of `needle` (case-insensitive),
    /// as character ranges. The reader's find-in-PDF counts these.
    #[must_use]
    pub fn find_all(&self, needle: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        if needle.is_empty() {
            return out;
        }
        let hay: Vec<char> = self.text.chars().collect();
        let pat: Vec<char> = needle.chars().collect();
        if pat.len() > hay.len() {
            return out;
        }
        let mut i = 0;
        while i + pat.len() <= hay.len() {
            if hay[i..i + pat.len()]
                .iter()
                .zip(pat.iter())
                .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
            {
                out.push((i, i + pat.len()));
                i += pat.len();
            } else {
                i += 1;
            }
        }
        out
    }

    /// Find `needle` in the page text (case-insensitive).
    ///
    /// Returns the character range (start, end) inside [`PageText::text`], so
    /// the reader can highlight the matching glyphs.
    #[must_use]
    pub fn find(&self, needle: &str) -> Option<(usize, usize)> {
        if needle.is_empty() {
            return None;
        }
        let hay: Vec<char> = self.text.chars().collect();
        let pat: Vec<char> = needle.chars().collect();
        if pat.len() > hay.len() {
            return None;
        }
        (0..=(hay.len() - pat.len()))
            .find(|&i| {
                hay[i..i + pat.len()]
                    .iter()
                    .zip(pat.iter())
                    .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
            })
            .map(|i| (i, i + pat.len()))
    }
}

/// One entry of a document outline (PDF bookmarks / table of contents).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineEntry {
    /// Bookmark title.
    pub title: String,
    /// 0-based destination page, when the bookmark has one in-document.
    pub page: Option<u32>,
    /// Nesting depth (0 = top level).
    pub depth: usize,
}

/// A rasterized page: RGBA8 pixels, 4 bytes per pixel, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// RGBA8 pixel data, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

impl RenderedPage {
    /// Build a rendered page, validating that the buffer matches the size.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, PdfError> {
        let expected = Self::expected_len(width, height)?;
        if rgba.len() != expected {
            return Err(PdfError::InvalidBitmap {
                expected,
                actual: rgba.len(),
            });
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// The number of bytes a `width` x `height` RGBA8 buffer must have.
    pub fn expected_len(width: u32, height: u32) -> Result<usize, PdfError> {
        (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or(PdfError::InvalidBitmap {
                expected: usize::MAX,
                actual: 0,
            })
    }

    /// The number of bytes held by the pixel buffer.
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.rgba.len()
    }

    /// Does the page have no pixels at all?
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// A swappable PDF renderer / text extractor.
///
/// Implementations must be usable without the native PDFium library so that
/// the reader (and its tests) can run headless — see [`fake::FakeBackend`].
pub trait PdfBackend: Send + Sync {
    /// Load a document from a file on disk.
    ///
    /// `Self: Sized` keeps the trait object safe: a backend is constructed
    /// from its concrete type and then used through `dyn PdfBackend`.
    fn open(path: &Path) -> Result<Self, PdfError>
    where
        Self: Sized;

    /// Load a document from an in-memory buffer.
    fn open_bytes(bytes: &[u8]) -> Result<Self, PdfError>
    where
        Self: Sized;

    /// Number of pages in the document.
    fn page_count(&self) -> usize;

    /// Rasterize one 0-based page.
    ///
    /// `scale` is a multiplier on the 72 dpi page size: `1.0` renders at
    /// 72 dpi, `2.0` at 144 dpi. The returned buffer is RGBA8, row-major.
    fn render_page(&self, page: u32, scale: f32) -> Result<RenderedPage, PdfError>;

    /// Extract the text of one 0-based page, with per-glyph bounding boxes.
    fn extract_text(&self, page: u32) -> Result<PageText, PdfError>;

    /// The document outline (bookmarks), flattened depth-first.
    /// Backends without outline support return an empty list.
    fn outline(&self) -> Vec<OutlineEntry> {
        Vec::new()
    }

    /// True when this backend extracts text but cannot rasterize pages
    /// (the pure-Rust fallback). The reader uses it to say "text only"
    /// instead of presenting a render failure as a broken document.
    fn text_only(&self) -> bool {
        false
    }
}

/// Open a document with the best available backend: PDFium when its shared
/// library loads, the pure-Rust text fallback when it does not.
///
/// `SCHOLARA_PDF_BACKEND=pure` forces the fallback (support/debugging, and
/// how the fallback is exercised on machines that do have PDFium);
/// `=pdfium` forces the native backend and surfaces its error instead of
/// falling back. Without the `pdfium` feature this is the fallback alone.
///
/// When PDFium is present but rejects the file, the fallback is still
/// tried — a document PDFium chokes on may still yield its text — and the
/// PDFium error is reported only when the fallback fails too.
pub fn open_best(path: &Path) -> Result<Box<dyn PdfBackend>, PdfError> {
    match std::env::var("SCHOLARA_PDF_BACKEND").as_deref() {
        Ok("pure") => Ok(Box::new(PureRustBackend::open(path)?)),
        Ok("pdfium") => open_pdfium(path),
        _ => match open_pdfium(path) {
            Ok(backend) => Ok(backend),
            Err(pdfium_err) => match PureRustBackend::open(path) {
                Ok(backend) => Ok(Box::new(backend)),
                Err(_) => Err(pdfium_err),
            },
        },
    }
}

/// [`open_best`] for an in-memory buffer.
pub fn open_best_bytes(bytes: &[u8]) -> Result<Box<dyn PdfBackend>, PdfError> {
    match std::env::var("SCHOLARA_PDF_BACKEND").as_deref() {
        Ok("pure") => Ok(Box::new(PureRustBackend::open_bytes(bytes)?)),
        Ok("pdfium") => open_pdfium_bytes(bytes),
        _ => match open_pdfium_bytes(bytes) {
            Ok(backend) => Ok(backend),
            Err(pdfium_err) => match PureRustBackend::open_bytes(bytes) {
                Ok(backend) => Ok(Box::new(backend)),
                Err(_) => Err(pdfium_err),
            },
        },
    }
}

#[cfg(feature = "pdfium")]
fn open_pdfium(path: &Path) -> Result<Box<dyn PdfBackend>, PdfError> {
    Ok(Box::new(pdfium_backend::PdfiumBackend::open(path)?))
}

#[cfg(not(feature = "pdfium"))]
fn open_pdfium(_path: &Path) -> Result<Box<dyn PdfBackend>, PdfError> {
    Err(PdfError::BackendUnavailable(
        "this build has no PDFium backend (scholara-pdf/pdfium feature off)".into(),
    ))
}

#[cfg(feature = "pdfium")]
fn open_pdfium_bytes(bytes: &[u8]) -> Result<Box<dyn PdfBackend>, PdfError> {
    Ok(Box::new(pdfium_backend::PdfiumBackend::open_bytes(bytes)?))
}

#[cfg(not(feature = "pdfium"))]
fn open_pdfium_bytes(_bytes: &[u8]) -> Result<Box<dyn PdfBackend>, PdfError> {
    Err(PdfError::BackendUnavailable(
        "this build has no PDFium backend (scholara-pdf/pdfium feature off)".into(),
    ))
}

/// A 32 MB LRU cache of rendered pages.
///
/// The LRU bookkeeping lives in `scholara-ai` (`scholara_ai::TileCache`) and is
/// re-used here instead of being duplicated.
#[derive(Debug)]
pub struct PdfTileCache {
    inner: TileCache,
}

impl Default for PdfTileCache {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfTileCache {
    /// A cache with the standard 32 MB budget.
    #[must_use]
    pub fn new() -> Self {
        Self::with_cap(TILE_CACHE_CAP_BYTES)
    }

    /// A cache with a custom byte budget.
    #[must_use]
    pub fn with_cap(cap_bytes: usize) -> Self {
        Self {
            inner: TileCache::new(cap_bytes),
        }
    }

    /// Bytes currently held by the cache.
    #[must_use]
    pub fn used_bytes(&self) -> usize {
        self.inner.used_bytes()
    }

    /// Number of cached tiles.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    /// Is the cache empty?
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Fetch the cached tile for `page` of `item` at `scale_pct`, rendering it
    /// on a miss.
    ///
    /// `expected_len` must equal the length of the bytes `render` returns
    /// (i.e. `width * height * 4` for an RGBA8 page).
    pub fn page_tile(
        &mut self,
        item: &str,
        page: u32,
        scale_pct: u32,
        expected_len: usize,
        render: impl FnOnce() -> Vec<u8>,
    ) -> &[u8] {
        let key = TileKey {
            item: item.to_owned(),
            page,
            scale_pct,
        };
        self.inner.get_or_render(key, expected_len, render)
    }

    /// Same as [`PdfTileCache::page_tile`], but for a full [`RenderedPage`].
    ///
    /// `expected_size` is the pixel size the caller expects the renderer to
    /// produce; it is used for the cache's byte accounting.
    pub fn page_tile_rendered(
        &mut self,
        item: &str,
        page: u32,
        scale_pct: u32,
        expected_size: (u32, u32),
        render: impl FnOnce() -> RenderedPage,
    ) -> Result<&[u8], PdfError> {
        let expected_len = RenderedPage::expected_len(expected_size.0, expected_size.1)?;
        let key = TileKey {
            item: item.to_owned(),
            page,
            scale_pct,
        };
        Ok(self
            .inner
            .get_or_render(key, expected_len, || render().rgba))
    }

    /// Render a page through the cache, taking the pixel size from the
    /// rendered page instead of requiring it upfront.
    ///
    /// The cached entry starts with an 8-byte header (`width` and `height`,
    /// little-endian) so a cache hit still knows the pixel size of the tile
    /// it hands back.
    pub fn page_tile_rendered_auto(
        &mut self,
        item: &str,
        page: u32,
        scale_pct: u32,
        render: impl FnOnce() -> Result<RenderedPage, PdfError>,
    ) -> Result<RenderedPage, PdfError> {
        let key = TileKey {
            item: item.to_owned(),
            page,
            scale_pct,
        };
        if let Some(cached) = self.inner.get(&key)
            && let Some(rendered) = framed_to_page(cached)
        {
            return Ok(rendered);
        }
        let rendered = render()?;
        let mut framed = Vec::with_capacity(rendered.rgba.len() + 8);
        framed.extend_from_slice(&rendered.width.to_le_bytes());
        framed.extend_from_slice(&rendered.height.to_le_bytes());
        framed.extend_from_slice(&rendered.rgba);
        self.inner.insert(key.clone(), framed);
        Ok(rendered)
    }
}

/// Rebuild a [`RenderedPage`] from a framed cache entry.
fn framed_to_page(bytes: &[u8]) -> Option<RenderedPage> {
    if bytes.len() < 8 {
        return None;
    }
    let width = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
    let height = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    RenderedPage::new(width, height, bytes[8..].to_vec()).ok()
}

/// A deterministic in-memory [`PdfBackend`] that never touches PDFium.
///
/// Used by this crate's unit tests and available to downstream crates that
/// want to exercise reader logic without a native PDF library.
pub mod fake {
    use super::{BBox, OutlineEntry, PageText, PdfBackend, PdfError, RenderedPage, TextChar};

    /// One synthetic page.
    #[derive(Debug, Clone)]
    pub struct FakePage {
        /// The text the page contains.
        pub text: String,
        /// Page width in points.
        pub width: f32,
        /// Page height in points.
        pub height: f32,
    }

    impl FakePage {
        /// A page of the given size holding `text`.
        #[must_use]
        pub fn new(text: impl Into<String>, width: f32, height: f32) -> Self {
            Self {
                text: text.into(),
                width,
                height,
            }
        }
    }

    /// A PDF backend backed by in-memory pages.
    ///
    /// Rendering produces a deterministic solid pattern, so tests can assert
    /// on dimensions and byte counts without any native dependency.
    #[derive(Debug, Clone)]
    pub struct FakeBackend {
        pages: Vec<FakePage>,
    }

    impl FakeBackend {
        /// A backend with `page_count` deterministic pages (200x300 points).
        #[must_use]
        pub fn new(page_count: usize) -> Self {
            let pages = (0..page_count)
                .map(|i| FakePage::new(format!("Fake page {i}"), 200.0, 300.0))
                .collect();
            Self { pages }
        }

        /// A backend over explicitly provided pages.
        #[must_use]
        pub fn with_pages(pages: Vec<FakePage>) -> Self {
            Self { pages }
        }

        fn page(&self, page: u32) -> Result<&FakePage, PdfError> {
            self.pages
                .get(page as usize)
                .ok_or(PdfError::PageOutOfRange {
                    page,
                    page_count: self.pages.len(),
                })
        }
    }

    impl PdfBackend for FakeBackend {
        fn open(_path: &std::path::Path) -> Result<Self, PdfError> {
            Ok(Self::new(1))
        }

        fn open_bytes(_bytes: &[u8]) -> Result<Self, PdfError> {
            Ok(Self::new(1))
        }

        fn page_count(&self) -> usize {
            self.pages.len()
        }

        fn render_page(&self, page: u32, scale: f32) -> Result<RenderedPage, PdfError> {
            if !scale.is_finite() || scale <= 0.0 {
                return Err(PdfError::InvalidScale(scale));
            }
            let p = self.page(page)?;
            let width = ((p.width * scale).round() as u32).max(1);
            let height = ((p.height * scale).round() as u32).max(1);
            let len = RenderedPage::expected_len(width, height)?;
            let mut rgba = vec![0u8; len];
            // Deterministic pattern: the alpha channel encodes the pixel index
            // so a test can tell pages apart.
            for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px[0] = (i & 0xff) as u8;
                px[1] = (page & 0xff) as u8;
                px[2] = ((i >> 8) & 0xff) as u8;
                px[3] = 0xff;
            }
            RenderedPage::new(width, height, rgba)
        }

        fn extract_text(&self, page: u32) -> Result<PageText, PdfError> {
            let p = self.page(page)?;
            let chars: Vec<TextChar> = p
                .text
                .chars()
                .enumerate()
                .map(|(i, ch)| {
                    let left = (i as f32) * 5.0;
                    TextChar {
                        ch,
                        bbox: BBox {
                            left,
                            top: 10.0,
                            right: left + 5.0,
                            bottom: 20.0,
                        },
                    }
                })
                .collect();
            Ok(PageText::new(p.text.clone(), chars))
        }

        fn outline(&self) -> Vec<OutlineEntry> {
            self.pages
                .iter()
                .enumerate()
                .map(|(i, p)| OutlineEntry {
                    title: p.text.clone(),
                    page: Some(i as u32),
                    depth: 0,
                })
                .collect()
        }
    }
}

/// The native PDFium backend (feature `pdfium`).
///
/// This is the production path: it rasterizes pages and extracts text through
/// `pdfium-render`. The PDFium shared library is loaded lazily at run time —
/// building this crate never requires it.
#[cfg(feature = "pdfium")]
pub mod pdfium_backend {
    use super::{BBox, OutlineEntry, PageText, PdfBackend, PdfError, RenderedPage, TextChar};
    use pdfium_render::prelude::*;
    use std::path::Path;
    use std::sync::OnceLock;

    /// The process-wide PDFium bindings.
    ///
    /// `Pdfium` is `Send + Sync`, so the library is bound exactly once per
    /// process and the resulting `&'static` reference lets a document own its
    /// bindings without self-referential plumbing.
    static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();

    fn pdfium() -> Result<&'static Pdfium, PdfError> {
        PDFIUM
            .get_or_init(|| {
                // SCHOLARA_PDFIUM_LIB may name the directory holding the
                // shared library (the AppImage / smoke-test convention)
                // or the library file itself; fall back to the system.
                if let Ok(raw) = std::env::var("SCHOLARA_PDFIUM_LIB") {
                    let path = std::path::PathBuf::from(&raw);
                    let candidate = if path.is_dir() {
                        Pdfium::pdfium_platform_library_name_at_path(&path)
                    } else {
                        path
                    };
                    if let Ok(bindings) = Pdfium::bind_to_library(&candidate) {
                        return Ok(Pdfium::new(bindings));
                    }
                }
                // Packaged Windows and macOS builds ship the shared library
                // next to the executable (the AppImage sets the env var and
                // keeps it outside the mount). Try the sibling before the
                // system search path so a self-contained bundle just works.
                if let Ok(exe) = std::env::current_exe()
                    && let Some(dir) = exe.parent()
                {
                    let sibling = Pdfium::pdfium_platform_library_name_at_path(dir);
                    if sibling.is_file()
                        && let Ok(bindings) = Pdfium::bind_to_library(&sibling)
                    {
                        return Ok(Pdfium::new(bindings));
                    }
                }
                Pdfium::bind_to_system_library()
                    .map(Pdfium::new)
                    .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(|e| PdfError::BackendUnavailable(e.clone()))
    }

    /// A PDF document backed by the native PDFium library.
    pub struct PdfiumBackend {
        document: PdfDocument<'static>,
    }

    impl PdfiumBackend {
        /// The page at `index`, or [`PdfError::PageOutOfRange`].
        fn page(&self, index: u32) -> Result<PdfPage<'_>, PdfError> {
            let count = self.document.pages().len() as u32;
            if index >= count || index > u16::MAX as u32 {
                return Err(PdfError::PageOutOfRange {
                    page: index,
                    page_count: count as usize,
                });
            }
            self.document
                .pages()
                .get(index as u16)
                .map_err(|e| PdfError::Backend(e.to_string()))
        }
    }

    impl PdfBackend for PdfiumBackend {
        fn open(path: &Path) -> Result<Self, PdfError> {
            let pdfium = pdfium()?;
            let document = pdfium
                .load_pdf_from_file(path, None)
                .map_err(|e| PdfError::Backend(e.to_string()))?;
            Ok(Self { document })
        }

        fn open_bytes(bytes: &[u8]) -> Result<Self, PdfError> {
            let pdfium = pdfium()?;
            let document = pdfium
                .load_pdf_from_byte_vec(bytes.to_vec(), None)
                .map_err(|e| PdfError::Backend(e.to_string()))?;
            Ok(Self { document })
        }

        fn page_count(&self) -> usize {
            self.document.pages().len() as usize
        }

        fn render_page(&self, page: u32, scale: f32) -> Result<RenderedPage, PdfError> {
            if !scale.is_finite() || scale <= 0.0 {
                return Err(PdfError::InvalidScale(scale));
            }
            let page = self.page(page)?;
            let size = page.page_size();
            let width = ((size.width().value * scale).round() as u32).max(1);
            let height = ((size.height().value * scale).round() as u32).max(1);
            let config = PdfRenderConfig::new()
                .set_target_width(width as i32)
                .set_target_height(height as i32);
            let bitmap = page
                .render_with_config(&config)
                .map_err(|e| PdfError::Backend(e.to_string()))?;
            let rgba = bitmap.as_rgba_bytes();
            RenderedPage::new(bitmap.width() as u32, bitmap.height() as u32, rgba)
        }

        fn extract_text(&self, page: u32) -> Result<PageText, PdfError> {
            let page = self.page(page)?;
            let page_height = page.page_size().height().value;
            let text = page.text().map_err(|e| PdfError::Backend(e.to_string()))?;
            let mut chars = Vec::new();
            for c in text.chars().iter() {
                let Some(ch) = c.unicode_char() else {
                    continue;
                };
                let bounds = match c.tight_bounds() {
                    Ok(b) => b,
                    Err(_) => continue,
                };
                chars.push(TextChar {
                    ch,
                    // PDFium's origin is bottom-left; flip it to the top-left
                    // convention used by this crate.
                    bbox: BBox {
                        left: bounds.left().value,
                        top: page_height - bounds.top().value,
                        right: bounds.right().value,
                        bottom: page_height - bounds.bottom().value,
                    },
                });
            }
            Ok(PageText::new(text.all(), chars))
        }

        fn outline(&self) -> Vec<OutlineEntry> {
            // Depth-first walk of the bookmark tree (first_child /
            // next_sibling), capped so a hostile outline cannot flood
            // the reader. Destination page via PdfDestination::page_index.
            fn walk(mut node: Option<PdfBookmark<'_>>, depth: usize, out: &mut Vec<OutlineEntry>) {
                while let Some(bookmark) = node {
                    if out.len() >= 500 {
                        return;
                    }
                    let page = bookmark
                        .destination()
                        .and_then(|d| d.page_index().ok())
                        .map(|i| i as u32);
                    out.push(OutlineEntry {
                        title: bookmark.title().unwrap_or_default(),
                        page,
                        depth,
                    });
                    if depth < 12 {
                        walk(bookmark.first_child(), depth + 1, out);
                    }
                    node = bookmark.next_sibling();
                }
            }
            let mut out = Vec::new();
            walk(self.document.bookmarks().root(), 0, &mut out);
            out.retain(|e| !e.title.trim().is_empty());
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeBackend;
    use super::*;

    #[test]
    fn fake_backend_reports_page_count() {
        let backend = FakeBackend::new(3);
        assert_eq!(backend.page_count(), 3);
    }

    #[test]
    fn fake_backend_renders_expected_dimensions() {
        let backend = FakeBackend::new(2);
        let page = backend.render_page(0, 1.0).unwrap();
        assert_eq!(page.width, 200);
        assert_eq!(page.height, 300);
        assert_eq!(page.byte_len(), 200 * 300 * 4);
        assert_eq!(
            page.rgba.len(),
            RenderedPage::expected_len(200, 300).unwrap()
        );

        let zoomed = backend.render_page(1, 2.0).unwrap();
        assert_eq!(zoomed.width, 400);
        assert_eq!(zoomed.height, 600);
        assert_eq!(zoomed.byte_len(), 400 * 600 * 4);
    }

    #[test]
    fn fake_backend_extracts_text_with_boxes() {
        let backend = FakeBackend::new(1);
        let text = backend.extract_text(0).unwrap();
        assert_eq!(text.text, "Fake page 0");
        assert_eq!(text.chars.len(), "Fake page 0".chars().count());
        let first = text.chars[0];
        assert_eq!(first.ch, 'F');
        assert_eq!(first.bbox.left, 0.0);
        assert!(first.bbox.width() > 0.0);
        assert!(first.bbox.height() > 0.0);
    }

    #[test]
    fn out_of_range_page_is_an_error_not_a_panic() {
        let backend = FakeBackend::new(1);
        let err = backend.render_page(7, 1.0).unwrap_err();
        assert!(matches!(
            err,
            PdfError::PageOutOfRange {
                page: 7,
                page_count: 1
            }
        ));
        let err = backend.extract_text(7).unwrap_err();
        assert!(matches!(
            err,
            PdfError::PageOutOfRange {
                page: 7,
                page_count: 1
            }
        ));
    }

    #[test]
    fn invalid_scale_is_rejected() {
        let backend = FakeBackend::new(1);
        assert!(matches!(
            backend.render_page(0, 0.0).unwrap_err(),
            PdfError::InvalidScale(_)
        ));
        assert!(matches!(
            backend.render_page(0, f32::NAN).unwrap_err(),
            PdfError::InvalidScale(_)
        ));
    }

    #[test]
    fn rendered_page_validates_buffer_length() {
        let err = RenderedPage::new(2, 2, vec![0u8; 8]).unwrap_err();
        assert!(matches!(err, PdfError::InvalidBitmap { .. }));
        assert!(RenderedPage::new(2, 2, vec![0u8; 16]).is_ok());
    }

    #[test]
    fn page_text_groups_glyphs_into_lines() {
        let mut chars = Vec::new();
        for (i, ch) in "ab".chars().enumerate() {
            chars.push(TextChar {
                ch,
                bbox: BBox {
                    left: i as f32,
                    top: 0.0,
                    right: i as f32 + 1.0,
                    bottom: 10.0,
                },
            });
        }
        for (i, ch) in "cd".chars().enumerate() {
            chars.push(TextChar {
                ch,
                bbox: BBox {
                    left: i as f32,
                    top: 50.0,
                    right: i as f32 + 1.0,
                    bottom: 60.0,
                },
            });
        }
        let text = PageText::new("abcd".into(), chars);
        let lines = text.lines();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "ab");
        assert_eq!(lines[1].text, "cd");
        assert_eq!(lines[0].bbox.top, 0.0);
        assert_eq!(lines[1].bbox.top, 50.0);
    }

    #[test]
    fn page_text_find_locates_needle() {
        let backend = FakeBackend::new(1);
        let text = backend.extract_text(0).unwrap();
        assert_eq!(text.find("page"), Some((5, 9)));
        assert_eq!(text.find("nope"), None);
    }

    #[test]
    fn page_text_find_all_counts_every_match() {
        let text = PageText::new("Cat cat CAT dog".into(), Vec::new());
        assert_eq!(text.find_all("cat"), vec![(0, 3), (4, 7), (8, 11)]);
        assert!(text.find_all("").is_empty());
        assert!(text.find_all("zebra").is_empty());
    }

    #[test]
    fn fake_backend_outline_lists_pages() {
        let backend = FakeBackend::new(2);
        let outline = backend.outline();
        assert_eq!(outline.len(), 2);
        assert_eq!(outline[1].page, Some(1));
        assert_eq!(outline[0].depth, 0);
    }

    #[test]
    fn tile_cache_caches_and_evicts() {
        let backend = FakeBackend::new(4);
        let mut cache = PdfTileCache::new();
        assert!(cache.is_empty());

        let first = cache
            .page_tile_rendered("item-1", 0, 100, (200, 300), || {
                backend.render_page(0, 1.0).unwrap()
            })
            .unwrap()
            .to_vec();
        assert_eq!(first.len(), 200 * 300 * 4);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.used_bytes(), 200 * 300 * 4);

        // Second call is a cache hit: same bytes, no extra allocation.
        let second = cache
            .page_tile_rendered("item-1", 0, 100, (200, 300), || {
                backend.render_page(0, 1.0).unwrap()
            })
            .unwrap()
            .to_vec();
        assert_eq!(first, second);
        assert_eq!(cache.len(), 1);

        // A different page is a different tile.
        cache
            .page_tile_rendered("item-1", 1, 100, (200, 300), || {
                backend.render_page(1, 1.0).unwrap()
            })
            .unwrap();
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn tile_cache_respects_byte_cap() {
        let backend = FakeBackend::new(4);
        let page_bytes = 200 * 300 * 4;
        let mut cache = PdfTileCache::with_cap(page_bytes); // room for one page
        cache
            .page_tile_rendered("item-1", 0, 100, (200, 300), || {
                backend.render_page(0, 1.0).unwrap()
            })
            .unwrap();
        cache
            .page_tile_rendered("item-1", 1, 100, (200, 300), || {
                backend.render_page(1, 1.0).unwrap()
            })
            .unwrap();
        assert_eq!(cache.len(), 1, "oldest tile should have been evicted");
        assert!(cache.used_bytes() <= page_bytes);
    }

    #[test]
    fn page_tile_rendered_auto_caches_the_render() {
        let mut cache = PdfTileCache::new();
        let mut calls = 0;
        let first = cache
            .page_tile_rendered_auto("doc", 0, 100, || {
                calls += 1;
                RenderedPage::new(4, 4, vec![7u8; 64])
            })
            .unwrap();
        assert_eq!((first.width, first.height), (4, 4));
        assert_eq!(calls, 1);

        let second = cache
            .page_tile_rendered_auto("doc", 0, 100, || {
                calls += 1;
                RenderedPage::new(4, 4, vec![9u8; 64])
            })
            .unwrap();
        assert_eq!(calls, 1, "the second render must come from the cache");
        assert_eq!(second.rgba[0], 7, "the cached pixels are returned");

        // Another page or another document is a miss.
        cache
            .page_tile_rendered_auto("doc", 1, 100, || {
                calls += 1;
                RenderedPage::new(4, 4, vec![0u8; 64])
            })
            .unwrap();
        cache
            .page_tile_rendered_auto("other", 0, 100, || {
                calls += 1;
                RenderedPage::new(4, 4, vec![0u8; 64])
            })
            .unwrap();
        assert_eq!(calls, 3);
        assert_eq!(cache.len(), 3);
    }

    #[test]
    fn open_best_reads_a_fake_pdf_with_whichever_backend_is_available() {
        // Whichever side wins — PDFium where its library exists, the
        // pure-Rust fallback where it does not — the document opens and
        // its text reads back. Garbage fails on both sides.
        let content = b"BT /F1 12 Tf 72 720 Td (Fake fallback paper) Tj ET";
        let mut pdf = b"%PDF-1.4\n".to_vec();
        for (num, body) in [
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (
                2,
                b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>".to_vec(),
            ),
            (
                3,
                b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".to_vec(),
            ),
            (
                4,
                format!("<< /Length {} >>\nstream\n", content.len()).into_bytes(),
            ),
        ] {
            pdf.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
            pdf.extend_from_slice(&body);
            if num == 4 {
                pdf.extend_from_slice(content);
                pdf.extend_from_slice(b"\nendstream");
            }
            pdf.extend_from_slice(b"\nendobj\n");
        }
        pdf.extend_from_slice(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");

        let backend = open_best_bytes(&pdf).expect("fake pdf opens");
        assert_eq!(backend.page_count(), 1);
        assert!(
            backend.extract_text(0).unwrap().text.contains("Fake"),
            "text reads back through the selected backend"
        );
        assert!(open_best_bytes(b"not a pdf at all").is_err());
    }

    #[test]
    fn default_cache_budget_is_32_mb() {
        assert_eq!(TILE_CACHE_CAP_BYTES, 32 * 1024 * 1024);
        let cache = PdfTileCache::new();
        assert!(cache.is_empty());
        assert_eq!(cache.used_bytes(), 0);
    }
}
