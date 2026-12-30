//! Browser/Word bridge: axum on 127.0.0.1 (Spec 05).
//!
//! Serves the clickable web app (`/`, static shell) plus the JSON API.
//! `GET /health`, `/`, `/app.js`, `/style.css`, `/logo.svg` are public.
//! Everything under `/v1/*` needs `Authorization: Bearer <token>` (or
//! `?token=` for `EventSource`, which cannot set headers).
//!
//! - `POST /v1/save` — one-click paper save. The payload carries the
//!   page's embedded metadata (`embedded: {citation, dublin_core,
//!   json_ld, open_graph, coins}` — clean-room generic capture, see
//!   `scholara_ingest::embedded`) plus flat overrides (`title`, `url`,
//!   `authors`, `date`, `pdf_url`, `collection_id`, `tags`, …). The
//!   capture maps onto the item's rich fields; a DOI/arXiv/ISBN/PMID —
//!   supplied, captured, or matched by the arXiv/PubMed/doi.org URL
//!   rules — is then resolved through `scholara-ingest` and fills only
//!   the fields still missing; a resolver failure or offline network
//!   saves the payload exactly as submitted. Saving a paper already in
//!   the library files onto the existing record (`duplicate: true`)
//!   instead of creating a second one. A captured `citation_pdf_url`
//!   is downloaded through the validated attach path (`%PDF-` magic +
//!   size cap); `pdf_status` reports the outcome and a PDF failure
//!   never loses the save.
//! - `GET /v1/collections` / `GET /v1/tags` — the popup pickers.
//! - `GET /v1/search?query=&limit=` — keyset page as JSON
//! - `GET /v1/items/:id` / `DELETE /v1/items/:id` — fetch / tombstone one item
//! - `POST /v1/export` — `{ids: [...]}` → BibLaTeX download
//! - `GET /v1/events` — Server-Sent Events of `DomainEvent`s (live UI updates)
//!
//! Layer order matters: in `axum`, the *last* `.layer()` call is the
//! *outermost* layer and therefore runs **first**. `CorsLayer` is added last
//! so that it sees the request before `check_bearer` does — otherwise a
//! browser preflight (`OPTIONS`, no `Authorization` header) would be rejected
//! with 401 instead of being answered with the CORS headers.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::sse::{Event, KeepAlive},
    response::{Html, IntoResponse, Response, Sse},
    routing::{get, post},
};
use scholara_core::AppEngine;
use scholara_ingest::embedded::{
    CapturedMetadata, EmbeddedCapture, apply_captured, resolve_url, site_identifier,
    site_item_type, year_from_date,
};
use scholara_ingest::resolvers::{
    Identifier, MetadataEnricher, ResolverBases, extract_identifier, merge_missing,
    normalize_arxiv_id, normalize_doi,
};
use scholara_ipc::backend::{BackendError, LibraryBackend, LocalBackend};
use scholara_models::{Item, ItemFilter, ItemType, deep_link};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio_stream::StreamExt;
use tower_http::cors::CorsLayer;

/// Global allocator (AGENTS.md §3.4 RAM discipline).
///
/// The `scholara-connector` binary links this library, so declaring the
/// allocator here installs mimalloc for the whole process. Keep it in exactly
/// one place per binary — a second `#[global_allocator]` in the binary crate
/// would fail to compile.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Embedded web app (same-origin shell; the server injects the bearer token).
const APP_HTML: &str = include_str!("../static/index.html");
const APP_JS: &str = include_str!("../static/app.js");
const APP_CSS: &str = include_str!("../static/style.css");
/// The real vector logo, served to the page.
const LOGO_SVG: &str = include_str!("../../../assets/logo.svg");

/// Shared API state.
#[derive(Clone)]
pub struct ApiState {
    backend: Arc<dyn LibraryBackend>,
    bearer: String,
    enricher: MetadataEnricher,
}

struct AppErr {
    code: StatusCode,
    msg: String,
}

impl AppErr {
    fn bad(msg: impl Into<String>) -> Self {
        Self {
            code: StatusCode::BAD_REQUEST,
            msg: msg.into(),
        }
    }

    fn not_found(msg: impl Into<String>) -> Self {
        Self {
            code: StatusCode::NOT_FOUND,
            msg: msg.into(),
        }
    }

    fn internal(e: impl ToString) -> Self {
        Self {
            code: StatusCode::INTERNAL_SERVER_ERROR,
            msg: e.to_string(),
        }
    }
}

impl IntoResponse for AppErr {
    fn into_response(self) -> Response {
        (self.code, Json(json!({"error": self.msg}))).into_response()
    }
}

impl From<BackendError> for AppErr {
    fn from(e: BackendError) -> Self {
        AppErr::internal(e)
    }
}

impl From<tokio::task::JoinError> for AppErr {
    fn from(e: tokio::task::JoinError) -> Self {
        AppErr::internal(format!("blocking task failed: {e}"))
    }
}

/// Build the router over a local engine (this process owns the database).
///
/// Prefer [`app_with_backend`] unless the connector is deliberately running
/// standalone — AGENTS.md §3.2 reserves read-write access to `scholara-d`.
pub fn app(engine: Arc<AppEngine>, bearer: String) -> Router {
    app_with_backend(Arc::new(LocalBackend::new(engine)), bearer)
}

/// Build the router over any backend. `bearer` is the exact token clients
/// must present. Metadata enrichment resolves against the production
/// CrossRef / arXiv endpoints.
pub fn app_with_backend(backend: Arc<dyn LibraryBackend>, bearer: String) -> Router {
    app_with_backend_and_resolvers(backend, bearer, ResolverBases::default())
}

/// Like [`app_with_backend`], with explicit resolver endpoints — tests
/// point these at a mock server so no live network is ever touched.
pub fn app_with_backend_and_resolvers(
    backend: Arc<dyn LibraryBackend>,
    bearer: String,
    bases: ResolverBases,
) -> Router {
    let state = Arc::new(ApiState {
        backend,
        bearer,
        enricher: MetadataEnricher::new(bases),
    });
    let protected = Router::new()
        .route("/v1/save", post(save))
        .route("/v1/collections", get(collections))
        .route("/v1/tags", get(tags))
        .route("/v1/search", get(search))
        .route("/v1/items/{id}", get(get_item).delete(delete_item))
        .route("/v1/export", post(export))
        // `axum` wraps each `.layer()` around the previous one: the LAST call
        // is the OUTERMOST layer and runs FIRST. `CorsLayer` must therefore be
        // added last, so a CORS preflight (`OPTIONS`, no bearer token) is
        // answered with CORS headers instead of a 401.
        .layer(middleware::from_fn_with_state(state.clone(), check_bearer))
        .layer(CorsLayer::permissive())
        .with_state(state.clone());
    Router::new()
        .route("/health", get(health))
        .route("/", get(shell))
        .route("/app.js", get(app_js))
        .route("/style.css", get(style_css))
        .route("/logo.svg", get(logo_svg))
        .route("/v1/events", get(events))
        .with_state(state)
        .merge(protected)
}

/// The clickable app shell. The server injects the bearer token so the
/// same-origin page can call the API without a login form.
async fn shell(State(st): State<Arc<ApiState>>) -> Html<String> {
    Html(APP_HTML.replace("{{SCHOLARA_TOKEN}}", &st.bearer))
}

async fn app_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        APP_JS,
    )
}

async fn style_css() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], APP_CSS)
}

async fn logo_svg() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/svg+xml")], LOGO_SVG)
}

async fn check_bearer(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    req: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Result<Response, StatusCode> {
    let want = format!("Bearer {}", state.bearer);
    let got = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    if got == Some(want.as_str()) {
        Ok(next.run(req).await)
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

async fn health() -> Json<Value> {
    Json(json!({"ok": true, "version": env!("CARGO_PKG_VERSION")}))
}

#[derive(Debug, Deserialize)]
struct SaveBody {
    /// Optional only when the embedded capture or an identifier
    /// supplies one; otherwise a blank title is a 400, as before.
    #[serde(default)]
    title: Option<String>,
    url: Option<String>,
    item_type: Option<String>,
    year: Option<i32>,
    /// Explicit DOI (bare, `doi:`-prefixed, or a doi.org URL).
    doi: Option<String>,
    /// Explicit arXiv id (bare, `arxiv:`-prefixed, or an arxiv.org URL).
    arxiv_id: Option<String>,
    /// Explicit ISBN-10/13 (checksum-validated on resolve).
    isbn: Option<String>,
    /// Explicit PubMed id.
    pmid: Option<String>,
    container_title: Option<String>,
    volume: Option<String>,
    issue: Option<String>,
    pages: Option<String>,
    publisher: Option<String>,
    issn: Option<String>,
    edition: Option<String>,
    /// Flat author display names ("Family, Given" or "Given Family");
    /// wins over the embedded capture's author list.
    #[serde(default)]
    authors: Vec<String>,
    /// Flat date string; wins over the capture's date.
    date: Option<String>,
    #[serde(default, alias = "abstract")]
    abstract_text: Option<String>,
    /// The page's advertised PDF (`citation_pdf_url`); downloaded and
    /// attached through the validated path after the save lands.
    pdf_url: Option<String>,
    /// Collection to file into (the popup picker). Unknown ids are a
    /// 400 — silently saving unfiled would hide a stale picker.
    collection_id: Option<String>,
    #[serde(default)]
    collection_ids: Vec<String>,
    /// Tags chosen in the popup (new names are created by the save).
    #[serde(default)]
    tags: Vec<String>,
    /// The page's embedded metadata, grouped by source standard.
    embedded: Option<EmbeddedCapture>,
}

impl SaveBody {
    /// The effective capture: embedded metadata with flat fields
    /// overlaid (an explicit flat field always wins over the page's).
    fn capture(&self) -> CapturedMetadata {
        let mut cap = self
            .embedded
            .as_ref()
            .map(EmbeddedCapture::normalized)
            .unwrap_or_default();
        if !self.authors.is_empty() {
            cap.authors = self.authors.clone();
        }
        if self.date.is_some() {
            cap.date = self.date.clone();
            cap.year = self.date.as_deref().and_then(year_from_date).or(cap.year);
        }
        if self.year.is_some() {
            cap.year = self.year;
        }
        if self.container_title.is_some() {
            cap.container_title = self.container_title.clone();
        }
        if self.volume.is_some() {
            cap.volume = self.volume.clone();
        }
        if self.issue.is_some() {
            cap.issue = self.issue.clone();
        }
        if self.pages.is_some() {
            cap.pages = self.pages.clone();
        }
        if self.publisher.is_some() {
            cap.publisher = self.publisher.clone();
        }
        if self.issn.is_some() {
            cap.issn = self.issn.clone();
        }
        if self.abstract_text.is_some() {
            cap.abstract_text = self.abstract_text.clone();
        }
        if self.pdf_url.is_some() {
            cap.pdf_url = self.pdf_url.clone();
        }
        if let Some(doi) = self.doi.as_deref().and_then(normalize_doi) {
            cap.doi = Some(doi);
        }
        if let Some(arxiv) = self.arxiv_id.as_deref().and_then(normalize_arxiv_id) {
            cap.arxiv_id = Some(arxiv);
        }
        if let Some(isbn) = self
            .isbn
            .as_deref()
            .and_then(scholara_ingest::resolvers::normalize_isbn)
        {
            cap.isbn = Some(isbn);
        }
        if let Some(pmid) = self
            .pmid
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            cap.pmid = Some(pmid.to_owned());
        }
        cap
    }

    /// Collections the save files into, deduplicated.
    fn collections(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for id in self
            .collection_id
            .iter()
            .chain(self.collection_ids.iter())
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
        {
            if !out.iter().any(|o| o == id) {
                out.push(id.to_owned());
            }
        }
        out
    }

    /// Cleaned popup tags, deduplicated case-insensitively.
    fn clean_tags(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for tag in &self.tags {
            let tag = tag.split_whitespace().collect::<Vec<_>>().join(" ");
            if !tag.is_empty()
                && tag.chars().count() <= 64
                && !out.iter().any(|o: &String| o.eq_ignore_ascii_case(&tag))
            {
                out.push(tag);
            }
        }
        out
    }
}

/// The identifier a save payload carries: the capture's own first,
/// then the arXiv/PubMed/doi.org site rules on the URL, then whatever
/// identifier the URL or title text contains.
fn payload_identifier(b: &SaveBody, cap: &CapturedMetadata) -> Option<Identifier> {
    cap.identifier()
        .or_else(|| b.url.as_deref().and_then(site_identifier))
        .or_else(|| b.url.as_deref().and_then(extract_identifier))
        .or_else(|| b.title.as_deref().and_then(extract_identifier))
}

/// A safe attachment filename for a downloaded capture PDF: the URL's
/// own `.pdf` basename when it has one, else `Family-Year.pdf`.
fn pdf_filename(item: &Item, pdf_url: &str) -> String {
    let path = pdf_url.split(['?', '#']).next().unwrap_or(pdf_url);
    if let Some(base) = path.rsplit('/').next()
        && base.to_ascii_lowercase().ends_with(".pdf")
        && base.len() > 4
    {
        let safe: String = base
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        return safe;
    }
    let mut stem = String::new();
    if let Some(first) = item.creators.first() {
        stem.push_str(&first.family_name);
    }
    if let Some(year) = item.year {
        if !stem.is_empty() {
            stem.push('-');
        }
        stem.push_str(&year.to_string());
    }
    if stem.is_empty() {
        stem = "paper".into();
    }
    let safe: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("{safe}.pdf")
}

/// Download the captured PDF and attach it through the same validated
/// path as an open-access fetch (`%PDF-` magic + size cap in
/// `download_pdf`, blob ingest in the backend). The item is already
/// saved when this runs: every failure is reported, never fatal.
async fn attach_captured_pdf(
    st: &ApiState,
    item: &Item,
    pdf_url: &str,
) -> (String, Option<Value>, Option<String>) {
    let bytes = match st.enricher.download_pdf(pdf_url).await {
        Ok(bytes) => bytes,
        Err(e) => return ("failed".into(), None, Some(e.to_string())),
    };
    // Stage under the final filename: attach names the attachment
    // after the source file. Connector and daemon share the host, so
    // the staged path is valid on both sides of the IPC socket.
    let dir = std::env::temp_dir().join(format!("scholara-capture-{}", ulid::Ulid::new()));
    let staged = dir.join(pdf_filename(item, pdf_url));
    let staged_ok = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&staged, &bytes))
        .map_err(|e| e.to_string());
    let result = match staged_ok {
        Ok(()) => st
            .backend
            .attach_pdf_file(item.id.clone(), staged.clone())
            .await
            .map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_dir_all(&dir);
    match result {
        Ok(attachment) => (
            "attached".into(),
            Some(json!({"id": attachment.id, "filename": attachment.filename})),
            None,
        ),
        Err(e) => ("failed".into(), None, Some(e)),
    }
}

/// A captured PDF URL the connector may fetch: http(s) only, and
/// never a cloud-metadata endpoint — the URL comes from page
/// metadata, so a hostile page must not turn a save click into a
/// request against the host's metadata service. (Loopback/intranet
/// journal PDFs stay allowed: this is the user's own machine and
/// their own click, and only `%PDF-` bytes are ever stored.)
fn pdf_url_allowed(url: &str) -> bool {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return false;
    }
    let authority = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or("");
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or(authority)
        .split(':')
        .next()
        .unwrap_or("")
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    !host.starts_with("169.254.") && host != "metadata.google.internal" && host != "fd00:ec2::254"
}

async fn save(
    State(st): State<Arc<ApiState>>,
    Json(b): Json<SaveBody>,
) -> Result<Json<Value>, AppErr> {
    let cap = b.capture();
    let identifier = payload_identifier(&b, &cap);
    let explicit_type = b.item_type.as_deref().map(|s| {
        s.parse()
            .unwrap_or(ItemType::Other(format!("connector:{s}")))
    });
    let title = b
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .or_else(|| cap.title.clone())
        .unwrap_or_default();
    let collections = b.collections();
    if !collections.is_empty() {
        let known = st.backend.list_collections().await?;
        for id in &collections {
            if !known.iter().any(|c| &c.id == id) {
                return Err(AppErr::bad(format!("unknown collection {id}")));
            }
        }
    }

    let (mut item, enriched) = if title.is_empty() {
        // Title-less save: only an identifier that actually resolves
        // can supply the title. Anything else keeps the old 400.
        let Some(identifier) = &identifier else {
            return Err(AppErr::bad("title must not be empty"));
        };
        let Some(mut resolved) = st.enricher.resolve(identifier, now_ms()).await else {
            return Err(AppErr::bad(
                "title must not be empty and the identifier could not be resolved",
            ));
        };
        if b.url.is_some() {
            resolved.url = b.url.clone();
        }
        // Whatever the page did state fills the resolved record's gaps.
        apply_captured(&mut resolved, &cap, explicit_type.is_none());
        if let Some(item_type) = &explicit_type {
            resolved.item_type = item_type.clone();
        }
        (resolved, true)
    } else {
        let item_type = explicit_type
            .clone()
            .or_else(|| cap.item_type.clone())
            .or_else(|| b.url.as_deref().and_then(site_item_type))
            .unwrap_or(ItemType::WebPage);
        let mut item =
            Item::new(item_type, title, now_ms()).map_err(|e| AppErr::bad(e.to_string()))?;
        item.url = b.url.clone().or_else(|| cap.url.clone());
        // The captured metadata is part of the submission: it lands
        // before enrichment, so enrichment fills only what the page
        // itself did not state.
        apply_captured(&mut item, &cap, explicit_type.is_none());
        if b.edition.is_some() {
            item.edition = b.edition.clone();
        }
        // Enrichment fills only missing fields and never fails the
        // save: offline/404 leaves the payload exactly as submitted.
        let enriched = match &identifier {
            Some(identifier) => st.enricher.enrich(&mut item, identifier).await,
            None => false,
        };
        if let Some(item_type) = &explicit_type {
            item.item_type = item_type.clone();
        }
        (item, enriched)
    };
    // Submitted identifiers and filing choices always land, enriched
    // or not, duplicate or not. The identifier may come from the URL
    // site rules alone (a doi.org link with no meta tags), so stamp
    // it too — the duplicate check matches on it.
    match &identifier {
        Some(Identifier::Doi(doi)) if item.doi.is_none() => item.doi = Some(doi.clone()),
        Some(Identifier::Arxiv(arxiv)) if item.arxiv_id.is_none() => {
            item.arxiv_id = Some(arxiv.clone())
        }
        Some(Identifier::Isbn(isbn)) if item.isbn.is_none() => item.isbn = Some(isbn.clone()),
        Some(Identifier::Pmid(pmid)) if item.pmid.is_none() => item.pmid = Some(pmid.clone()),
        _ => {}
    }
    if item.doi.is_none() {
        item.doi = cap.doi.clone();
    }
    if item.arxiv_id.is_none() {
        item.arxiv_id = cap.arxiv_id.clone();
    }
    if item.isbn.is_none() {
        item.isbn = cap.isbn.clone();
    }
    if item.pmid.is_none() {
        item.pmid = cap.pmid.clone();
    }
    if item.edition.is_none() {
        item.edition = b.edition.clone();
    }
    for tag in b.clean_tags() {
        if !item.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
            item.tags.push(tag);
        }
    }
    item.collections = collections;

    // Duplicate check: saving a paper the library already owns files
    // onto the existing record (missing fields filled, tags and
    // collections unioned) instead of creating a second copy.
    let duplicate_hit = st.backend.find_duplicate(item.clone()).await?;
    let (item, duplicate, matched_on) = match duplicate_hit {
        Some(hit) => {
            let existing = st
                .backend
                .get_item(hit.id.clone())
                .await?
                .filter(|existing| !existing.deleted);
            match existing {
                Some(mut existing) => {
                    let tags = item.tags.clone();
                    let collections = item.collections.clone();
                    merge_missing(&mut existing, item);
                    for tag in tags {
                        if !existing.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                            existing.tags.push(tag);
                        }
                    }
                    for id in collections {
                        if !existing.collections.contains(&id) {
                            existing.collections.push(id);
                        }
                    }
                    existing.updated_at = now_ms();
                    (existing, true, Some(hit.matched_on))
                }
                // The hit vanished (trashed between check and read):
                // save the capture as a fresh record.
                None => (item, false, None),
            }
        }
        None => (item, false, None),
    };

    let id = item.id.clone();
    let doi = item.doi.clone();
    let entry = st.backend.upsert_item(item.clone()).await?;

    // The page's advertised PDF, when it has one. Only http(s), only
    // through the validated download+attach path, and never at the
    // cost of the save itself.
    let pdf_url = cap
        .pdf_url
        .as_deref()
        .map(|pdf| match item.url.as_deref() {
            Some(base) => resolve_url(base, pdf),
            None => pdf.to_owned(),
        })
        .filter(|pdf| pdf_url_allowed(pdf));
    let (pdf_status, attachment, pdf_error) = match &pdf_url {
        None => ("none".to_owned(), None, None),
        Some(pdf_url) => {
            let already = duplicate
                && st
                    .backend
                    .list_attachments(id.clone())
                    .await
                    .map(|a| !a.is_empty())
                    .unwrap_or(false);
            if already {
                ("skipped_existing_attachment".to_owned(), None, None)
            } else {
                attach_captured_pdf(&st, &item, pdf_url).await
            }
        }
    };

    Ok(Json(json!({
        "id": id, "hlc": entry.hlc,
        "deep_link": deep_link(&id),
        "enriched": enriched,
        "doi": doi,
        "duplicate": duplicate,
        "matched_on": matched_on,
        "collections": item.collections,
        "tags": item.tags,
        "pdf_status": pdf_status,
        "pdf_error": pdf_error,
        "attachment": attachment,
    })))
}

/// The popup's collection picker: flat list, `parent_id` builds the
/// tree client-side.
async fn collections(State(st): State<Arc<ApiState>>) -> Result<Json<Value>, AppErr> {
    let collections = st.backend.list_collections().await?;
    Ok(Json(json!({ "collections": collections })))
}

/// The popup's tag picker: every tag with its live count.
async fn tags(State(st): State<Arc<ApiState>>) -> Result<Json<Value>, AppErr> {
    let tags = st.backend.list_tags().await?;
    Ok(Json(json!({ "tags": tags })))
}

#[derive(Debug, Deserialize, Default)]
struct SearchQ {
    query: Option<String>,
    limit: Option<usize>,
}

async fn search(
    State(st): State<Arc<ApiState>>,
    Query(q): Query<SearchQ>,
) -> Result<Json<Value>, AppErr> {
    let filter = ItemFilter {
        query: q.query,
        ..Default::default()
    };
    let limit = q.limit.unwrap_or(20).clamp(1, 50);
    let page = st.backend.list_items(None, limit, filter).await?;
    Ok(Json(json!(page)))
}

#[derive(Debug, Deserialize, Default)]
struct EventsQ {
    token: Option<String>,
}

async fn events(
    State(st): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(q): Query<EventsQ>,
) -> Result<
    Sse<impl tokio_stream::Stream<Item = Result<Event, std::io::Error>> + Send + 'static>,
    StatusCode,
> {
    // EventSource cannot set headers: accept the token as ?token= too.
    let via_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        == Some(format!("Bearer {}", st.bearer).as_str());
    if !(via_header || q.token.as_deref() == Some(st.bearer.as_str())) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let events = st
        .backend
        .subscribe()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let stream =
        events.map(|ev| Ok(Event::default().data(serde_json::to_string(&ev).unwrap_or_default())));
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

async fn get_item(
    State(st): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppErr> {
    match st.backend.get_item(id.clone()).await? {
        Some(item) if !item.deleted => Ok(Json(
            json!({"item": item, "deep_link": deep_link(&item.id)}),
        )),
        _ => Err(AppErr::not_found(format!("unknown item {id}"))),
    }
}

async fn delete_item(
    State(st): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppErr> {
    let entry = st.backend.delete_item(id.clone(), now_ms()).await?;
    Ok(Json(json!({"deleted": id, "hlc": entry.hlc})))
}

#[derive(Debug, Deserialize)]
struct ExportBody {
    ids: Vec<String>,
}

async fn export(
    State(st): State<Arc<ApiState>>,
    Json(b): Json<ExportBody>,
) -> Result<impl IntoResponse, AppErr> {
    let mut items = Vec::with_capacity(b.ids.len());
    for id in b.ids {
        match st.backend.get_item(id.clone()).await? {
            Some(item) => items.push(item),
            None => return Err(AppErr::not_found(format!("unknown item {id}"))),
        }
    }
    let bib = scholara_bib::export_biblatex(&items).map_err(AppErr::internal)?;
    Ok((
        [(header::CONTENT_TYPE, "text/x-bibtex; charset=utf-8")],
        bib,
    ))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// Random bearer token (ULID). Printed once at daemon boot when the user
/// did not supply `--bearer` / `SCHOLARA_BEARER`.
#[must_use]
pub fn random_bearer() -> String {
    ulid::Ulid::new().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn spawn_app() -> (String, String) {
        let db = std::env::temp_dir().join(format!(
            "scholara-connector-test-{}.sqlite",
            ulid::Ulid::new()
        ));
        let _ = std::fs::remove_file(&db);
        let engine = Arc::new(AppEngine::open(&db).unwrap());
        let bearer = "test-token".to_owned();
        let app = crate::app(engine, bearer.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), bearer)
    }

    fn client() -> reqwest::Client {
        reqwest::Client::new()
    }

    /// Minimal canned HTTP server for the metadata resolvers: first
    /// path-prefix match wins, else 404. Keeps tests off live network.
    async fn mock_resolver(routes: Vec<(String, String)>) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let found = routes.iter().find(|(p, _)| path.starts_with(p));
                let (status, body) = match found {
                    Some((_, b)) => ("200 OK".to_owned(), b.clone()),
                    None => ("404 Not Found".to_owned(), r#"{"error":"nope"}"#.into()),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                s.write_all(resp.as_bytes()).await.ok();
            }
        });
        format!("http://{addr}")
    }

    async fn spawn_app_with_resolvers(routes: Vec<(String, String)>) -> (String, String) {
        let (base, bearer, _engine) = spawn_app_with_engine(routes).await;
        (base, bearer)
    }

    /// Like [`spawn_app_with_resolvers`], keeping the engine handle so
    /// a test can seed collections and inspect attachments directly.
    /// Every resolver base points at the mock: no live network, ever.
    async fn spawn_app_with_engine(
        routes: Vec<(String, String)>,
    ) -> (String, String, Arc<AppEngine>) {
        let (base, bearer, engine, _mock) = spawn_app_full(routes).await;
        (base, bearer, engine)
    }

    async fn spawn_app_full(
        routes: Vec<(String, String)>,
    ) -> (String, String, Arc<AppEngine>, String) {
        let mock = mock_resolver(routes).await;
        let db = std::env::temp_dir().join(format!(
            "scholara-connector-test-{}.sqlite",
            ulid::Ulid::new()
        ));
        let _ = std::fs::remove_file(&db);
        let engine = Arc::new(AppEngine::open(&db).unwrap());
        let bearer = "test-token".to_owned();
        let app = crate::app_with_backend_and_resolvers(
            Arc::new(LocalBackend::new(engine.clone())),
            bearer.clone(),
            ResolverBases {
                crossref: mock.clone(),
                arxiv: mock.clone(),
                openalex: mock.clone(),
                open_library: mock.clone(),
                google_books: mock.clone(),
                pubmed: mock.clone(),
                unpaywall: mock.clone(),
                arxiv_pdf: mock.clone(),
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), bearer, engine, mock)
    }

    async fn save_and_get(base: &str, bearer: &str, body: Value) -> (Value, Value) {
        let c = client();
        let saved: Value = c
            .post(format!("{base}/v1/save"))
            .bearer_auth(bearer)
            .json(&body)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = saved["id"].as_str().expect("save must return an id");
        let got: Value = c
            .get(format!("{base}/v1/items/{id}"))
            .bearer_auth(bearer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        (saved, got["item"].clone())
    }

    const CROSSREF_FAKE: &str = r#"{"message":{"title":["Resolved Fake Paper"],"author":[{"given":"Jane","family":"Doe"},{"given":"John","family":"Roe"}],"type":"journal-article","DOI":"10.1000/fake","URL":"https://doi.org/10.1000/fake","published":{"date-parts":[[2020]]},"abstract":"<jats:p>Fake abstract.</jats:p>"}}"#;

    #[tokio::test]
    async fn save_with_explicit_doi_enriches_missing_fields() {
        let (base, bearer) =
            spawn_app_with_resolvers(vec![("/works/10.1000/fake".into(), CROSSREF_FAKE.into())])
                .await;
        let (saved, item) = save_and_get(
            &base,
            &bearer,
            json!({"title": "Tab Title", "url": "https://example.com/post", "doi": "10.1000/fake"}),
        )
        .await;
        assert_eq!(saved["enriched"], true);
        assert_eq!(saved["doi"], "10.1000/fake");
        assert_eq!(item["title"], "Tab Title", "submitted title wins");
        assert_eq!(item["year"], 2020);
        assert_eq!(item["doi"], "10.1000/fake");
        assert_eq!(item["abstract_text"], "Fake abstract.");
        assert_eq!(item["creators"].as_array().unwrap().len(), 2);
        assert_eq!(item["creators"][0]["family_name"], "Doe");
    }

    #[tokio::test]
    async fn save_detects_doi_and_arxiv_in_url() {
        let arxiv_xml = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><id>http://arxiv.org/abs/2101.00001v1</id><published>2021-01-04T00:00:00Z</published><title>Quantum Widgets</title><author><name>Marie Curie</name></author><summary>Widget abstract.</summary></entry></feed>"#;
        let (base, bearer) = spawn_app_with_resolvers(vec![
            ("/works/10.1000/fake".into(), CROSSREF_FAKE.into()),
            ("/query".into(), arxiv_xml.into()),
        ])
        .await;

        let (saved, item) = save_and_get(
            &base,
            &bearer,
            json!({"title": "Whatever", "url": "https://doi.org/10.1000/fake"}),
        )
        .await;
        assert_eq!(saved["enriched"], true);
        assert_eq!(item["doi"], "10.1000/fake");
        assert_eq!(item["year"], 2020);

        let (saved, item) = save_and_get(
            &base,
            &bearer,
            json!({"title": "[2101.00001] Quantum Widgets", "url": "https://arxiv.org/abs/2101.00001"}),
        )
        .await;
        assert_eq!(saved["enriched"], true);
        assert_eq!(item["year"], 2021);
        assert_eq!(item["abstract_text"], "Widget abstract.");
        assert_eq!(item["creators"][0]["family_name"], "Curie");
    }

    #[tokio::test]
    async fn save_survives_resolver_failure_unchanged() {
        // No mock routes: every resolver call 404s (offline equivalent).
        let (base, bearer) = spawn_app_with_resolvers(vec![]).await;
        let (saved, item) = save_and_get(
            &base,
            &bearer,
            json!({"title": "Offline Paper", "url": "https://doi.org/10.9999/nope", "year": 2019}),
        )
        .await;
        assert_eq!(saved["enriched"], false);
        assert_eq!(item["title"], "Offline Paper");
        assert_eq!(item["url"], "https://doi.org/10.9999/nope");
        assert_eq!(item["year"], 2019);
        assert_eq!(item["doi"], "10.9999/nope", "submitted identifier is kept");
        assert!(item["creators"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn title_less_save_resolves_from_doi_only() {
        let (base, bearer) =
            spawn_app_with_resolvers(vec![("/works/10.1000/fake".into(), CROSSREF_FAKE.into())])
                .await;
        let (saved, item) = save_and_get(
            &base,
            &bearer,
            json!({"doi": "https://doi.org/10.1000/fake"}),
        )
        .await;
        assert_eq!(saved["enriched"], true);
        assert_eq!(item["title"], "Resolved Fake Paper");
        assert_eq!(item["year"], 2020);

        // No title and nothing resolvable is still a 400, never a junk save.
        let c = client();
        for body in [json!({}), json!({"doi": "10.9999/nope"})] {
            let r = c
                .post(format!("{base}/v1/save"))
                .bearer_auth(&bearer)
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::BAD_REQUEST, "body {body}");
        }
    }

    #[tokio::test]
    async fn cors_preflight_is_answered_without_bearer() {
        let (base, _bearer) = spawn_app().await;
        let c = client();
        // A browser preflight carries Origin + Access-Control-Request-Method
        // but NO Authorization header. `CorsLayer` is the outermost layer, so
        // it must answer the preflight instead of `check_bearer` 401-ing it.
        let r = c
            .request(reqwest::Method::OPTIONS, format!("{base}/v1/search"))
            .header("Origin", "https://example.com")
            .header("Access-Control-Request-Method", "GET")
            .send()
            .await
            .unwrap();
        assert_ne!(
            r.status(),
            StatusCode::UNAUTHORIZED,
            "CORS preflight must not be rejected by the bearer check"
        );
        assert!(
            r.status().is_success(),
            "preflight should succeed, got {}",
            r.status()
        );
        let allow_origin = r
            .headers()
            .get("access-control-allow-origin")
            .expect("missing access-control-allow-origin on preflight")
            .to_str()
            .unwrap();
        assert!(
            allow_origin == "*" || allow_origin == "https://example.com",
            "unexpected access-control-allow-origin: {allow_origin}"
        );
    }

    #[tokio::test]
    async fn protected_route_without_bearer_is_401() {
        let (base, _bearer) = spawn_app().await;
        let c = client();
        // Auth must NOT be weakened by the CORS layer swap: a normal GET on a
        // protected route without a bearer token is still rejected.
        let r = c.get(format!("{base}/v1/search")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn extension_manifest_is_valid_mv3() {
        // The files are embedded at compile time: a missing popup makes
        // this fail to build rather than shipping a broken extension.
        let manifest: Value =
            serde_json::from_str(include_str!("../extension/manifest.json")).unwrap();
        assert_eq!(manifest["manifest_version"], 3);
        assert_eq!(manifest["action"]["default_popup"], "popup.html");
        let _popup_html = include_str!("../extension/popup.html");
        let _popup_js = include_str!("../extension/popup.js");
        // The popup must post to the connector's save route, bearer-first.
        assert!(_popup_js.contains("/v1/save"));
        assert!(_popup_js.contains("Authorization"));
        // …and forward the page's citation identifiers for enrichment,
        // which needs the scripting permission to read meta tags.
        assert!(_popup_js.contains("citation_doi"));
        assert!(_popup_js.contains("citation_arxiv_id"));
        assert!(_popup_js.contains("citation_pdf_url"));
        assert!(_popup_js.contains("application/ld+json"));
        assert!(_popup_js.contains("/v1/collections"));
        assert!(_popup_js.contains("/v1/tags"));
        assert!(_popup_js.contains("collection_id"));
        assert!(
            manifest["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p == "scripting"),
            "popup meta-tag reads need the scripting permission"
        );
    }

    #[tokio::test]
    async fn health_is_public_save_needs_bearer() {
        let (base, _) = spawn_app().await;
        let c = client();
        let h: Value = c
            .get(format!("{base}/health"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(h["ok"], true);

        let r = c
            .post(format!("{base}/v1/save"))
            .json(&json!({"title": "x"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn save_search_roundtrip() {
        let (base, bearer) = spawn_app().await;
        let c = client();
        let saved: Value = c
            .post(format!("{base}/v1/save"))
            .bearer_auth(&bearer)
            .json(&json!({"title": "Bridge Paper", "year": 2024}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            saved["deep_link"]
                .as_str()
                .unwrap()
                .starts_with("scholara://item/")
        );

        let page: Value = c
            .get(format!("{base}/v1/search"))
            .bearer_auth(&bearer)
            .query(&[("query", "bridge")])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn events_stream_gets_upsert() {
        let (base, bearer) = spawn_app().await;
        let c = client();
        // Open the SSE stream first, then trigger a save.
        let mut stream = c
            .get(format!("{base}/v1/events"))
            .bearer_auth(&bearer)
            .send()
            .await
            .unwrap()
            .bytes_stream();
        use tokio_stream::StreamExt as _;
        c.post(format!("{base}/v1/save"))
            .bearer_auth(&bearer)
            .json(&json!({"title": "Live Paper"}))
            .send()
            .await
            .unwrap();
        let fut = async {
            while let Some(res) = stream.next().await {
                let chunk = res.unwrap();
                let text = String::from_utf8_lossy(&chunk);
                for line in text.lines() {
                    if let Some(data) = line.strip_prefix("data:") {
                        let v: Value = serde_json::from_str(data.trim()).unwrap();
                        if v["kind"] == "item.upserted" {
                            return true;
                        }
                    }
                }
            }
            false
        };
        let seen = tokio::time::timeout(std::time::Duration::from_secs(10), fut)
            .await
            .unwrap();
        assert!(seen, "no item.upserted event on SSE stream");
    }

    #[tokio::test]
    async fn shell_serves_with_token_injected() {
        let (base, bearer) = spawn_app().await;
        let c = client();
        let html = c
            .get(format!("{base}/"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(html.contains("Scholara"), "shell missing title");
        assert!(
            !html.contains("{{SCHOLARA_TOKEN}}"),
            "token placeholder leaked"
        );
        assert!(html.contains(&bearer), "token not injected");
        let js = c.get(format!("{base}/app.js")).send().await.unwrap();
        assert!(
            js.headers()["content-type"]
                .to_str()
                .unwrap()
                .contains("javascript")
        );
        // No auth needed for the shell, but the API stays locked.
        let anon = c.get(format!("{base}/v1/search")).send().await.unwrap();
        assert_eq!(anon.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn item_get_delete_export_roundtrip() {
        let (base, bearer) = spawn_app().await;
        let c = client();
        let saved: Value = c
            .post(format!("{base}/v1/save"))
            .bearer_auth(&bearer)
            .json(&json!({"title": "Roundtrip Paper", "year": 2023}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = saved["id"].as_str().unwrap();

        let got: Value = c
            .get(format!("{base}/v1/items/{id}"))
            .bearer_auth(&bearer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(got["item"]["title"], "Roundtrip Paper");

        let bib = c
            .post(format!("{base}/v1/export"))
            .bearer_auth(&bearer)
            .json(&json!({"ids": [id]}))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(bib.contains("Roundtrip Paper"));

        let del: Value = c
            .delete(format!("{base}/v1/items/{id}"))
            .bearer_auth(&bearer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(del["deleted"], id);

        let gone = c
            .get(format!("{base}/v1/items/{id}"))
            .bearer_auth(&bearer)
            .send()
            .await
            .unwrap();
        assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn embedded_citation_payload_maps_and_enrichment_fills_only_missing() {
        let (base, bearer) =
            spawn_app_with_resolvers(vec![("/works/10.1000/fake".into(), CROSSREF_FAKE.into())])
                .await;
        let (saved, item) = save_and_get(
            &base,
            &bearer,
            json!({
                "title": "Deep Fake Widgets",
                "url": "https://journal.example/articles/1",
                "embedded": {"citation": {
                    "title": "Deep Fake Widgets",
                    "authors": ["Smith, Ann", "Bob Jones"],
                    "date": "2024-03-15",
                    "journal_title": "Journal of Fake Widgets",
                    "volume": "12", "issue": "3",
                    "firstpage": "101", "lastpage": "120",
                    "publisher": "Fake Press",
                    "isbn": "9780134685991", "issn": "1234-5678",
                    "doi": "10.1000/fake",
                    "keywords": ["widgets"]
                }}
            }),
        )
        .await;
        assert_eq!(saved["enriched"], true);
        assert_eq!(saved["duplicate"], false);
        assert_eq!(item["item_type"], "journal_article");
        assert_eq!(item["year"], 2024, "captured date wins over CrossRef 2020");
        assert_eq!(item["container_title"], "Journal of Fake Widgets");
        assert_eq!(item["volume"], "12");
        assert_eq!(item["issue"], "3");
        assert_eq!(item["pages"], "101-120");
        assert_eq!(item["publisher"], "Fake Press");
        assert_eq!(item["isbn"], "9780134685991");
        assert_eq!(item["issn"], "1234-5678");
        assert_eq!(item["doi"], "10.1000/fake");
        assert_eq!(item["creators"].as_array().unwrap().len(), 2);
        assert_eq!(item["creators"][0]["family_name"], "Smith");
        assert_eq!(item["tags"], json!(["widgets"]), "keywords become tags");
        assert_eq!(
            item["abstract_text"], "Fake abstract.",
            "enrichment fills the one field the page left missing"
        );
    }

    #[tokio::test]
    async fn json_ld_dc_and_sparse_og_payloads_map() {
        // No mock routes: identifier resolution 404s, captures stand.
        let (base, bearer) = spawn_app_with_resolvers(vec![]).await;

        let (_, item) = save_and_get(
            &base,
            &bearer,
            json!({
                "url": "https://example.org/linked",
                "embedded": {"json_ld": {
                    "@type": "ScholarlyArticle", "headline": "Linked Fake Data",
                    "author": [{"givenName": "Ada", "familyName": "Lovelace"}],
                    "datePublished": "2023-11-02",
                    "isPartOf": {"name": "Fake Annals", "volumeNumber": "7"},
                    "identifier": {"propertyID": "doi", "value": "10.5555/linked"}
                }}
            }),
        )
        .await;
        assert_eq!(
            item["title"], "Linked Fake Data",
            "capture supplies the title"
        );
        assert_eq!(item["creators"][0]["family_name"], "Lovelace");
        assert_eq!(item["year"], 2023);
        assert_eq!(item["container_title"], "Fake Annals");
        assert_eq!(item["volume"], "7");
        assert_eq!(item["doi"], "10.5555/linked");

        let (_, item) = save_and_get(
            &base,
            &bearer,
            json!({
                "url": "https://example.org/core",
                "embedded": {"dublin_core": {
                    "title": "Core Fake Studies",
                    "creator": ["Hopper, Grace"],
                    "date": "2022", "publisher": "Core Press",
                    "source": "Fake Core Review",
                    "identifier": ["doi:10.7777/core"],
                    "subject": ["compilers"], "type": "journal article"
                }}
            }),
        )
        .await;
        assert_eq!(item["title"], "Core Fake Studies");
        assert_eq!(item["creators"][0]["family_name"], "Hopper");
        assert_eq!(item["publisher"], "Core Press");
        assert_eq!(item["container_title"], "Fake Core Review");
        assert_eq!(item["doi"], "10.7777/core");
        assert_eq!(item["tags"], json!(["compilers"]));

        let (_, item) = save_and_get(
            &base,
            &bearer,
            json!({
                "title": "A Fake Blog Post",
                "url": "https://blog.example/post",
                "embedded": {"open_graph": {
                    "title": "A Fake Blog Post",
                    "description": "Just a post.",
                    "type": "article",
                    "site_name": "Fake Blog",
                    "published_time": "2025-01-20T10:00:00Z"
                }}
            }),
        )
        .await;
        assert_eq!(item["item_type"], "web_page");
        assert_eq!(item["abstract_text"], "Just a post.");
        assert_eq!(item["year"], 2025);
        assert_eq!(item["container_title"], "Fake Blog");
    }

    #[tokio::test]
    async fn pubmed_url_rule_resolves_pmid() {
        let pubmed = r#"{"result":{"12345678":{"title":"Clinical Fake Trial.","authors":[{"name":"Smith A"}],"fulljournalname":"Fake Medicine","volume":"9","issue":"1","pages":"1-9","pubdate":"2024 Jan","elocationid":"doi: 10.3333/clinical"}}}"#;
        let (base, bearer) =
            spawn_app_with_resolvers(vec![("/esummary.fcgi".into(), pubmed.into())]).await;
        let (saved, item) = save_and_get(
            &base,
            &bearer,
            json!({"title": "Clinical Fake Trial - PubMed",
                   "url": "https://pubmed.ncbi.nlm.nih.gov/12345678/"}),
        )
        .await;
        assert_eq!(saved["enriched"], true);
        assert_eq!(item["pmid"], "12345678");
        assert_eq!(item["container_title"], "Fake Medicine");
        assert_eq!(item["item_type"], "journal_article");
    }

    #[tokio::test]
    async fn captured_pdf_attaches_and_failure_never_loses_save() {
        let (base, bearer, engine, mock_origin) = spawn_app_full(vec![
            ("/paper.pdf".into(), "%PDF-1.7 fake captured paper".into()),
            ("/landing".into(), "<html>paywall</html>".into()),
        ])
        .await;
        // The mock's own origin stands in for the journal site, so a
        // site-relative citation_pdf_url resolves onto it.
        let (saved, item) = save_and_get(
            &base,
            &bearer,
            json!({
                "title": "Paper With PDF",
                "url": format!("{mock_origin}/article"),
                "embedded": {"citation": {
                    "title": "Paper With PDF",
                    "authors": ["Doe, Jane"],
                    "pdf_url": "/paper.pdf"
                }}
            }),
        )
        .await;
        assert_eq!(saved["pdf_status"], "attached");
        assert_eq!(saved["attachment"]["filename"], "paper.pdf");
        let attachments = engine
            .list_attachments(item["id"].as_str().unwrap())
            .unwrap();
        assert_eq!(attachments.len(), 1);
        assert!(attachments[0].downloaded);

        // A paywall landing page answering 200 with HTML fails the
        // %PDF- check; the metadata save still lands.
        let (saved, item) = save_and_get(
            &base,
            &bearer,
            json!({
                "title": "Paper Behind Paywall",
                "url": format!("{mock_origin}/article2"),
                "pdf_url": format!("{mock_origin}/landing")
            }),
        )
        .await;
        assert_eq!(saved["pdf_status"], "failed");
        assert!(saved["pdf_error"].as_str().unwrap().contains("not a PDF"));
        assert_eq!(item["title"], "Paper Behind Paywall");
    }

    #[tokio::test]
    async fn collection_tag_filing_picker_endpoints_and_auth() {
        let (base, bearer, engine) = spawn_app_with_engine(vec![]).await;
        let collection_id = ulid::Ulid::new().to_string();
        engine
            .upsert_collection(
                &scholara_models::Collection {
                    id: collection_id.clone(),
                    name: "Reading".into(),
                    parent_id: None,
                },
                now_ms(),
            )
            .unwrap();
        let c = client();

        // Picker endpoints are bearer-protected like every /v1 route.
        for route in ["/v1/collections", "/v1/tags"] {
            let r = c.get(format!("{base}{route}")).send().await.unwrap();
            assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{route}");
        }
        let cols: Value = c
            .get(format!("{base}/v1/collections"))
            .bearer_auth(&bearer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cols["collections"][0]["name"], "Reading");
        assert_eq!(cols["collections"][0]["id"], collection_id);

        let (saved, item) = save_and_get(
            &base,
            &bearer,
            json!({
                "title": "Filed Paper",
                "collection_id": collection_id,
                "tags": ["widgets", "To Read", "widgets"]
            }),
        )
        .await;
        assert_eq!(saved["collections"], json!([collection_id]));
        assert_eq!(item["collections"], json!([collection_id]));
        let mut filed_tags: Vec<&str> = item["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap())
            .collect();
        filed_tags.sort_unstable();
        assert_eq!(filed_tags, ["To Read", "widgets"]);

        let tags: Value = c
            .get(format!("{base}/v1/tags"))
            .bearer_auth(&bearer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let names: Vec<&str> = tags["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["tag"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"widgets") && names.contains(&"To Read"));

        // An unknown collection is a 400, never a silent unfiled save.
        let r = c
            .post(format!("{base}/v1/save"))
            .bearer_auth(&bearer)
            .json(&json!({"title": "Nowhere", "collection_id": "no-such-id"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn pdf_url_guard_blocks_metadata_hosts() {
        assert!(pdf_url_allowed("https://journal.example/paper.pdf"));
        assert!(pdf_url_allowed("http://127.0.0.1:8080/paper.pdf"));
        assert!(!pdf_url_allowed("file:///etc/passwd"));
        assert!(!pdf_url_allowed("http://169.254.169.254/latest/meta-data/"));
        assert!(!pdf_url_allowed("http://metadata.google.internal/"));
    }

    #[tokio::test]
    async fn duplicate_save_files_onto_existing_record() {
        let (base, bearer, engine) = spawn_app_with_engine(vec![]).await;
        let collection_id = ulid::Ulid::new().to_string();
        engine
            .upsert_collection(
                &scholara_models::Collection {
                    id: collection_id.clone(),
                    name: "Reading".into(),
                    parent_id: None,
                },
                now_ms(),
            )
            .unwrap();

        let (first, _) = save_and_get(
            &base,
            &bearer,
            json!({"title": "Same Paper", "doi": "10.1000/same", "tags": ["one"]}),
        )
        .await;
        assert_eq!(first["duplicate"], false);

        let (second, item) = save_and_get(
            &base,
            &bearer,
            json!({
                "title": "Same Paper",
                "url": "https://doi.org/10.1000/same",
                "collection_id": collection_id,
                "tags": ["two"]
            }),
        )
        .await;
        assert_eq!(second["duplicate"], true);
        assert_eq!(second["matched_on"], "doi");
        assert_eq!(second["id"], first["id"], "no second record");
        assert_eq!(item["collections"], json!([collection_id]));
        let mut tags: Vec<&str> = item["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap())
            .collect();
        tags.sort_unstable();
        assert_eq!(tags, ["one", "two"], "tags union onto the existing record");

        let page: Value = client()
            .get(format!("{base}/v1/search"))
            .bearer_auth(&bearer)
            .query(&[("query", "same paper")])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
    }
}
