//! Browser/Word bridge: axum on 127.0.0.1 (Spec 05).
//!
//! `GET /health` is public. Everything under `/v1/*` needs
//! `Authorization: Bearer <token>` (permissive CORS: the token, not the
//! origin, is the trust boundary — the loopback server is reachable by any
//! local page, so keep the token secret and random).
//!
//! - `POST /v1/save` — one-click paper save `{title, url?, item_type?, year?}`
//! - `GET /v1/search?query=&limit=` — keyset page as JSON
//! - `GET /v1/events` — Server-Sent Events of `DomainEvent`s (live UI updates)

use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::sse::{Event, KeepAlive},
    response::{IntoResponse, Response, Sse},
    routing::{get, post},
};
use scholara_core::AppEngine;
use scholara_models::{Item, ItemFilter, ItemType};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio_stream::StreamExt;
use tower_http::cors::CorsLayer;

/// Shared API state.
#[derive(Clone)]
pub struct ApiState {
    engine: Arc<AppEngine>,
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

/// Build the router. `bearer` is the exact token clients must present.
pub fn app(engine: Arc<AppEngine>, bearer: String) -> Router {
    let state = Arc::new(ApiState { engine, bearer });
    let protected = Router::new()
        .route("/v1/save", post(save))
        .route("/v1/search", get(search))
        .route("/v1/events", get(events))
        .layer(CorsLayer::permissive())
        .layer(middleware::from_fn_with_state(state.clone(), check_bearer))
        .with_state(state);
    Router::new().route("/health", get(health)).merge(protected)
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
    let entry = st.engine.upsert_item(&item).map_err(AppErr::internal)?;
    Ok(Json(json!({
        "id": item.id, "hlc": entry.hlc,
        "deep_link": format!("scholara://item/{}", item.id),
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
    let page = st
        .engine
        .list_items(None, q.limit.unwrap_or(20).clamp(1, 50), &filter)
        .map_err(AppErr::internal)?;
    Ok(Json(json!(page)))
}

async fn events(
    State(st): State<Arc<ApiState>>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, std::io::Error>> + Send + 'static> {
    let rx = st.engine.subscribe();
    let stream = tokio_stream::wrappers::BroadcastStream::new(rx).filter_map(|r| match r {
        Ok(ev) => Some(Ok(
            Event::default().data(serde_json::to_string(&ev).unwrap_or_default())
        )),
        Err(_) => None, // lagged: skip, keep the stream alive
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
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
}
