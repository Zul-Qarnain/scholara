//! A pure-Rust, text-only [`PdfBackend`] fallback (issue #18).
//!
//! PDFium is a native shared library that must exist on the user's machine
//! at run time. When it is missing, Scholara used to lose *everything* PDF:
//! no page count, no text for indexing, no dropped-PDF identification, and
//! a reader that could not even open the file. This backend is the small,
//! honest slice that removes that cliff without pretending to be a
//! renderer:
//!
//! * **What it does:** page count and per-page text extraction (with
//!   approximate glyph boxes) for ordinary PDFs — plain and
//!   `FlateDecode` content streams, object streams, the page tree with
//!   inherited `Resources`/`MediaBox`, `Tj`/`TJ`/`'`/`"` text operators,
//!   literal and hex strings, WinAnsi encoding, and `ToUnicode` CMaps
//!   (`bfchar`/`bfrange`) for subset fonts.
//! * **What it does not do:** rasterize. [`PdfBackend::render_page`]
//!   returns [`PdfError::BackendUnavailable`] with a message that says so,
//!   and the reader falls back to its text view. There is no outline, no
//!   image/vector painting, no OCR, and no decryption. A full pure-Rust
//!   rasterizer (fonts, colour spaces, shading, transparency) is a much
//!   larger project and stays scoped in `docs/FEATURE_GAP.md`.
//!
//! The only dependency is `flate2`, which was already in the workspace
//! lockfile (via `image`/`reqwest`), so the fallback adds no new crate to
//! the tree and effectively nothing to the binary. `lopdf`/`pdf-extract`
//! were evaluated and rejected for this slice: neither is in the tree, and
//! both pull a parser stack for what is, here, a bounded text extractor.
//!
//! Glyph boxes are *approximate*: positions come from the text-positioning
//! operators (`Td`/`TD`/`Tm`/`T*`) and widths from a fixed fraction of the
//! font size, because real glyph widths live in font programs this
//! extractor does not parse. That is enough for line grouping, passage
//! bounding boxes and title heuristics; it is not typesetting truth, and
//! PDFium remains the backend whenever it is available.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use super::{BBox, PageText, PdfBackend, PdfError, RenderedPage, TextChar};

/// Refuse absurd inputs rather than eating the RAM budget (AGENTS.md §3.4).
const MAX_FILE_BYTES: usize = 256 * 1024 * 1024;
/// Cap on one decompressed stream (a zip bomb in a content stream).
const MAX_STREAM_BYTES: u64 = 64 * 1024 * 1024;
/// Cap on pages extracted eagerly at open.
const MAX_PAGES: usize = 5_000;

/// One extracted page.
#[derive(Debug, Clone)]
struct PurePage {
    text: PageText,
}

/// A PDF document read by the pure-Rust text extractor.
///
/// Text is extracted eagerly at open (bounded by [`MAX_PAGES`] and the
/// stream caps), so the backend holds no file handle and every later call
/// is a plain lookup.
#[derive(Debug, Clone)]
pub struct PureRustBackend {
    pages: Vec<PurePage>,
}

impl PdfBackend for PureRustBackend {
    fn open(path: &Path) -> Result<Self, PdfError> {
        let bytes = std::fs::read(path)?;
        Self::open_bytes(&bytes)
    }

    fn open_bytes(bytes: &[u8]) -> Result<Self, PdfError> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(PdfError::Backend(format!(
                "pdf is {} bytes, over the {MAX_FILE_BYTES}-byte fallback limit",
                bytes.len()
            )));
        }
        if !bytes.starts_with(b"%PDF-") {
            return Err(PdfError::Backend("not a PDF file (no %PDF- header)".into()));
        }
        // Encrypted files need a password and a decryption stack; say so
        // instead of extracting ciphertext as if it were text. The trailer
        // sits at the end of the file, so only look there — a content
        // stream mentioning "/Encrypt" is not an encryption dictionary.
        let tail = &bytes[bytes.len().saturating_sub(4096)..];
        if find_subslice(tail, b"/Encrypt").is_some() {
            return Err(PdfError::BackendUnavailable(
                "this PDF is encrypted; the pure-Rust fallback cannot decrypt it \
                 (install the PDFium shared library)"
                    .into(),
            ));
        }
        let doc = Document::parse(bytes);
        let pages = doc.extract_pages()?;
        if pages.is_empty() {
            return Err(PdfError::Backend(
                "no pages found by the pure-Rust fallback".into(),
            ));
        }
        Ok(Self { pages })
    }

    fn page_count(&self) -> usize {
        self.pages.len()
    }

    fn render_page(&self, page: u32, scale: f32) -> Result<RenderedPage, PdfError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(PdfError::InvalidScale(scale));
        }
        if page as usize >= self.pages.len() {
            return Err(PdfError::PageOutOfRange {
                page,
                page_count: self.pages.len(),
            });
        }
        Err(PdfError::BackendUnavailable(
            "the pure-Rust PDF fallback extracts text only and cannot rasterize \
             pages; install the PDFium shared library (e.g. libpdfium.so on \
             LD_LIBRARY_PATH) for the rendered reader"
                .into(),
        ))
    }

    fn extract_text(&self, page: u32) -> Result<PageText, PdfError> {
        self.pages
            .get(page as usize)
            .map(|p| p.text.clone())
            .ok_or(PdfError::PageOutOfRange {
                page,
                page_count: self.pages.len(),
            })
    }

    fn text_only(&self) -> bool {
        true
    }
}

/// A parsed PDF value (the subset the extractor needs).
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Name(String),
    Number(f32),
    Str(Vec<u8>),
    Array(Vec<Value>),
    Dict(Vec<(String, Value)>),
    Ref(u32),
    Bool(bool),
    Null,
}

impl Value {
    fn as_dict(&self) -> Option<&[(String, Value)]> {
        match self {
            Value::Dict(d) => Some(d),
            _ => None,
        }
    }

    fn get<'a>(&'a self, key: &str) -> Option<&'a Value> {
        self.as_dict()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    fn as_name(&self) -> Option<&str> {
        match self {
            Value::Name(n) => Some(n),
            _ => None,
        }
    }

    fn as_number(&self) -> Option<f32> {
        match self {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }

    fn as_ref(&self) -> Option<u32> {
        match self {
            Value::Ref(n) => Some(*n),
            _ => None,
        }
    }
}

/// One indirect object: its dictionary (if any) and raw stream bytes.
#[derive(Debug, Clone, Default)]
struct Object {
    dict: Option<Value>,
    stream: Option<Vec<u8>>,
}

/// All indirect objects in the file, keyed by object number.
///
/// The cross-reference table is deliberately ignored: scanning for
/// `n g obj … endobj` also finds objects whose xref entry is stale, and
/// object streams are unpacked on top. When an object number appears more
/// than once (incremental updates append a newer copy), the *last* copy
/// wins, which is the one the newest xref would point at.
#[derive(Debug, Default)]
struct Document {
    objects: HashMap<u32, Object>,
}

impl Document {
    fn parse(bytes: &[u8]) -> Self {
        let mut objects: HashMap<u32, Object> = HashMap::new();
        let mut pos = 0;
        while let Some(rel) = find_subslice(&bytes[pos..], b" obj") {
            let obj_kw = pos + rel;
            // The header is "<num> <gen> obj"; walk back over it.
            let Some(num) = object_number_before(bytes, obj_kw) else {
                pos = obj_kw + 4;
                continue;
            };
            let body_start = obj_kw + 4;
            let Some(end_rel) = find_subslice(&bytes[body_start..], b"endobj") else {
                break;
            };
            let body = &bytes[body_start..body_start + end_rel];
            objects.insert(num, parse_object_body(body));
            pos = body_start + end_rel + 6;
        }
        // Unpack object streams: compressed containers holding the small
        // dictionaries (often including page objects) of modern PDFs.
        let obj_stms: Vec<Object> = objects
            .values()
            .filter(|o| {
                o.dict
                    .as_ref()
                    .and_then(|d| d.get("Type"))
                    .and_then(Value::as_name)
                    == Some("ObjStm")
            })
            .cloned()
            .collect();
        for stm in obj_stms {
            let (Some(dict), Some(raw)) = (&stm.dict, &stm.stream) else {
                continue;
            };
            let (Some(first), Some(count)) = (
                dict.get("First").and_then(Value::as_number),
                dict.get("N").and_then(Value::as_number),
            ) else {
                continue;
            };
            let Some(decoded) = decode_stream(dict, raw) else {
                continue;
            };
            let (first, count) = (first as usize, count as usize);
            if first > decoded.len() {
                continue;
            }
            // The header is `count` pairs of "objnum offset".
            let header: Vec<u32> = decoded[..first]
                .split(|b| b.is_ascii_whitespace())
                .filter(|t| !t.is_empty())
                .filter_map(|t| std::str::from_utf8(t).ok()?.parse().ok())
                .collect();
            for pair in header.as_chunks::<2>().0.iter().take(count) {
                let (num, offset) = (pair[0], first + pair[1] as usize);
                if offset >= decoded.len() {
                    continue;
                }
                // Embedded objects have no stream of their own; the next
                // object's offset (or the end) bounds this one. Parsing
                // stops at the value end anyway, so a generous slice is
                // fine.
                let mut parser = Parser::new(&decoded[offset..]);
                if let Some(value) = parser.parse_value() {
                    let dict = matches!(value, Value::Dict(_)).then_some(value);
                    objects.insert(num, Object { dict, stream: None });
                }
            }
        }
        Self { objects }
    }

    /// Resolve a value that may be an indirect reference.
    fn resolve<'a>(&'a self, value: &'a Value) -> Option<&'a Value> {
        match value {
            Value::Ref(num) => self.objects.get(num).and_then(|o| o.dict.as_ref()),
            other => Some(other),
        }
    }

    fn dict_of(&self, num: u32) -> Option<&Value> {
        self.objects.get(&num).and_then(|o| o.dict.as_ref())
    }

    /// Walk the page tree in document order, inheriting `Resources` and
    /// `MediaBox`. Falls back to every `/Type /Page` object in number
    /// order when there is no usable catalog.
    fn page_nodes(&self) -> Vec<(u32, Option<Value>, Option<Value>)> {
        let catalog_pages = self.objects.values().find_map(|o| {
            let dict = o.dict.as_ref()?;
            if dict.get("Type").and_then(Value::as_name) == Some("Catalog") {
                dict.get("Pages").and_then(Value::as_ref)
            } else {
                None
            }
        });
        let mut out = Vec::new();
        if let Some(root) = catalog_pages {
            let mut seen = HashSet::new();
            self.walk_pages(root, None, None, &mut seen, &mut out, 0);
        }
        if out.is_empty() {
            let mut nums: Vec<u32> = self
                .objects
                .iter()
                .filter(|(_, o)| {
                    o.dict
                        .as_ref()
                        .and_then(|d| d.get("Type"))
                        .and_then(Value::as_name)
                        == Some("Page")
                })
                .map(|(n, _)| *n)
                .collect();
            nums.sort_unstable();
            out = nums.into_iter().map(|n| (n, None, None)).collect();
        }
        out.truncate(MAX_PAGES);
        out
    }

    fn walk_pages(
        &self,
        num: u32,
        resources: Option<Value>,
        media_box: Option<Value>,
        seen: &mut HashSet<u32>,
        out: &mut Vec<(u32, Option<Value>, Option<Value>)>,
        depth: usize,
    ) {
        if depth > 32 || out.len() >= MAX_PAGES || !seen.insert(num) {
            return;
        }
        let Some(dict) = self.dict_of(num) else {
            return;
        };
        let resources = dict.get("Resources").cloned().or(resources);
        let media_box = dict.get("MediaBox").cloned().or(media_box);
        let is_page = dict.get("Type").and_then(Value::as_name) == Some("Page");
        let kids = dict.get("Kids").and_then(|k| match self.resolve(k) {
            Some(Value::Array(items)) => Some(items.clone()),
            _ => None,
        });
        match kids {
            Some(kids) if !is_page => {
                for kid in kids {
                    if let Some(kid_num) = kid.as_ref() {
                        self.walk_pages(
                            kid_num,
                            resources.clone(),
                            media_box.clone(),
                            seen,
                            out,
                            depth + 1,
                        );
                    }
                }
            }
            _ => out.push((num, resources, media_box)),
        }
    }

    fn extract_pages(&self) -> Result<Vec<PurePage>, PdfError> {
        let mut pages = Vec::new();
        for (num, inherited_resources, inherited_media) in self.page_nodes() {
            let Some(dict) = self.dict_of(num) else {
                continue;
            };
            let media = dict
                .get("MediaBox")
                .cloned()
                .or(inherited_media)
                .and_then(|v| self.resolve(&v).cloned());
            let (width, height) = media_box_size(media.as_ref());
            let resources = dict
                .get("Resources")
                .cloned()
                .or(inherited_resources)
                .and_then(|v| self.resolve(&v).cloned());
            let fonts = self.font_maps(resources.as_ref());
            let mut content = Vec::new();
            match dict.get("Contents") {
                Some(Value::Ref(stream_num)) => {
                    if let Some(bytes) = self.decoded_stream(*stream_num) {
                        content.extend_from_slice(&bytes);
                    }
                }
                Some(Value::Array(refs)) => {
                    for r in refs {
                        if let Some(stream_num) = r.as_ref()
                            && let Some(bytes) = self.decoded_stream(stream_num)
                        {
                            content.extend_from_slice(&bytes);
                            content.push(b'\n');
                        }
                    }
                }
                _ => {}
            }
            let text = extract_content_text(&content, &fonts, width, height);
            pages.push(PurePage { text });
        }
        Ok(pages)
    }

    fn decoded_stream(&self, num: u32) -> Option<Vec<u8>> {
        let object = self.objects.get(&num)?;
        decode_stream(object.dict.as_ref()?, object.stream.as_ref()?)
    }

    /// Font resource name (`F1`) → its `ToUnicode` map, when it has one.
    fn font_maps(&self, resources: Option<&Value>) -> HashMap<String, ToUnicode> {
        let mut out = HashMap::new();
        let Some(fonts) = resources
            .and_then(|r| r.get("Font"))
            .and_then(|f| self.resolve(f))
            .and_then(Value::as_dict)
        else {
            return out;
        };
        for (name, font_ref) in fonts {
            let Some(font) = self.resolve(font_ref) else {
                continue;
            };
            let Some(cmap_num) = font.get("ToUnicode").and_then(Value::as_ref) else {
                continue;
            };
            if let Some(cmap) = self.decoded_stream(cmap_num) {
                out.insert(name.clone(), ToUnicode::parse(&cmap));
            }
        }
        out
    }
}

/// Page size in points from a `MediaBox`, US Letter when absent/invalid.
fn media_box_size(media: Option<&Value>) -> (f32, f32) {
    if let Some(Value::Array(items)) = media {
        let nums: Vec<f32> = items.iter().filter_map(Value::as_number).collect();
        if nums.len() == 4 {
            let (w, h) = ((nums[2] - nums[0]).abs(), (nums[3] - nums[1]).abs());
            if w > 0.0 && h > 0.0 {
                return (w, h);
            }
        }
    }
    (612.0, 792.0)
}

/// Split an object body into its dictionary and stream, if it has one.
fn parse_object_body(body: &[u8]) -> Object {
    let mut parser = Parser::new(body);
    let value = parser.parse_value();
    let dict = match &value {
        Some(Value::Dict(_)) => value,
        _ => None,
    };
    let stream = find_subslice(body, b"stream").and_then(|at| {
        // "stream" must be a keyword, not part of "endstream" or a word in
        // a string: the byte before it is whitespace (or the dict's `>>`).
        if at > 0 && body[at - 1].is_ascii_alphanumeric() {
            return None;
        }
        let mut start = at + 6;
        // One EOL after the keyword, CRLF or LF (a lone CR is allowed too).
        if body.get(start) == Some(&b'\r') {
            start += 1;
        }
        if body.get(start) == Some(&b'\n') {
            start += 1;
        }
        // Prefer the declared /Length: stream data may itself contain the
        // bytes "endstream".
        if let Some(len) = dict
            .as_ref()
            .and_then(|d| d.get("Length"))
            .and_then(Value::as_number)
            && len >= 0.0
            && start + len as usize <= body.len()
        {
            return Some(body[start..start + len as usize].to_vec());
        }
        let end = find_subslice(&body[start..], b"endstream")? + start;
        let mut data = &body[start..end];
        while matches!(data.last(), Some(b'\n' | b'\r')) {
            data = &data[..data.len() - 1];
        }
        Some(data.to_vec())
    });
    Object { dict, stream }
}

/// Decode a stream according to its `/Filter`. Only `FlateDecode` (and no
/// filter) are supported; anything else yields `None` and the page simply
/// extracts no text from that stream.
fn decode_stream(dict: &Value, raw: &[u8]) -> Option<Vec<u8>> {
    let filters: Vec<String> = match dict.get("Filter") {
        None => Vec::new(),
        Some(Value::Name(n)) => vec![n.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|i| i.as_name().map(str::to_owned))
            .collect(),
        Some(_) => return None,
    };
    let mut data = raw.to_vec();
    for filter in filters {
        match filter.as_str() {
            "FlateDecode" | "Fl" => {
                data = inflate(&data)?;
            }
            _ => return None,
        }
    }
    Some(data)
}

/// Inflate zlib-wrapped data (the PDF `FlateDecode` format), falling back
/// to raw DEFLATE for producers that omit the wrapper. Output is capped.
fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    for raw in [false, true] {
        let mut out = Vec::new();
        let result = if raw {
            flate2::read::DeflateDecoder::new(data)
                .take(MAX_STREAM_BYTES + 1)
                .read_to_end(&mut out)
        } else {
            flate2::read::ZlibDecoder::new(data)
                .take(MAX_STREAM_BYTES + 1)
                .read_to_end(&mut out)
        };
        if result.is_ok() && (out.len() as u64) <= MAX_STREAM_BYTES {
            return Some(out);
        }
    }
    None
}

/// A `ToUnicode` CMap: character code → Unicode string.
#[derive(Debug, Clone, Default)]
struct ToUnicode {
    map: HashMap<u32, String>,
    /// Bytes per source code (1 or 2), from the widest source seen.
    code_len: usize,
}

impl ToUnicode {
    fn parse(cmap: &[u8]) -> Self {
        let text = String::from_utf8_lossy(cmap);
        let mut map = HashMap::new();
        let mut code_len = 1usize;
        // bfchar: <src> <dst> pairs. bfrange: <lo> <hi> <dst> or
        // <lo> <hi> [<d1> <d2> …]. Tokenising every <hex> and [ ] in
        // order and interpreting by section is enough for real CMaps.
        let mut section = "";
        let mut tokens: Vec<CmapToken> = Vec::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '<' if chars.peek() != Some(&'<') => {
                    let hex: String = chars.by_ref().take_while(|c| *c != '>').collect();
                    tokens.push(CmapToken::Hex(hex.trim().to_owned()));
                }
                '[' => tokens.push(CmapToken::Open),
                ']' => tokens.push(CmapToken::Close),
                _ if c.is_ascii_alphabetic() => {
                    let mut word = String::from(c);
                    while let Some(&n) = chars.peek() {
                        if n.is_ascii_alphanumeric() {
                            word.push(n);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    match word.as_str() {
                        "beginbfchar" => {
                            section = "bfchar";
                            tokens.clear();
                        }
                        "beginbfrange" => {
                            section = "bfrange";
                            tokens.clear();
                        }
                        "endbfchar" | "endbfrange" => {
                            apply_cmap_section(section, &tokens, &mut map, &mut code_len);
                            section = "";
                            tokens.clear();
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        Self { map, code_len }
    }

    /// Decode a shown string through this map. Returns `None` when the map
    /// explains almost nothing, so the caller can fall back to WinAnsi.
    fn decode(&self, bytes: &[u8]) -> Option<String> {
        if self.map.is_empty() {
            return None;
        }
        // Try the declared code length and, for 2-byte maps, 1-byte codes
        // too (simple fonts sometimes pair a 2-byte CMap with 1-byte
        // content strings); keep whichever explains more of the string.
        let widths: &[usize] = if self.code_len >= 2 { &[2, 1] } else { &[1] };
        let mut best: Option<(usize, String)> = None;
        for &width in widths {
            let mut out = String::new();
            let mut mapped = 0usize;
            for chunk in bytes.chunks(width) {
                let code = chunk.iter().fold(0u32, |acc, b| (acc << 8) | u32::from(*b));
                if let Some(s) = self.map.get(&code) {
                    out.push_str(s);
                    mapped += chunk.len();
                } else if width == 1 {
                    out.push(win_ansi_char(chunk[0]));
                }
            }
            if best.as_ref().is_none_or(|(score, _)| mapped > *score) {
                best = Some((mapped, out));
            }
        }
        let (mapped, out) = best?;
        (mapped * 2 >= bytes.len()).then_some(out)
    }
}

enum CmapToken {
    Hex(String),
    Open,
    Close,
}

fn apply_cmap_section(
    section: &str,
    tokens: &[CmapToken],
    map: &mut HashMap<u32, String>,
    code_len: &mut usize,
) {
    let hex_code = |hex: &str| u32::from_str_radix(hex, 16).ok();
    match section {
        "bfchar" => {
            for pair in tokens.as_chunks::<2>().0 {
                if let (CmapToken::Hex(src), CmapToken::Hex(dst)) = (&pair[0], &pair[1])
                    && let Some(code) = hex_code(src)
                {
                    *code_len = (*code_len).max(src.len().div_ceil(2));
                    map.insert(code, utf16be_hex(dst));
                }
            }
        }
        "bfrange" => {
            let mut i = 0;
            while i + 1 < tokens.len() {
                let (CmapToken::Hex(lo), CmapToken::Hex(hi)) = (&tokens[i], &tokens[i + 1]) else {
                    i += 1;
                    continue;
                };
                let (Some(lo), Some(hi)) = (hex_code(lo), hex_code(hi)) else {
                    i += 1;
                    continue;
                };
                *code_len = (*code_len).max(lo_hex_len(tokens, i));
                match tokens.get(i + 2) {
                    Some(CmapToken::Hex(dst)) => {
                        // Sequential destinations from <dst> upward.
                        if let Some(start) = dst.chars().last().and_then(|_| {
                            u32::from_str_radix(dst.get(dst.len().saturating_sub(4)..)?, 16).ok()
                        }) {
                            for (offset, code) in (lo..=hi).take(65_536).enumerate() {
                                if let Some(ch) = char::from_u32(start + offset as u32) {
                                    map.insert(code, ch.to_string());
                                }
                            }
                        }
                        i += 3;
                    }
                    Some(CmapToken::Open) => {
                        let mut code = lo;
                        let mut j = i + 3;
                        while let Some(CmapToken::Hex(dst)) = tokens.get(j) {
                            if code > hi {
                                break;
                            }
                            map.insert(code, utf16be_hex(dst));
                            code += 1;
                            j += 1;
                        }
                        i = j + 1; // skip the closing ]
                    }
                    _ => break,
                }
            }
        }
        _ => {}
    }
}

fn lo_hex_len(tokens: &[CmapToken], i: usize) -> usize {
    match tokens.get(i) {
        Some(CmapToken::Hex(hex)) => hex.len().div_ceil(2),
        _ => 1,
    }
}

/// Decode a CMap destination: UTF-16BE hex (the usual form), or a single
/// byte/codepoint for short forms.
fn utf16be_hex(hex: &str) -> String {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect();
    if bytes.len() >= 2 && bytes.len().is_multiple_of(2) {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        bytes.iter().map(|b| win_ansi_char(*b)).collect()
    }
}

/// WinAnsiEncoding for one byte (the common simple-font encoding).
fn win_ansi_char(byte: u8) -> char {
    // 0x80..=0x9F differ from Latin-1; the rest is Latin-1.
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match byte {
        0x80..=0x9f => HIGH[(byte - 0x80) as usize],
        _ => char::from(byte),
    }
}

/// Interpret one page's content stream into text with approximate boxes.
fn extract_content_text(
    content: &[u8],
    fonts: &HashMap<String, ToUnicode>,
    _width: f32,
    height: f32,
) -> PageText {
    let mut out = TextBuilder {
        height,
        ..TextBuilder::default()
    };
    let mut operands: Vec<Value> = Vec::new();
    let mut parser = Parser::new(content);
    loop {
        parser.skip_ws_and_comments();
        if parser.at_end() {
            break;
        }
        // Inline images (BI … ID … EI) carry binary data that must not be
        // tokenised as operators.
        if parser.peek_word() == Some("BI") {
            parser.skip_inline_image();
            operands.clear();
            continue;
        }
        match parser.parse_value_or_operator() {
            Parsed::Value(value) => operands.push(value),
            Parsed::Operator(op) => {
                out.apply(&op, &operands, fonts);
                operands.clear();
            }
            Parsed::End => break,
        }
    }
    out.finish()
}

/// Accumulates shown text, tracking the text position for glyph boxes.
#[derive(Debug)]
struct TextBuilder {
    text: String,
    chars: Vec<TextChar>,
    height: f32,
    /// Line-start x and baseline y, in PDF coordinates (origin bottom-left).
    line_x: f32,
    baseline: f32,
    /// Current x (advances as glyphs are shown).
    x: f32,
    font_size: f32,
    leading: f32,
    font: Option<String>,
}

impl Default for TextBuilder {
    fn default() -> Self {
        Self {
            text: String::new(),
            chars: Vec::new(),
            height: 792.0,
            line_x: 0.0,
            baseline: 0.0,
            x: 0.0,
            font_size: 12.0,
            leading: 0.0,
            font: None,
        }
    }
}

impl TextBuilder {
    fn apply(&mut self, op: &str, operands: &[Value], fonts: &HashMap<String, ToUnicode>) {
        let num = |i: usize| operands.get(i).and_then(Value::as_number);
        match op {
            "BT" => {
                self.line_x = 0.0;
                self.baseline = self.height;
                self.x = 0.0;
            }
            "ET" => {}
            "Tf" => {
                if let Some(name) = operands.first().and_then(Value::as_name) {
                    self.font = Some(name.to_owned());
                }
                if let Some(size) = num(1).filter(|s| *s > 0.0) {
                    self.font_size = size;
                }
            }
            "TL" => {
                if let Some(leading) = num(0) {
                    self.leading = leading;
                }
            }
            "Td" | "TD" => {
                if let (Some(tx), Some(ty)) = (num(0), num(1)) {
                    if op == "TD" {
                        self.leading = -ty;
                    }
                    self.line_x += tx;
                    self.baseline += ty;
                    self.x = self.line_x;
                    if ty != 0.0 {
                        self.newline();
                    }
                }
            }
            "Tm" => {
                if let (Some(e), Some(f)) = (num(4), num(5)) {
                    let moved = (f - self.baseline).abs() > 1.0 && !self.text.is_empty();
                    self.line_x = e;
                    self.baseline = f;
                    self.x = e;
                    if moved {
                        self.newline();
                    }
                }
            }
            "T*" => {
                let leading = if self.leading > 0.0 {
                    self.leading
                } else {
                    self.font_size * 1.2
                };
                self.baseline -= leading;
                self.x = self.line_x;
                self.newline();
            }
            "Tj" => self.show_operand(operands.first(), fonts),
            "TJ" => {
                if let Some(Value::Array(items)) = operands.first() {
                    for item in items {
                        match item {
                            Value::Str(_) => self.show_operand(Some(item), fonts),
                            // A large negative adjustment is a word gap.
                            Value::Number(n) if *n < -100.0 => self.push_char(' '),
                            _ => {}
                        }
                    }
                }
            }
            "'" => {
                self.apply("T*", &[], fonts);
                self.show_operand(operands.first(), fonts);
            }
            "\"" => {
                self.apply("T*", &[], fonts);
                self.show_operand(operands.get(2), fonts);
            }
            _ => {}
        }
    }

    fn show_operand(&mut self, operand: Option<&Value>, fonts: &HashMap<String, ToUnicode>) {
        let Some(Value::Str(bytes)) = operand else {
            return;
        };
        let decoded = self
            .font
            .as_ref()
            .and_then(|name| fonts.get(name))
            .and_then(|cmap| cmap.decode(bytes))
            .unwrap_or_else(|| bytes.iter().map(|b| win_ansi_char(*b)).collect());
        for ch in decoded.chars() {
            self.push_char(ch);
        }
    }

    fn push_char(&mut self, ch: char) {
        if ch == '\r' {
            return;
        }
        if ch == '\n' {
            self.newline();
            return;
        }
        // Collapse the synthetic word gaps TJ inserts at line starts.
        if ch == ' ' && (self.text.is_empty() || self.text.ends_with([' ', '\n'])) {
            return;
        }
        let width = self.font_size * if ch == ' ' { 0.25 } else { 0.5 };
        let top = self.height - self.baseline - self.font_size * 0.8;
        self.chars.push(TextChar {
            ch,
            bbox: BBox {
                left: self.x,
                top,
                right: self.x + width,
                bottom: top + self.font_size,
            },
        });
        self.text.push(ch);
        self.x += width;
    }

    fn newline(&mut self) {
        if self.text.is_empty() || self.text.ends_with('\n') {
            return;
        }
        let top = self.height - self.baseline - self.font_size * 0.8;
        self.chars.push(TextChar {
            ch: '\n',
            bbox: BBox {
                left: self.x,
                top,
                right: self.x,
                bottom: top + self.font_size,
            },
        });
        self.text.push('\n');
    }

    fn finish(mut self) -> PageText {
        while self.text.ends_with('\n') {
            self.text.pop();
            self.chars.pop();
        }
        PageText::new(self.text, self.chars)
    }
}

enum Parsed {
    Value(Value),
    Operator(String),
    End,
}

/// A small PDF tokenizer/parser over a byte slice.
struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn at_end(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while self
                .bytes
                .get(self.pos)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == 0)
            {
                self.pos += 1;
            }
            if self.bytes.get(self.pos) == Some(&b'%') {
                while self
                    .bytes
                    .get(self.pos)
                    .is_some_and(|b| *b != b'\n' && *b != b'\r')
                {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn peek_word(&self) -> Option<&str> {
        let mut end = self.pos;
        while self
            .bytes
            .get(end)
            .is_some_and(|b| !b.is_ascii_whitespace() && !is_delimiter(*b))
        {
            end += 1;
        }
        std::str::from_utf8(&self.bytes[self.pos..end]).ok()
    }

    fn skip_inline_image(&mut self) {
        // BI <dict entries> ID <binary> EI — the binary may contain almost
        // anything; the spec requires whitespace before EI.
        if let Some(id) = find_subslice(&self.bytes[self.pos..], b" ID") {
            let data_start = self.pos + id + 3;
            let mut search = data_start;
            while let Some(rel) = find_subslice(&self.bytes[search..], b"EI") {
                let at = search + rel;
                let before_ok = at > 0 && self.bytes[at - 1].is_ascii_whitespace();
                let after_ok = self
                    .bytes
                    .get(at + 2)
                    .is_none_or(|b| b.is_ascii_whitespace() || is_delimiter(*b));
                if before_ok && after_ok {
                    self.pos = at + 2;
                    return;
                }
                search = at + 2;
            }
        }
        self.pos = self.bytes.len();
    }

    /// Parse one value; `None` at end or on unparseable input (the caller
    /// then treats the object as dictionary-less rather than failing).
    fn parse_value(&mut self) -> Option<Value> {
        match self.parse_value_or_operator() {
            Parsed::Value(value) => Some(value),
            _ => None,
        }
    }

    fn parse_value_or_operator(&mut self) -> Parsed {
        self.skip_ws_and_comments();
        let Some(&byte) = self.bytes.get(self.pos) else {
            return Parsed::End;
        };
        match byte {
            b'<' if self.bytes.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                let mut entries = Vec::new();
                loop {
                    self.skip_ws_and_comments();
                    if self.bytes[self.pos..].starts_with(b">>") {
                        self.pos += 2;
                        break;
                    }
                    if self.at_end() {
                        break;
                    }
                    let key = match self.parse_value_or_operator() {
                        Parsed::Value(Value::Name(name)) => name,
                        Parsed::End => break,
                        _ => continue,
                    };
                    match self.parse_value_or_operator() {
                        Parsed::Value(value) => entries.push((key, value)),
                        Parsed::Operator(_) => entries.push((key, Value::Null)),
                        Parsed::End => break,
                    }
                }
                Parsed::Value(Value::Dict(entries))
            }
            b'<' => {
                // Hex string.
                self.pos += 1;
                let mut hex = String::new();
                while let Some(&b) = self.bytes.get(self.pos) {
                    self.pos += 1;
                    if b == b'>' {
                        break;
                    }
                    if b.is_ascii_hexdigit() {
                        hex.push(b as char);
                    }
                }
                if !hex.len().is_multiple_of(2) {
                    hex.push('0');
                }
                let bytes = (0..hex.len())
                    .step_by(2)
                    .filter_map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
                    .collect();
                Parsed::Value(Value::Str(bytes))
            }
            b'(' => Parsed::Value(Value::Str(self.parse_literal_string())),
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_ws_and_comments();
                    if self.bytes.get(self.pos) == Some(&b']') {
                        self.pos += 1;
                        break;
                    }
                    match self.parse_value_or_operator() {
                        Parsed::Value(value) => items.push(value),
                        Parsed::End => break,
                        Parsed::Operator(_) => {}
                    }
                    if self.at_end() {
                        break;
                    }
                }
                Parsed::Value(Value::Array(items))
            }
            b'/' => {
                self.pos += 1;
                let start = self.pos;
                while self
                    .bytes
                    .get(self.pos)
                    .is_some_and(|b| !b.is_ascii_whitespace() && !is_delimiter(*b))
                {
                    self.pos += 1;
                }
                let raw = &self.bytes[start..self.pos];
                Parsed::Value(Value::Name(decode_name(raw)))
            }
            b']' | b'>' => {
                // Stray closer: consume it so callers make progress.
                self.pos += 1;
                Parsed::Operator(String::new())
            }
            _ => {
                let start = self.pos;
                while self
                    .bytes
                    .get(self.pos)
                    .is_some_and(|b| !b.is_ascii_whitespace() && !is_delimiter(*b))
                {
                    self.pos += 1;
                }
                if start == self.pos {
                    self.pos += 1;
                    return Parsed::Operator(String::new());
                }
                let word = String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned();
                match word.as_str() {
                    "true" => Parsed::Value(Value::Bool(true)),
                    "false" => Parsed::Value(Value::Bool(false)),
                    "null" => Parsed::Value(Value::Null),
                    _ => {
                        if let Ok(number) = word.parse::<f32>() {
                            // "<num> <gen> R" is an indirect reference;
                            // look ahead without committing on failure.
                            let saved = self.pos;
                            let mut look = Parser {
                                bytes: self.bytes,
                                pos: self.pos,
                            };
                            look.skip_ws_and_comments();
                            let gen_start = look.pos;
                            while look.bytes.get(look.pos).is_some_and(u8::is_ascii_digit) {
                                look.pos += 1;
                            }
                            let gen_ok = look.pos > gen_start;
                            look.skip_ws_and_comments();
                            if gen_ok
                                && look.bytes.get(look.pos) == Some(&b'R')
                                && number >= 0.0
                                && number.fract() == 0.0
                            {
                                self.pos = look.pos + 1;
                                return Parsed::Value(Value::Ref(number as u32));
                            }
                            self.pos = saved;
                            Parsed::Value(Value::Number(number))
                        } else {
                            Parsed::Operator(word)
                        }
                    }
                }
            }
        }
    }

    fn parse_literal_string(&mut self) -> Vec<u8> {
        // self.pos is at '('.
        self.pos += 1;
        let mut out = Vec::new();
        let mut depth = 1usize;
        while let Some(&byte) = self.bytes.get(self.pos) {
            self.pos += 1;
            match byte {
                b'\\' => match self.bytes.get(self.pos) {
                    Some(b'n') => {
                        out.push(b'\n');
                        self.pos += 1;
                    }
                    Some(b'r') => {
                        out.push(b'\r');
                        self.pos += 1;
                    }
                    Some(b't') => {
                        out.push(b'\t');
                        self.pos += 1;
                    }
                    Some(b'(') => {
                        out.push(b'(');
                        self.pos += 1;
                    }
                    Some(b')') => {
                        out.push(b')');
                        self.pos += 1;
                    }
                    Some(b'\\') => {
                        out.push(b'\\');
                        self.pos += 1;
                    }
                    Some(b'\n') => self.pos += 1, // line continuation
                    Some(b'\r') => {
                        self.pos += 1;
                        if self.bytes.get(self.pos) == Some(&b'\n') {
                            self.pos += 1;
                        }
                    }
                    Some(b) if b.is_ascii_digit() => {
                        // Up to three octal digits.
                        let mut value = 0u32;
                        for _ in 0..3 {
                            match self.bytes.get(self.pos) {
                                Some(d @ b'0'..=b'7') => {
                                    value = value * 8 + u32::from(d - b'0');
                                    self.pos += 1;
                                }
                                _ => break,
                            }
                        }
                        out.push(value as u8);
                    }
                    Some(&other) => {
                        out.push(other);
                        self.pos += 1;
                    }
                    None => {}
                },
                b'(' => {
                    depth += 1;
                    out.push(byte);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(byte);
                }
                _ => out.push(byte),
            }
        }
        out
    }
}

fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// Decode a PDF name's `#xx` escapes.
fn decode_name(raw: &[u8]) -> String {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'#'
            && i + 2 < raw.len()
            && let Ok(byte) =
                u8::from_str_radix(std::str::from_utf8(&raw[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The object number in "<num> <gen> obj", given the index of " obj".
fn object_number_before(bytes: &[u8], obj_kw: usize) -> Option<u32> {
    let mut end = obj_kw;
    // Skip the generation number.
    while end > 0 && bytes[end - 1].is_ascii_digit() {
        end -= 1;
    }
    if end == obj_kw || end == 0 || !bytes[end - 1].is_ascii_whitespace() {
        return None;
    }
    end -= 1;
    let mut start = end;
    while start > 0 && bytes[start - 1].is_ascii_digit() {
        start -= 1;
    }
    if start == end {
        return None;
    }
    std::str::from_utf8(&bytes[start..end]).ok()?.parse().ok()
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Build a minimal multi-object PDF around the given objects.
    /// Object numbers are 1-based positions in `objects`.
    fn fake_pdf(objects: &[Vec<u8>]) -> Vec<u8> {
        let mut pdf = b"%PDF-1.4\n".to_vec();
        for (i, body) in objects.iter().enumerate() {
            pdf.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            pdf.extend_from_slice(body);
            pdf.extend_from_slice(b"\nendobj\n");
        }
        pdf.extend_from_slice(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");
        pdf
    }

    fn stream_object(dict_extra: &str, data: &[u8], compress: bool) -> Vec<u8> {
        let (filter, payload) = if compress {
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(data).unwrap();
            ("/Filter /FlateDecode ", encoder.finish().unwrap())
        } else {
            ("", data.to_vec())
        };
        let mut obj = format!(
            "<< {filter}/Length {} {dict_extra} >>\nstream\n",
            payload.len()
        )
        .into_bytes();
        obj.extend_from_slice(&payload);
        obj.extend_from_slice(b"\nendstream");
        obj
    }

    /// Two fake pages: page 1 plain Tj lines, page 2 compressed TJ + hex.
    fn two_page_pdf() -> Vec<u8> {
        let content1 = b"BT /F1 24 Tf 72 720 Td (Fake Title Here) Tj 0 -30 Td (Second line) Tj ET";
        let content2 = b"BT /F1 12 Tf 72 720 Td [(Hel) -250 (lo) 40 ( world)] TJ T* <48657820737472696e67> Tj ET";
        fake_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] \
              /Resources << /Font << /F1 7 0 R >> >> >>"
                .to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>".to_vec(),
            stream_object("", content1, false),
            stream_object("", content2, true),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                .to_vec(),
        ])
    }

    #[test]
    fn pure_backend_counts_pages_and_extracts_text() {
        let backend = PureRustBackend::open_bytes(&two_page_pdf()).unwrap();
        assert_eq!(backend.page_count(), 2);
        assert!(backend.text_only());

        let page1 = backend.extract_text(0).unwrap();
        assert_eq!(page1.text, "Fake Title Here\nSecond line");
        let lines = page1.lines();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Fake Title Here");
        // The 24pt title line sits above the second line (top-left origin).
        assert!(lines[0].bbox.top < lines[1].bbox.top);
        assert!(lines[0].bbox.height() > 0.0);

        let page2 = backend.extract_text(1).unwrap();
        assert_eq!(page2.text, "Hel lo world\nHex string");
    }

    #[test]
    fn pure_backend_rendering_is_honestly_unavailable() {
        let backend = PureRustBackend::open_bytes(&two_page_pdf()).unwrap();
        let err = backend.render_page(0, 1.0).unwrap_err();
        assert!(matches!(err, PdfError::BackendUnavailable(_)), "{err}");
        assert!(err.to_string().contains("text only"), "{err}");
        // Range/scale validation still comes first, like the other backends.
        assert!(matches!(
            backend.render_page(9, 1.0).unwrap_err(),
            PdfError::PageOutOfRange { .. }
        ));
        assert!(matches!(
            backend.render_page(0, 0.0).unwrap_err(),
            PdfError::InvalidScale(_)
        ));
        assert!(matches!(
            backend.extract_text(9).unwrap_err(),
            PdfError::PageOutOfRange { .. }
        ));
    }

    #[test]
    fn pure_backend_rejects_non_pdf_and_encrypted() {
        assert!(PureRustBackend::open_bytes(b"hello, not a pdf").is_err());
        let mut encrypted = two_page_pdf();
        encrypted.extend_from_slice(b"<< /Encrypt 9 0 R >>\n");
        let err = PureRustBackend::open_bytes(&encrypted).unwrap_err();
        assert!(matches!(err, PdfError::BackendUnavailable(_)), "{err}");
    }

    #[test]
    fn pure_backend_decodes_tounicode_subset_font() {
        // A subset font whose glyph codes are meaningless without the
        // ToUnicode CMap: <0001> = H, <0002> = i, range <0003>..<0004> = !?
        let cmap = b"/CIDInit /ProcSet findresource begin\n\
            12 dict begin\nbegincmap\n\
            2 beginbfchar\n<0001> <0048>\n<0002> <0069>\nendbfchar\n\
            1 beginbfrange\n<0003> <0004> <0021>\nendbfrange\n\
            endcmap\nend\nend";
        let content = b"BT /F1 12 Tf 72 720 Td <0001000200030004> Tj ET";
        let pdf = fake_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R \
              /Resources << /Font << /F1 5 0 R >> >> >>"
                .to_vec(),
            stream_object("", content, true),
            b"<< /Type /Font /Subtype /Type0 /BaseFont /FakeSubset /ToUnicode 6 0 R >>".to_vec(),
            stream_object("", cmap, true),
        ]);
        let backend = PureRustBackend::open_bytes(&pdf).unwrap();
        assert_eq!(backend.extract_text(0).unwrap().text, "Hi!\"");
    }

    #[test]
    fn pure_backend_unpacks_object_streams() {
        // The page object lives inside a compressed object stream, as in
        // PDFs written by modern producers.
        let embedded = b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R \
                         /MediaBox [0 0 612 792] >>";
        let header = "3 0 ".to_string();
        let mut obj_stm_data = header.clone().into_bytes();
        obj_stm_data.extend_from_slice(embedded);
        let content = b"BT /F1 12 Tf 72 720 Td (Inside an object stream) Tj ET";
        // Object 3 (the page) exists only inside object stream 5, so the
        // file is built by hand to leave the numbering gap.
        let mut pdf = b"%PDF-1.4\n".to_vec();
        for (num, body) in [
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
            (4, stream_object("", content, false)),
            (
                5,
                stream_object(
                    &format!("/Type /ObjStm /N 1 /First {}", header.len()),
                    &obj_stm_data,
                    true,
                ),
            ),
        ] {
            pdf.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
            pdf.extend_from_slice(&body);
            pdf.extend_from_slice(b"\nendobj\n");
        }
        pdf.extend_from_slice(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");
        let backend = PureRustBackend::open_bytes(&pdf).unwrap();
        assert_eq!(backend.page_count(), 1);
        assert_eq!(
            backend.extract_text(0).unwrap().text,
            "Inside an object stream"
        );
    }

    #[test]
    fn literal_string_escapes_and_octal() {
        let content = br"BT /F1 12 Tf 72 720 Td (a \(b\) \\ \050c\051) Tj ET";
        let pdf = fake_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".to_vec(),
            stream_object("", content, false),
        ]);
        let backend = PureRustBackend::open_bytes(&pdf).unwrap();
        assert_eq!(backend.extract_text(0).unwrap().text, "a (b) \\ (c)");
    }
}
