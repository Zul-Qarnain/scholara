//! Browser/Word bridge: axum on 127.0.0.1 (Spec 05).
//!
//! Serves the clickable web app (`/`, static shell) plus the JSON API.
//! `GET /health`, `/`, `/app.js`, `/style.css`, `/logo.svg` are public.
//! Everything under `/v1/*` needs `Authorization: Bearer <token>` (or
//! `?token=` for `EventSource`, which cannot set headers).
//!
//! - `POST /v1/save` — one-click paper save `{title, url?, item_type?, year?}`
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
/// must present.
pub fn app_with_backend(backend: Arc<dyn LibraryBackend>, bearer: String) -> Router {
    let state = Arc::new(ApiState { backend, bearer });
    let protected = Router::new()
        .route("/v1/save", post(save))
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
    title: String,
    url: Option<String>,
    item_type: Option<String>,
    year: Option<i32>,
}

async fn save(
    State(st): State<Arc<ApiState>>,
    Json(b): Json<SaveBody>,
) -> Result<Json<Value>, AppErr> {
    let title = b.title.trim().to_owned();
    if title.is_empty() {
        return Err(AppErr::bad("title must not be empty"));
    }
    let item_type = b
        .item_type
        .as_deref()
        .map(|s| {
            s.parse()
                .unwrap_or(ItemType::Other(format!("connector:{s}")))
        })
        .unwrap_or(ItemType::WebPage);
    let mut item = Item::new(item_type, title, now_ms()).map_err(|e| AppErr::bad(e.to_string()))?;
    item.url = b.url;
    item.year = b.year;
    let id = item.id.clone();
    let entry = st.backend.upsert_item(item).await?;
    Ok(Json(json!({
        "id": id, "hlc": entry.hlc,
        "deep_link": deep_link(&id),
    })))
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
}
