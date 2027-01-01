//! Length-prefixed JSON-RPC 2.0 over a local socket (+ `DomainEvent` pushes).
//!
//! Cross-platform transport via `interprocess`: Unix domain socket on Unix,
//! named pipe on Windows (Spec 03).
//!
//! Frame: `u32` little-endian length + UTF-8 JSON (cap 64 MiB). Methods:
//! `library.list`, `library.upsert`, `library.get_item`, `library.delete`,
//! `library.trash`, `library.restore`, `library.delete_permanent`,
//! `library.collections.upsert`, `library.collections.delete`,
//! `library.duplicates`, `library.annotation.upsert`, `library.annotations.list`, `library.item_chunks`,
//! `library.favorite.set`, `library.note.upsert`, `library.note.delete`,
//! `library.attachment.add`, `library.attachment.delete`,
//! `library.collections.list`, `library.tags.list`,
//! `library.duplicates.check`, `library.attachments.list`,
//! `library.annotation.delete`,
//! `library.add_by_identifier`, `library.add_pdf`,
//! `library.sync.run`, `library.sync.test`, `library.subscribe` (after the ack, the
//! server streams `{"jsonrpc":"2.0","method":"event","params":{...}}`
//! until disconnect). `Client` is reused by `scholara-cli` and tests.
//!
//! Every method that touches SQLite runs its database work on the blocking
//! pool (`tokio::task::spawn_blocking`) — AGENTS.md: never block a Tokio
//! worker thread on SQLite.

pub mod backend;

use interprocess::local_socket::{
    ListenerOptions, Name,
    tokio::{Stream, prelude::*},
};
// Unix domain sockets and Windows named pipes need different name types, so
// each import is only used on the platform it belongs to.
#[cfg(unix)]
use interprocess::local_socket::{GenericFilePath, ToFsName};
#[cfg(not(unix))]
use interprocess::local_socket::{GenericNamespaced, ToNsName};
use scholara_core::AppEngine;
use scholara_models::{
    Annotation, Collection, DomainEvent, Item, ItemFilter, ItemSort, Note, SavedSearch,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Max frame body: 64 MiB.
const MAX_FRAME: u32 = 64 * 1024 * 1024;

/// IPC errors.
#[derive(Debug, Error)]
pub enum IpcError {
    /// Transport IO.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Malformed frame or JSON.
    #[error("protocol: {0}")]
    Protocol(String),
    /// JSON encode/decode.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// RPC-level error from the peer.
    #[error("rpc {code}: {message}")]
    Rpc { code: i64, message: String },
}

/// JSON-RPC 2.0 request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcRequest {
    pub jsonrpc: String,
    pub id: Value,
    pub method: String,
    pub params: Value,
}

/// JSON-RPC 2.0 error object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

/// JSON-RPC 2.0 response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcResponse {
    pub jsonrpc: String,
    pub id: Value,
    /// The result value.
    ///
    /// `deserialize_with = "deserialize_some"` is essential: a plain
    /// `Option<Value>` deserializes a JSON `null` into `None`, which makes a
    /// legitimate `null` result (e.g. "no such item") look like a missing
    /// envelope and fail the client with "bad response envelope".
    #[serde(default, deserialize_with = "deserialize_some")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

/// Deserialize a possibly-null value into `Some(value)` — keeps an explicit
/// JSON `null` distinguishable from an absent field.
fn deserialize_some<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}

async fn write_frame(w: &mut (impl AsyncWriteExt + Unpin), body: &[u8]) -> Result<(), IpcError> {
    if body.len() > MAX_FRAME as usize {
        return Err(IpcError::Protocol("frame too large".into()));
    }
    w.write_u32_le(body.len() as u32).await?;
    w.write_all(body).await?;
    w.flush().await?;
    Ok(())
}

async fn read_frame(r: &mut (impl AsyncReadExt + Unpin)) -> Result<Vec<u8>, IpcError> {
    let len = r.read_u32_le().await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            IpcError::Protocol("eof".into())
        } else {
            IpcError::Io(e)
        }
    })?;
    if len > MAX_FRAME {
        return Err(IpcError::Protocol("frame too large".into()));
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf).await?;
    Ok(buf)
}

/// Persistent client: reused for request/response + event streams.
pub struct Client {
    reader: tokio::io::ReadHalf<Stream>,
    writer: tokio::io::WriteHalf<Stream>,
    next_id: i64,
}

impl Client {
    /// Connect to a serving socket (named pipe on Windows).
    pub async fn connect(sock: &Path) -> Result<Self, IpcError> {
        let stream = Stream::connect(endpoint_name(sock)?).await?;
        let (reader, writer) = tokio::io::split(stream);
        Ok(Self {
            reader,
            writer,
            next_id: 1,
        })
    }

    /// Send one request, read one response (or error).
    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, IpcError> {
        let id = Value::from(self.next_id);
        self.next_id += 1;
        let req = RpcRequest {
            jsonrpc: "2.0".into(),
            id: id.clone(),
            method: method.into(),
            params,
        };
        write_frame(&mut self.writer, &serde_json::to_vec(&req)?).await?;
        let body = read_frame(&mut self.reader).await?;
        let resp: RpcResponse = serde_json::from_slice(&body)?;
        match (resp.result, resp.error) {
            (Some(v), None) => Ok(v),
            (None, Some(e)) => Err(IpcError::Rpc {
                code: e.code,
                message: e.message,
            }),
            _ => Err(IpcError::Protocol("bad response envelope".into())),
        }
    }

    /// Read the next unsolicited frame (event stream after `library.subscribe`).
    pub async fn next_frame(&mut self) -> Result<Value, IpcError> {
        let body = read_frame(&mut self.reader).await?;
        Ok(serde_json::from_slice(&body)?)
    }
}

fn ok(id: &Value, result: Value) -> Vec<u8> {
    serde_json::to_vec(&RpcResponse {
        jsonrpc: "2.0".into(),
        id: id.clone(),
        result: Some(result),
        error: None,
    })
    .expect("response serializes")
}

fn err(id: &Value, code: i64, message: String) -> Vec<u8> {
    serde_json::to_vec(&RpcResponse {
        jsonrpc: "2.0".into(),
        id: id.clone(),
        result: None,
        error: Some(RpcError { code, message }),
    })
    .expect("response serializes")
}

fn bad_params(id: &Value, what: &str) -> Vec<u8> {
    err(id, -32602, format!("invalid params: {what}"))
}

/// Wall-clock milliseconds — the fallback stamp for a client that sends no
/// `now_millis` of its own.
fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

async fn handle_conn(stream: Stream, engine: Arc<AppEngine>) -> Result<(), IpcError> {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut subscribed: Option<tokio::sync::broadcast::Receiver<DomainEvent>> = None;
    loop {
        tokio::select! {
            biased;
            frame = read_frame(&mut reader), if subscribed.is_none() => {
                let body = frame?;
                // A body that is not valid JSON has no id to answer with,
                // but the client still deserves a JSON-RPC parse error
                // instead of a connection that silently disappears.
                let req: RpcRequest = match serde_json::from_slice(&body) {
                    Ok(req) => req,
                    Err(e) => {
                        let b = err(&Value::Null, -32700, format!("bad request: {e}"));
                        write_frame(&mut writer, &b).await?;
                        continue;
                    }
                };
                if req.jsonrpc != "2.0" {
                    let b = err(&req.id, -32600, "jsonrpc must be 2.0".into());
                    write_frame(&mut writer, &b).await?;
                    continue;
                }
                // `library.subscribe` changes the connection state, so it is
                // answered here; every other method builds its frame in
                // `handle_request`.
                if req.method == "library.subscribe" {
                    subscribed = Some(engine.subscribe());
                    let b = ok(&req.id, serde_json::json!({"subscribed": true}));
                    write_frame(&mut writer, &b).await?;
                    continue;
                }
                let b = match handle_request(&req, &engine).await {
                    Ok(b) => b,
                    // A request the daemon cannot fulfil gets an error frame
                    // and the connection stays open for the next one. Only a
                    // transport failure ends the connection.
                    Err(IpcError::Io(e)) => return Err(e.into()),
                    Err(e) => err(&req.id, -32000, e.to_string()),
                };
                write_frame(&mut writer, &b).await?;
            }
            ev = async { subscribed.as_mut().expect("guarded").recv().await }, if subscribed.is_some() => {
                match ev {
                    Ok(event) => {
                        let notif = serde_json::json!({"jsonrpc": "2.0", "method": "event", "params": event});
                        let body = serde_json::to_vec(&notif)?;
                        if write_frame(&mut writer, &body).await.is_err() { return Ok(()); }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                }
            }
        }
    }
}

/// Response frame for one request.
///
/// Every method that touches SQLite runs its database work on the blocking
/// pool (AGENTS.md: never block a Tokio worker thread on SQLite); the
/// caller writes the returned frame.
async fn handle_request(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    match req.method.as_str() {
        "library.list"
        | "library.upsert"
        | "library.get_item"
        | "library.delete"
        | "library.collections.upsert"
        | "library.annotation.upsert"
        | "library.annotations.list"
        | "library.item_chunks" => library_frame(req, engine).await,
        "library.favorite.set" => favorite_set_frame(req, engine).await,
        "library.collections.delete" => collection_delete_frame(req, engine).await,
        "library.duplicates" => duplicates_frame(req, engine).await,
        "library.duplicates.merge" => duplicates_merge_frame(req, engine).await,
        "library.trash"
        | "library.restore"
        | "library.delete_permanent"
        | "library.trash.empty" => trash_frame(req, engine).await,
        "library.zotero.import" => zotero_import_frame(req, engine).await,
        "library.note.upsert" => note_upsert_frame(req, engine).await,
        "library.note.delete" => note_delete_frame(req, engine).await,
        "library.collections.list"
        | "library.tags.list"
        | "library.duplicates.check"
        | "library.attachments.list" => capture_frame(req, engine).await,
        "library.attachment.add" => attachment_add_frame(req, engine).await,
        "library.attachment.delete" => attachment_delete_frame(req, engine).await,
        "library.annotation.delete" => annotation_delete_frame(req, engine).await,
        "library.add_by_identifier" => add_by_identifier_frame(req, engine).await,
        "library.add_pdf" => add_pdf_frame(req, engine).await,
        "library.saved_searches.list"
        | "library.saved_searches.upsert"
        | "library.saved_searches.delete"
        | "library.saved_searches.items" => saved_search_frame(req, engine).await,
        "library.item.update" => item_update_frame(req, engine).await,
        "library.reading.set" | "library.reading.set_page" => reading_frame(req, engine).await,
        "library.feeds.list"
        | "library.feeds.add"
        | "library.feeds.delete"
        | "library.feeds.refresh" => feed_frame(req, engine).await,
        "library.related.list" | "library.related.link" | "library.related.unlink" => {
            related_frame(req, engine).await
        }
        "library.retraction.check" | "library.retraction.check_all" => {
            retraction_frame(req, engine).await
        }
        "library.tags.update" | "library.tags.delete" | "library.item.tags.set" => {
            tag_frame(req, engine).await
        }
        "library.search.full_text" | "library.index.run" => full_text_frame(req, engine).await,
        "library.backup.create" | "library.backup.restore" => backup_frame(req, engine).await,
        "library.delete_many" => delete_many_frame(req, engine).await,
        "library.sync.run" => sync_run_frame(req, engine).await,
        "library.sync.test" => sync_test_frame(req).await,
        _ => Ok(err(
            &req.id,
            -32601,
            format!("unknown method {}", req.method),
        )),
    }
}

/// Response frame for the core library methods: items, collections and
/// annotations.
async fn library_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    match req.method.as_str() {
        "library.list" => {
            let cursor: Option<String> = req
                .params
                .get("cursor")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            let limit: usize = req
                .params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50) as usize;
            let filter: ItemFilter = req
                .params
                .get("filter")
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()?
                .unwrap_or_default();
            Ok(match engine.list_items(cursor.as_deref(), limit, &filter) {
                Ok(page) => ok(&req.id, serde_json::to_value(page)?),
                Err(e) => err(&req.id, -32000, e.to_string()),
            })
        }
        "library.upsert" => {
            let Some(item_v) = req.params.get("item") else {
                return Ok(bad_params(&req.id, "missing item"));
            };
            let item: Item = serde_json::from_value(item_v.clone())
                .map_err(|e| IpcError::Protocol(format!("bad item: {e}")))?;
            Ok(match engine.upsert_item(&item) {
                Ok(entry) => ok(&req.id, serde_json::to_value(entry)?),
                Err(e) => err(&req.id, -32000, e.to_string()),
            })
        }
        "library.get_item" => {
            let Some(id) = req.params.get("id").and_then(Value::as_str) else {
                return Ok(bad_params(&req.id, "need id"));
            };
            Ok(match engine.get_item(id) {
                Ok(item) => ok(&req.id, serde_json::to_value(item)?),
                Err(e) => err(&req.id, -32000, e.to_string()),
            })
        }
        "library.item_chunks" => {
            let Some(id) = req.params.get("id").and_then(Value::as_str) else {
                return Ok(bad_params(&req.id, "need id"));
            };
            Ok(match engine.item_chunks(id) {
                Ok(chunks) => ok(&req.id, serde_json::json!({ "chunks": chunks })),
                Err(e) => err(&req.id, -32000, e.to_string()),
            })
        }
        "library.delete" => {
            let (Some(id), Some(now)) = (
                req.params.get("id").and_then(Value::as_str),
                req.params.get("now_millis").and_then(Value::as_i64),
            ) else {
                return Ok(bad_params(&req.id, "need id + now_millis"));
            };
            Ok(match engine.delete_item(id, now) {
                Ok(entry) => ok(&req.id, serde_json::to_value(entry)?),
                Err(e) => err(&req.id, -32000, e.to_string()),
            })
        }
        "library.collections.upsert" => {
            let (Some(col_v), Some(now)) = (
                req.params.get("collection"),
                req.params.get("now_millis").and_then(Value::as_i64),
            ) else {
                return Ok(bad_params(&req.id, "need collection + now_millis"));
            };
            let col: Collection = serde_json::from_value(col_v.clone())
                .map_err(|e| IpcError::Protocol(format!("bad collection: {e}")))?;
            Ok(match engine.upsert_collection(&col, now) {
                Ok(entry) => ok(&req.id, serde_json::to_value(entry)?),
                Err(e) => err(&req.id, -32000, e.to_string()),
            })
        }
        "library.annotation.upsert" => {
            let (Some(ann_v), Some(now)) = (
                req.params.get("annotation"),
                req.params.get("now_millis").and_then(Value::as_i64),
            ) else {
                return Ok(bad_params(&req.id, "need annotation + now_millis"));
            };
            let mut ann: Annotation = serde_json::from_value(ann_v.clone())
                .map_err(|e| IpcError::Protocol(format!("bad annotation: {e}")))?;
            // The client may leave the stamps empty: the daemon owns
            // them, so fill them in from the request clock.
            if ann.created_at == 0 {
                ann.created_at = now;
            }
            if ann.updated_at == 0 {
                ann.updated_at = now;
            }
            Ok(match engine.upsert_annotation(&ann) {
                Ok(()) => ok(&req.id, serde_json::json!({"saved": true})),
                Err(e) => err(&req.id, -32000, e.to_string()),
            })
        }
        "library.annotations.list" => {
            let Some(id) = req.params.get("id").and_then(Value::as_str) else {
                return Ok(bad_params(&req.id, "need id"));
            };
            Ok(match engine.item_annotations(id) {
                Ok(anns) => ok(&req.id, serde_json::json!({ "annotations": anns })),
                Err(e) => err(&req.id, -32000, e.to_string()),
            })
        }
        _ => Ok(err(
            &req.id,
            -32601,
            format!("unknown method {}", req.method),
        )),
    }
}

/// Response frame for `library.favorite.set`.
async fn favorite_set_frame(
    req: &RpcRequest,
    engine: &Arc<AppEngine>,
) -> Result<Vec<u8>, IpcError> {
    let (Some(id), Some(favorite)) = (
        req.params.get("id").and_then(Value::as_str),
        req.params.get("favorite").and_then(Value::as_bool),
    ) else {
        return Ok(bad_params(&req.id, "need id + favorite"));
    };
    let id = id.to_owned();
    let eng = Arc::clone(engine);
    let id_arg = id.clone();
    // SQLite on the blocking pool: never block a Tokio worker (AGENTS.md).
    let res = tokio::task::spawn_blocking(move || eng.set_favorite(&id_arg, favorite)).await;
    Ok(match res {
        Ok(Ok(())) => ok(&req.id, serde_json::json!({"id": id, "favorite": favorite})),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.collections.delete`.
async fn collection_delete_frame(
    req: &RpcRequest,
    engine: &Arc<AppEngine>,
) -> Result<Vec<u8>, IpcError> {
    let (Some(id), Some(now)) = (
        req.params.get("id").and_then(Value::as_str),
        req.params.get("now_millis").and_then(Value::as_i64),
    ) else {
        return Ok(bad_params(&req.id, "need id + now_millis"));
    };
    let id = id.to_owned();
    let eng = Arc::clone(engine);
    // SQLite on the blocking pool: never block a Tokio worker (AGENTS.md).
    let res = tokio::task::spawn_blocking(move || eng.delete_collection(&id, now)).await;
    Ok(match res {
        Ok(Ok(entry)) => ok(&req.id, serde_json::to_value(entry)?),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.duplicates`.
///
/// The groups of records that look like the same paper — Zotero's
/// "duplicate items" view.
async fn duplicates_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || eng.find_duplicates()).await;
    Ok(match res {
        Ok(Ok(groups)) => ok(&req.id, serde_json::to_value(groups)?),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.duplicates.merge`: params
/// `{keep_id, drop_id, now_millis?}`, result `{item}` (the merged record).
async fn duplicates_merge_frame(
    req: &RpcRequest,
    engine: &Arc<AppEngine>,
) -> Result<Vec<u8>, IpcError> {
    let (Some(keep_id), Some(drop_id)) = (
        req.params.get("keep_id").and_then(Value::as_str),
        req.params.get("drop_id").and_then(Value::as_str),
    ) else {
        return Ok(bad_params(&req.id, "need keep_id + drop_id"));
    };
    let keep_id = keep_id.to_owned();
    let drop_id = drop_id.to_owned();
    let now = req
        .params
        .get("now_millis")
        .and_then(Value::as_i64)
        .unwrap_or_else(now_millis);
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || eng.merge_items(&keep_id, &drop_id, now)).await;
    Ok(match res {
        Ok(Ok(item)) => ok(&req.id, serde_json::json!({"item": item})),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for the trash methods.
///
/// - `library.trash` — params `{cursor?, limit?}`, result is a
///   `Page<ItemSummary>` of trashed items, most recently trashed first
///   (same envelope as `library.list`).
/// - `library.restore` — params `{id, now_millis}`, result is the
///   `OpLogEntry` of the restore op.
/// - `library.delete_permanent` — params `{id, now_millis}`, result is
///   the `OpLogEntry` of the purge op. Trash-only: a live or missing id
///   is an RPC error (`-32000`), never a silent no-op.
async fn trash_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let eng = Arc::clone(engine);
    if req.method == "library.trash" {
        let cursor: Option<String> = req
            .params
            .get("cursor")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let limit: usize = req
            .params
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(50) as usize;
        let res =
            tokio::task::spawn_blocking(move || eng.list_trashed_items(cursor.as_deref(), limit))
                .await;
        return Ok(match res {
            Ok(Ok(page)) => ok(&req.id, serde_json::to_value(page)?),
            Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
            Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
        });
    }
    if req.method == "library.trash.empty" {
        let now = req
            .params
            .get("now_millis")
            .and_then(Value::as_i64)
            .unwrap_or_else(now_millis);
        let res = tokio::task::spawn_blocking(move || eng.empty_trash(now)).await;
        return Ok(match res {
            Ok(Ok(n)) => ok(&req.id, serde_json::json!({"emptied": n})),
            Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
            Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
        });
    }
    let (Some(id), Some(now)) = (
        req.params.get("id").and_then(Value::as_str),
        req.params.get("now_millis").and_then(Value::as_i64),
    ) else {
        return Ok(bad_params(&req.id, "need id + now_millis"));
    };
    let id = id.to_owned();
    let restore = req.method == "library.restore";
    // SQLite on the blocking pool: never block a Tokio worker (AGENTS.md).
    let res = tokio::task::spawn_blocking(move || {
        if restore {
            eng.restore_item(&id, now)
        } else {
            eng.delete_item_permanent(&id, now)
        }
    })
    .await;
    Ok(match res {
        Ok(Ok(entry)) => ok(&req.id, serde_json::to_value(entry)?),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for whole-library backup/restore.
///
/// - `library.backup.create` — params `{path, settings_path?}`, result
///   is a `BackupReport`. The snapshot is taken under the writer lock.
/// - `library.backup.restore` — params `{path, settings_path?}`, result
///   is a `RestoreReport` naming the safety copies. The engine swaps
///   its own connection, so restoring while the daemon runs is the
///   safe route, not a race with it. (Not `library.restore`: that is
///   un-trashing one paper.)
///
/// `settings_path` defaults to the shared device settings file.
async fn backup_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let Some(path) = req.params.get("path").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need path"));
    };
    let path = PathBuf::from(path);
    let settings = req
        .params
        .get("settings_path")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .unwrap_or_else(scholara_core::settings_file::settings_path);
    let eng = Arc::clone(engine);
    if req.method == "library.backup.create" {
        let res =
            tokio::task::spawn_blocking(move || eng.create_backup(&path, Some(&settings))).await;
        return Ok(match res {
            Ok(Ok(report)) => ok(&req.id, serde_json::to_value(report)?),
            Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
            Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
        });
    }
    let res = tokio::task::spawn_blocking(move || eng.restore_backup(&path, Some(&settings))).await;
    Ok(match res {
        Ok(Ok(report)) => ok(&req.id, serde_json::to_value(report)?),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.delete_many`: params `{ids, now_millis}`,
/// result `{deleted: [id…], failed: [{id, error}…]}`. Each paper gets
/// its own trash op; one failure does not stop the rest.
async fn delete_many_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let Some(ids) = req.params.get("ids").and_then(Value::as_array) else {
        return Ok(bad_params(&req.id, "need ids"));
    };
    let ids: Vec<String> = ids
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let now = req
        .params
        .get("now_millis")
        .and_then(Value::as_i64)
        .unwrap_or_else(now_millis);
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || eng.delete_items(&ids, now)).await;
    Ok(match res {
        Ok((deleted, failed)) => ok(
            &req.id,
            serde_json::json!({
                "deleted": deleted,
                "failed": failed
                    .into_iter()
                    .map(|(id, error)| serde_json::json!({"id": id, "error": error}))
                    .collect::<Vec<_>>(),
            }),
        ),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.zotero.import`.
///
/// Brings a Zotero library across: the items, their creators and tags, and
/// their PDF attachments. It is the daemon's job — the app never writes to
/// `library.sqlite` — and it is heavy, so it runs on the blocking pool.
async fn zotero_import_frame(
    req: &RpcRequest,
    engine: &Arc<AppEngine>,
) -> Result<Vec<u8>, IpcError> {
    let (Some(sqlite), Some(storage)) = (
        req.params.get("zotero_sqlite").and_then(Value::as_str),
        req.params.get("zotero_storage").and_then(Value::as_str),
    ) else {
        return Ok(bad_params(&req.id, "need zotero_sqlite + zotero_storage"));
    };
    let sqlite = PathBuf::from(sqlite);
    let storage = PathBuf::from(storage);
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || eng.import_zotero(&sqlite, &storage)).await;
    Ok(match res {
        Ok(Ok(report)) => ok(&req.id, serde_json::to_value(report)?),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.note.upsert`.
async fn note_upsert_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let Some(note_v) = req.params.get("note") else {
        return Ok(bad_params(&req.id, "missing note"));
    };
    let mut note: Note = serde_json::from_value(note_v.clone())
        .map_err(|e| IpcError::Protocol(format!("bad note: {e}")))?;
    // The client may leave the stamps empty: the daemon owns them, so fill
    // them in from the request clock.
    let now = req
        .params
        .get("now_millis")
        .and_then(Value::as_i64)
        .unwrap_or_else(now_millis);
    if note.created_at == 0 {
        note.created_at = now;
    }
    if note.updated_at == 0 {
        note.updated_at = now;
    }
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || eng.upsert_note(&note)).await;
    Ok(match res {
        Ok(Ok(())) => ok(&req.id, serde_json::json!({"saved": true})),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.note.delete`: params `{id}`, result
/// `{deleted}`. The tombstone syncs through the op log.
async fn note_delete_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let Some(id) = req.params.get("id").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need id"));
    };
    let id = id.to_owned();
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || eng.delete_note(&id)).await;
    Ok(match res {
        Ok(Ok(deleted)) => ok(&req.id, serde_json::json!({"deleted": deleted})),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for the browser-capture reads: the popup's
/// collection/tag pickers, the save-time duplicate check, and an
/// item's attachments (so a re-save does not fetch a second PDF).
///
/// - `library.collections.list` — result `{collections}` (flat,
///   name order; `parent_id` builds the tree).
/// - `library.tags.list` — result `{tags}` (`TagCount` rows).
/// - `library.duplicates.check` — params `{item}`, result
///   `{duplicate: {id, title, matched_on} | null}`.
/// - `library.attachments.list` — params `{id}`, result
///   `{attachments}`.
async fn capture_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let eng = Arc::clone(engine);
    let method = req.method.clone();
    let params = req.params.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        match method.as_str() {
            "library.collections.list" => eng
                .list_collections()
                .map(|collections| serde_json::json!({ "collections": collections }))
                .map_err(|e| e.to_string()),
            "library.tags.list" => eng
                .list_tags()
                .map(|tags| serde_json::json!({ "tags": tags }))
                .map_err(|e| e.to_string()),
            "library.duplicates.check" => {
                let Some(item_v) = params.get("item") else {
                    return Err("need item".into());
                };
                let item: Item =
                    serde_json::from_value(item_v.clone()).map_err(|e| e.to_string())?;
                eng.find_existing_duplicate(&item)
                    .map(|hit| {
                        let duplicate = hit.map(|(id, title, matched_on)| {
                            serde_json::json!({
                                "id": id, "title": title, "matched_on": matched_on,
                            })
                        });
                        serde_json::json!({ "duplicate": duplicate })
                    })
                    .map_err(|e| e.to_string())
            }
            _ => {
                let Some(id) = params.get("id").and_then(Value::as_str) else {
                    return Err("need id".into());
                };
                eng.list_attachments(id)
                    .map(|attachments| serde_json::json!({ "attachments": attachments }))
                    .map_err(|e| e.to_string())
            }
        }
    })
    .await;
    Ok(match res {
        Ok(Ok(v)) => ok(&req.id, v),
        Ok(Err(e)) => err(&req.id, -32000, e),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.attachment.add`.
async fn attachment_add_frame(
    req: &RpcRequest,
    engine: &Arc<AppEngine>,
) -> Result<Vec<u8>, IpcError> {
    let (Some(item_id), Some(path)) = (
        req.params.get("item_id").and_then(Value::as_str),
        req.params.get("path").and_then(Value::as_str),
    ) else {
        return Ok(bad_params(&req.id, "need item_id + path"));
    };
    let item_id = item_id.to_owned();
    let path = PathBuf::from(path);
    let eng = Arc::clone(engine);
    // The blob ingest hashes and copies the file: keep it off the worker.
    let res = tokio::task::spawn_blocking(move || eng.attach_pdf(&item_id, &path)).await;
    Ok(match res {
        Ok(Ok(attachment)) => ok(&req.id, serde_json::json!({"attachment": attachment})),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.attachment.delete`: params `{id}`,
/// result `{deleted}`. The tombstone syncs through the op log; the
/// blob bytes stay in the append-only store.
async fn attachment_delete_frame(
    req: &RpcRequest,
    engine: &Arc<AppEngine>,
) -> Result<Vec<u8>, IpcError> {
    let Some(id) = req.params.get("id").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need id"));
    };
    let id = id.to_owned();
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || eng.delete_attachment(&id)).await;
    Ok(match res {
        Ok(Ok(deleted)) => ok(&req.id, serde_json::json!({"deleted": deleted})),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.annotation.delete`: params `{id}`,
/// result `{deleted}`. The tombstone syncs through the op log.
async fn annotation_delete_frame(
    req: &RpcRequest,
    engine: &Arc<AppEngine>,
) -> Result<Vec<u8>, IpcError> {
    let Some(id) = req.params.get("id").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need id"));
    };
    let id = id.to_owned();
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || eng.delete_annotation(&id)).await;
    Ok(match res {
        Ok(Ok(deleted)) => ok(&req.id, serde_json::json!({"deleted": deleted})),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.add_by_identifier` (magic-wand add).
///
/// Params: `{identifier, download_pdf?}`. The daemon resolves metadata
/// and the open-access PDF itself, so the single-writer rule holds and
/// the desktop app needs no network code of its own. Result is the
/// `AddIdentifierOutcome` JSON.
async fn add_by_identifier_frame(
    req: &RpcRequest,
    engine: &Arc<AppEngine>,
) -> Result<Vec<u8>, IpcError> {
    let Some(identifier) = req.params.get("identifier").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need identifier"));
    };
    let download_pdf = req
        .params
        .get("download_pdf")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    // Network resolution happens outside the db lock inside the engine;
    // awaiting here does not block other connections' frames.
    Ok(
        match engine.add_by_identifier(identifier, download_pdf).await {
            Ok(outcome) => ok(&req.id, serde_json::json!({"outcome": outcome})),
            Err(e) => err(&req.id, -32000, e.to_string()),
        },
    )
}

/// Response frame for `library.add_pdf` (dropped-PDF identification).
///
/// Params: `{path}` — a PDF file on the daemon's machine, exactly
/// like `library.attachment.add`. The daemon extracts the first
/// pages, identifies and resolves the paper, dedupes, attaches the
/// file (or saves a stub with it attached when identification
/// fails), so the single-writer rule holds. Result is the
/// `AddPdfOutcome` JSON.
async fn add_pdf_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let Some(path) = req.params.get("path").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need path"));
    };
    let path = PathBuf::from(path);
    Ok(match engine.add_pdf(&path).await {
        Ok(outcome) => ok(&req.id, serde_json::json!({"outcome": outcome})),
        Err(e) => err(&req.id, -32000, e.to_string()),
    })
}

/// Response frame for the saved-search methods.
async fn saved_search_frame(
    req: &RpcRequest,
    engine: &Arc<AppEngine>,
) -> Result<Vec<u8>, IpcError> {
    let eng = Arc::clone(engine);
    let method = req.method.clone();
    let params = req.params.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let now = params
            .get("now_millis")
            .and_then(Value::as_i64)
            .unwrap_or_else(now_millis);
        match method.as_str() {
            "library.saved_searches.list" => eng
                .saved_search_summaries()
                .map(|v| serde_json::json!({"saved_searches": v}))
                .map_err(|e| e.to_string()),
            "library.saved_searches.upsert" => {
                let Some(v) = params.get("saved_search") else {
                    return Err("need saved_search".into());
                };
                let search: SavedSearch =
                    serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
                eng.upsert_saved_search(&search, now)
                    .map(|entry| serde_json::json!({"entry": entry, "saved_search": search}))
                    .map_err(|e| e.to_string())
            }
            "library.saved_searches.delete" => {
                let Some(id) = params.get("id").and_then(Value::as_str) else {
                    return Err("need id".into());
                };
                eng.delete_saved_search(id, now)
                    .map(|entry| serde_json::json!({"entry": entry, "deleted": id}))
                    .map_err(|e| e.to_string())
            }
            _ => {
                let Some(id) = params.get("id").and_then(Value::as_str) else {
                    return Err("need id".into());
                };
                let cursor = params.get("cursor").and_then(Value::as_str);
                let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
                let sort: ItemSort = params
                    .get("sort")
                    .map(|v| serde_json::from_value(v.clone()))
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .unwrap_or_default();
                eng.saved_search_items(id, cursor, limit, sort)
                    .map(|page| serde_json::to_value(page).unwrap_or(Value::Null))
                    .map_err(|e| e.to_string())
            }
        }
    })
    .await;
    Ok(match res {
        Ok(Ok(v)) => ok(&req.id, v),
        Ok(Err(e)) => err(&req.id, -32000, e),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for reading state (status/priority/page).
async fn reading_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let Some(id) = req.params.get("id").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need id"));
    };
    let id = id.to_owned();
    let method = req.method.clone();
    let status = req
        .params
        .get("status")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let priority = req.params.get("priority").and_then(Value::as_i64);
    let page = req.params.get("page").and_then(Value::as_i64).unwrap_or(0) as i32;
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || {
        if method == "library.reading.set_page" {
            eng.set_last_read_page(&id, page)
        } else {
            eng.set_reading_state(&id, status.as_deref(), priority)
        }
    })
    .await;
    Ok(match res {
        Ok(Ok(())) => ok(&req.id, serde_json::json!({"saved": true})),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for RSS/Atom feed subscriptions.
async fn feed_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    match req.method.as_str() {
        "library.feeds.refresh" => {
            let Some(id) = req.params.get("id").and_then(Value::as_str) else {
                return Ok(bad_params(&req.id, "need id"));
            };
            return Ok(match engine.refresh_feed(id).await {
                Ok(report) => ok(&req.id, serde_json::json!({"report": report})),
                Err(e) => err(&req.id, -32000, e.to_string()),
            });
        }
        "library.feeds.list" => {
            return Ok(match engine.list_feeds() {
                Ok(feeds) => ok(&req.id, serde_json::json!({"feeds": feeds})),
                Err(e) => err(&req.id, -32000, e.to_string()),
            });
        }
        _ => {}
    }
    let method = req.method.clone();
    let params = req.params.clone();
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let now = params
            .get("now_millis")
            .and_then(Value::as_i64)
            .unwrap_or_else(now_millis);
        match method.as_str() {
            "library.feeds.add" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or("need name")?;
                let url = params
                    .get("url")
                    .and_then(Value::as_str)
                    .ok_or("need url")?;
                let collection = params.get("collection_id").and_then(Value::as_str);
                eng.add_feed(name, url, collection, now)
                    .map(|feed| serde_json::json!({"feed": feed}))
                    .map_err(|e| e.to_string())
            }
            _ => {
                let id = params.get("id").and_then(Value::as_str).ok_or("need id")?;
                eng.delete_feed(id)
                    .map(|deleted| serde_json::json!({"deleted": deleted}))
                    .map_err(|e| e.to_string())
            }
        }
    })
    .await;
    Ok(match res {
        Ok(Ok(v)) => ok(&req.id, v),
        Ok(Err(e)) => err(&req.id, -32000, e),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for related items.
async fn related_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let Some(id) = req.params.get("id").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need id"));
    };
    let id = id.to_owned();
    let other = req
        .params
        .get("other_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let method = req.method.clone();
    let now = req
        .params
        .get("now_millis")
        .and_then(Value::as_i64)
        .unwrap_or_else(now_millis);
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        match method.as_str() {
            "library.related.list" => eng
                .list_related(&id)
                .map(|items| serde_json::json!({"items": items}))
                .map_err(|e| e.to_string()),
            "library.related.link" => {
                let other = other.ok_or("need other_id")?;
                eng.link_items(&id, &other, now)
                    .map(|entry| serde_json::json!({"entry": entry}))
                    .map_err(|e| e.to_string())
            }
            _ => {
                let other = other.ok_or("need other_id")?;
                eng.unlink_items(&id, &other, now)
                    .map(|entry| serde_json::json!({"entry": entry}))
                    .map_err(|e| e.to_string())
            }
        }
    })
    .await;
    Ok(match res {
        Ok(Ok(v)) => ok(&req.id, v),
        Ok(Err(e)) => err(&req.id, -32000, e),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for CrossRef retraction/update checks.
async fn retraction_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    if req.method == "library.retraction.check_all" {
        let limit = req
            .params
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(100) as usize;
        return Ok(match engine.check_retractions(limit).await {
            Ok(report) => ok(&req.id, serde_json::json!({"report": report})),
            Err(e) => err(&req.id, -32000, e.to_string()),
        });
    }
    let Some(id) = req.params.get("id").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need id"));
    };
    Ok(match engine.check_retraction(id).await {
        Ok(result) => ok(&req.id, serde_json::json!({"result": result})),
        Err(e) => err(&req.id, -32000, e.to_string()),
    })
}

/// Response frame for `library.item.update` (inspector metadata edit).
async fn item_update_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let Some(id) = req.params.get("id").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need id"));
    };
    let Some(patch_v) = req.params.get("patch") else {
        return Ok(bad_params(&req.id, "need patch"));
    };
    let patch: scholara_models::ItemMetadataPatch =
        serde_json::from_value(patch_v.clone()).map_err(|e| IpcError::Protocol(e.to_string()))?;
    let id = id.to_owned();
    let now = req
        .params
        .get("now_millis")
        .and_then(Value::as_i64)
        .unwrap_or_else(now_millis);
    let eng = Arc::clone(engine);
    let res = tokio::task::spawn_blocking(move || eng.update_item_metadata(&id, patch, now)).await;
    Ok(match res {
        Ok(Ok(item)) => ok(&req.id, serde_json::json!({"item": item})),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for tag management. Colour key absent = keep,
/// `null` = clear, string = set.
async fn tag_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let eng = Arc::clone(engine);
    let method = req.method.clone();
    let params = req.params.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let now = params
            .get("now_millis")
            .and_then(Value::as_i64)
            .unwrap_or_else(now_millis);
        match method.as_str() {
            "library.tags.update" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Err("need name".into());
                };
                let new_name = params
                    .get("new_name")
                    .and_then(Value::as_str)
                    .unwrap_or(name);
                let color: Option<Option<&str>> = match params.get("color") {
                    None => None,
                    Some(Value::Null) => Some(None),
                    Some(v) => Some(v.as_str()),
                };
                if matches!(color, Some(None)) && params.get("color").is_some_and(|v| !v.is_null())
                {
                    return Err("color must be a string or null".into());
                }
                eng.update_tag(name, new_name, color, now)
                    .map(|o| serde_json::to_value(o).unwrap_or(Value::Null))
                    .map_err(|e| e.to_string())
            }
            "library.tags.delete" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Err("need name".into());
                };
                eng.delete_tag(name, now)
                    .map(|o| serde_json::to_value(o).unwrap_or(Value::Null))
                    .map_err(|e| e.to_string())
            }
            _ => {
                let Some(id) = params.get("id").and_then(Value::as_str) else {
                    return Err("need id".into());
                };
                let tags: Vec<String> = params
                    .get("tags")
                    .map(|v| serde_json::from_value(v.clone()))
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .unwrap_or_default();
                eng.set_item_tags(id, tags, now)
                    .map(|item| serde_json::json!({"item": item}))
                    .map_err(|e| e.to_string())
            }
        }
    })
    .await;
    Ok(match res {
        Ok(Ok(v)) => ok(&req.id, v),
        Ok(Err(e)) => err(&req.id, -32000, e),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for full-text passage search and index backfill.
async fn full_text_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let eng = Arc::clone(engine);
    let method = req.method.clone();
    let params = req.params.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        match method.as_str() {
            "library.index.run" => {
                let force = params
                    .get("force")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                eng.index_backfill(force)
                    .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
                    .map_err(|e| e.to_string())
            }
            _ => {
                let Some(query) = params.get("query").and_then(Value::as_str) else {
                    return Err("need query".into());
                };
                let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
                eng.search_full_text(query, limit)
                    .map(|hits| serde_json::json!({"hits": hits}))
                    .map_err(|e| e.to_string())
            }
        }
    })
    .await;
    Ok(match res {
        Ok(Ok(v)) => ok(&req.id, v),
        Ok(Err(e)) => err(&req.id, -32000, e),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// Response frame for `library.sync.run`.
/// Exchange the operation log with a peer or a group.
///
/// The transport decides where the ops travel:
/// * `file` (the default) — one JSONL file, handed over by hand.
/// * `folder` — a shared folder: a cloud drive, a sync folder, a mount.
/// * `git` — a Git repository, which is how a group works on a repo
///   together: the op log lives in the repo as ordinary files.
///
/// * `webdav` — a WebDAV server (Nextcloud, mod_dav…): the op log lives in
///   an `ops/` collection on the server named by `remote` (the collection
///   URL). Credentials come from `username`/`password` params, falling back
///   to `SCHOLARA_WEBDAV_USERNAME`/`SCHOLARA_WEBDAV_PASSWORD`.
/// * `s3` — an S3-compatible bucket (AWS S3, Cloudflare R2, MinIO):
///   `remote` is the endpoint, `s3_bucket`/`s3_prefix`/`s3_region`
///   name the bucket area, and the keys come from
///   `s3_access_key_id`/`s3_secret_access_key` params (the CLI fills
///   them from its environment) falling back to the daemon's
///   `SCHOLARA_S3_*`/`AWS_*` environment. Keys are never stored.
///
/// The params are `transport`, `path` (the file, the folder, or the local
/// clone), `remote` (the Git URL or the WebDAV collection URL) and `branch`
/// (the Git branch).
async fn sync_run_frame(req: &RpcRequest, engine: &Arc<AppEngine>) -> Result<Vec<u8>, IpcError> {
    let Some(path) = req.params.get("path").and_then(Value::as_str) else {
        return Ok(bad_params(&req.id, "need path"));
    };
    let path = PathBuf::from(path);
    let transport = req
        .params
        .get("transport")
        .and_then(Value::as_str)
        .unwrap_or("file")
        .to_string();
    let remote = req
        .params
        .get("remote")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let branch = req
        .params
        .get("branch")
        .and_then(Value::as_str)
        .unwrap_or("main")
        .to_string();
    if transport == "git" && remote.trim().is_empty() {
        return Ok(bad_params(&req.id, "the git transport needs a remote"));
    }
    if transport == "webdav" && remote.trim().is_empty() {
        return Ok(bad_params(
            &req.id,
            "the webdav transport needs a remote (the collection URL)",
        ));
    }
    // WebDAV credentials: explicit params win, the daemon's environment is
    // the fallback (the app auto-spawns the daemon, so its env is the app's).
    // An empty param counts as unset — the CLI always sends both keys, with
    // empty strings when its own env has none, and that must not shadow the
    // daemon's environment.
    let username = req
        .params
        .get("username")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| std::env::var("SCHOLARA_WEBDAV_USERNAME").unwrap_or_default());
    let password = req
        .params
        .get("password")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| std::env::var("SCHOLARA_WEBDAV_PASSWORD").unwrap_or_default());
    let s3_config = s3_config_from_params(req, &remote);
    let eng = Arc::clone(engine);
    let kind = transport.clone();
    // The op log is read and written on the blocking pool.
    let res = tokio::task::spawn_blocking(move || match kind.as_str() {
        "folder" => eng.sync_transport(&scholara_sync::FolderTransport::new(path)),
        "git" => eng.sync_transport(&scholara_sync::GitTransport::new(path, remote, branch)),
        "webdav" => eng.sync_transport(&scholara_sync::WebDavTransport::new(
            remote, username, password,
        )),
        "s3" => eng.sync_transport(&scholara_sync::S3Transport::new(s3_config)),
        "file" => eng.sync_ops(&path),
        // An unknown transport must fail loudly: silently writing a local
        // file (version skew between CLI and daemon) reports success while
        // nothing reaches the group.
        _ => Err(scholara_core::CoreError::Io(std::io::Error::other(
            format!("unknown transport {kind} (want file, folder, git, webdav or s3)"),
        ))),
    })
    .await;
    Ok(match res {
        Ok(Ok(outcome)) => ok(
            &req.id,
            serde_json::json!({
                "applied": outcome.applied,
                "skipped": outcome.skipped,
                "exported": outcome.exported,
                "blobs_uploaded": outcome.blobs_uploaded,
                "blobs_downloaded": outcome.blobs_downloaded,
                "blobs_missing": outcome.blobs_missing,
                "blobs_rejected": outcome.blobs_rejected,
                "blobs_skipped_too_large": outcome.blobs_skipped_too_large,
                "transport": transport
            }),
        ),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// S3 configuration from sync params over the daemon environment.
/// Non-secret fields: `remote` (endpoint), `s3_bucket`, `s3_prefix`,
/// `s3_region`. Keys: `s3_access_key_id`/`s3_secret_access_key`/
/// `s3_session_token` params (filled by the CLI from ITS environment,
/// like the WebDAV password), else the daemon's environment. An
/// empty param counts as unset.
fn s3_config_from_params(req: &RpcRequest, remote: &str) -> scholara_sync::S3Config {
    let param = |name: &str| {
        req.params
            .get(name)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_owned()
    };
    let mut config = scholara_sync::S3Config::from_env().with_overrides(
        remote,
        &param("s3_bucket"),
        &param("s3_prefix"),
        &param("s3_region"),
    );
    let access = param("s3_access_key_id");
    if !access.is_empty() {
        config.access_key_id = access;
    }
    let secret = param("s3_secret_access_key");
    if !secret.is_empty() {
        config.secret_access_key = secret;
    }
    let token = param("s3_session_token");
    if !token.is_empty() {
        config.session_token = Some(token);
    }
    config
}

/// Response frame for `library.sync.test`: probe a remote transport
/// (`webdav` or `s3`) without syncing — the desktop "Test
/// connection" button. Same params as `library.sync.run`.
async fn sync_test_frame(req: &RpcRequest) -> Result<Vec<u8>, IpcError> {
    let transport = req
        .params
        .get("transport")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let remote = req
        .params
        .get("remote")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let username = req
        .params
        .get("username")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| std::env::var("SCHOLARA_WEBDAV_USERNAME").unwrap_or_default());
    let password = req
        .params
        .get("password")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| std::env::var("SCHOLARA_WEBDAV_PASSWORD").unwrap_or_default());
    let s3_config = s3_config_from_params(req, &remote);
    let kind = transport.clone();
    let res = tokio::task::spawn_blocking(move || match kind.as_str() {
        "webdav" => scholara_sync::WebDavTransport::new(remote, username, password).probe(),
        "s3" => scholara_sync::S3Transport::new(s3_config).probe(),
        _ => Err(scholara_sync::SyncError::Http(format!(
            "cannot test transport {kind} (want webdav or s3)"
        ))),
    })
    .await;
    Ok(match res {
        Ok(Ok(())) => ok(
            &req.id,
            serde_json::json!({"ok": true, "transport": transport}),
        ),
        Ok(Err(e)) => err(&req.id, -32000, e.to_string()),
        Err(e) => err(&req.id, -32000, format!("worker failed: {e}")),
    })
}

/// The default IPC endpoint path for this device.
///
/// Unix: `$XDG_RUNTIME_DIR/scholara.sock`, or a per-user file under the
/// system temp directory. Windows: a path whose file stem becomes the
/// named pipe (`scholara-<user>.sock` under the temp directory).
pub fn default_socket_path() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("scholara.sock");
    }
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "0".into());
    // A domain-qualified Windows user (`DOMAIN\name`) would otherwise put
    // a bogus folder in the path; the pipe name only ever uses the stem,
    // but keep the path itself sane.
    let user = user.rsplit('\\').next().unwrap_or(&user);
    // Unix keeps the historical `/tmp` fallback on purpose: the macOS
    // `$TMPDIR` differs between a GUI login and SSH, and if the client and
    // the daemon resolved different socket paths the client would spawn a
    // SECOND `scholara-d` — two read-write opens of one library, breaking
    // single-writer discipline. Windows is immune (named pipes are keyed
    // by stem only), so only there does the temp dir matter. Android is
    // the exception in the other direction: there is no `/tmp`, and Termux
    // sets `$TMPDIR` (`$PREFIX/tmp`) consistently for every process it
    // launches, so the temp dir is the consistent choice there.
    #[cfg(all(unix, not(target_os = "android")))]
    let dir = PathBuf::from("/tmp");
    #[cfg(not(all(unix, not(target_os = "android"))))]
    let dir = std::env::temp_dir();
    dir.join(format!("scholara-{user}.sock"))
}

/// Whether a daemon is accepting connections on `sock`.
///
/// Works for Unix domain sockets and Windows named pipes alike: it opens a
/// real connection, so a stale Unix socket file reads as not listening and
/// the named pipe on Windows is probed through the same endpoint mapping
/// the client uses.
///
/// Synchronous-only: it builds (and blocks on) its own current-thread
/// runtime, so it must never be called from inside a Tokio runtime. The
/// desktop app calls it before GPUI starts; that is the intended use.
pub fn is_listening(sock: &Path) -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    rt.block_on(async {
        matches!(
            tokio::time::timeout(std::time::Duration::from_millis(500), Client::connect(sock))
                .await,
            Ok(Ok(_))
        )
    })
}

/// Platform endpoint for a socket path: filesystem socket on Unix, named
/// pipe derived from the file stem on Windows.
fn endpoint_name(sock: &Path) -> std::io::Result<Name<'_>> {
    #[cfg(unix)]
    {
        sock.to_fs_name::<GenericFilePath>()
    }
    #[cfg(not(unix))]
    {
        let stem = sock
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("scholara");
        stem.to_ns_name::<GenericNamespaced>()
    }
}

/// Serve forever on `sock` (named pipe on Windows).
/// Removes a stale socket file first (Unix only — no-op elsewhere).
pub async fn serve(sock: &Path, engine: Arc<AppEngine>) -> Result<(), IpcError> {
    let _ = std::fs::remove_file(sock);
    let listener = ListenerOptions::new()
        .name(endpoint_name(sock)?)
        .create_tokio()?;
    loop {
        let stream = listener.accept().await?;
        let engine = engine.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_conn(stream, engine).await {
                let _ = e;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::ItemType;
    use serde_json::json;

    fn tmp_sock(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("scholara-ipc-test-{name}.sock"));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn tmp_db() -> std::path::PathBuf {
        let p =
            std::env::temp_dir().join(format!("scholara-ipc-test-{}.sqlite", ulid::Ulid::new()));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[tokio::test]
    async fn two_clients_event_within_budget() {
        let sock = tmp_sock("ev");
        let engine = Arc::new(AppEngine::open(tmp_db()).unwrap());
        let engine2 = engine.clone();
        let sock2 = sock.clone();
        tokio::spawn(async move { serve(&sock2, engine2).await });
        // Wait for bind.
        let mut sub = None;
        for _ in 0..50 {
            if let Ok(c) = Client::connect(&sock).await {
                sub = Some(c);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let mut sub = sub.expect("server bound");
        let ack = sub.request("library.subscribe", json!({})).await.unwrap();
        assert_eq!(ack["subscribed"], true);

        let mut writer = Client::connect(&sock).await.unwrap();
        let item = Item::new(ItemType::Preprint, "Socket Paper", 1_700_000_000_000).unwrap();
        let started = std::time::Instant::now();
        writer
            .request("library.upsert", json!({"item": item}))
            .await
            .unwrap();
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), sub.next_frame())
            .await
            .expect("event within 5s")
            .unwrap();
        assert_eq!(frame["method"], "event");
        assert_eq!(frame["params"]["kind"], "item.upserted");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));

        // Unknown method → -32601.
        let err = writer.request("nope.nope", json!({})).await.unwrap_err();
        assert!(matches!(err, IpcError::Rpc { code: -32601, .. }));
    }

    #[tokio::test]
    async fn list_round_trips() {
        let sock = tmp_sock("list");
        let engine = Arc::new(AppEngine::open(tmp_db()).unwrap());
        let engine2 = engine.clone();
        let sock2 = sock.clone();
        tokio::spawn(async move { serve(&sock2, engine2).await });
        let mut c = None;
        for _ in 0..50 {
            if let Ok(cl) = Client::connect(&sock).await {
                c = Some(cl);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let mut c = c.expect("server bound");
        let page = c
            .request("library.list", json!({"limit": 10}))
            .await
            .unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), 0);
    }

    /// The new write methods: parameter and result shapes are a contract
    /// with the desktop app, so they are pinned here.
    /// The group transports over IPC: the daemon is the single writer, so
    /// the exchange happens there.
    #[tokio::test]
    async fn sync_with_a_group_folder() {
        let sock = tmp_sock("sync");
        let engine = Arc::new(AppEngine::open(tmp_db()).unwrap());
        let engine2 = engine.clone();
        let sock2 = sock.clone();
        tokio::spawn(async move { serve(&sock2, engine2).await });
        let mut c = None;
        for _ in 0..50 {
            if let Ok(client) = Client::connect(&sock).await {
                c = Some(client);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let mut c = c.expect("server bound");

        let item = Item::new(ItemType::Preprint, "Group Paper", 1_700_000_000_000).unwrap();
        c.request("library.upsert", json!({ "item": item }))
            .await
            .unwrap();

        let group = std::env::temp_dir().join(format!("scholara-ipc-group-{}", ulid::Ulid::new()));
        let first = c
            .request(
                "library.sync.run",
                json!({
                    "path": group.to_string_lossy(),
                    "transport": "folder",
                }),
            )
            .await
            .unwrap();
        assert_eq!(first["transport"], "folder");
        assert_eq!(first["exported"], 1);

        // The group already holds the op: nothing is applied, nothing is sent.
        let second = c
            .request(
                "library.sync.run",
                json!({
                    "path": group.to_string_lossy(),
                    "transport": "folder",
                }),
            )
            .await
            .unwrap();
        assert_eq!(second["applied"], 0);
        assert_eq!(second["exported"], 0);

        // A transport that needs a remote says so.
        let err = c
            .request(
                "library.sync.run",
                json!({
                    "path": group.to_string_lossy(),
                    "transport": "git",
                }),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, IpcError::Rpc { code: -32602, .. }));

        let _ = std::fs::remove_dir_all(&group);
    }

    #[tokio::test]
    async fn new_write_methods_round_trip() {
        let sock = tmp_sock("new");
        let dir = std::env::temp_dir().join(format!("scholara-ipc-test-new-{}", ulid::Ulid::new()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let engine = Arc::new(AppEngine::open(dir.join("library.sqlite")).unwrap());
        let item = Item::new(ItemType::Book, "New Methods", 1_700_000_000_000).unwrap();
        engine.upsert_item(&item).unwrap();

        let engine2 = engine.clone();
        let sock2 = sock.clone();
        tokio::spawn(async move { serve(&sock2, engine2).await });
        let mut c = None;
        for _ in 0..50 {
            if let Ok(cl) = Client::connect(&sock).await {
                c = Some(cl);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let mut c = c.expect("server bound");

        let res = c
            .request(
                "library.favorite.set",
                json!({"id": item.id, "favorite": true}),
            )
            .await
            .unwrap();
        assert_eq!(res["id"], item.id);
        assert_eq!(res["favorite"], true);

        let note_id = ulid::Ulid::new().to_string();
        let note = json!({
            "id": note_id,
            "item_id": item.id,
            "body": "# note body",
            "created_at": 0,
            "updated_at": 0
        });
        let res = c
            .request("library.note.upsert", json!({"note": note}))
            .await
            .unwrap();
        assert_eq!(res["saved"], true);
        let res = c
            .request("library.note.delete", json!({"id": note_id}))
            .await
            .unwrap();
        assert_eq!(res["deleted"], true);
        let res = c
            .request("library.note.delete", json!({"id": note_id}))
            .await
            .unwrap();
        assert_eq!(res["deleted"], false);

        let pdf = dir.join("paper.pdf");
        std::fs::write(&pdf, b"%PDF-1.7 scholara").unwrap();
        let res = c
            .request(
                "library.attachment.add",
                json!({"item_id": item.id, "path": pdf.to_str().unwrap()}),
            )
            .await
            .unwrap();
        assert_eq!(res["attachment"]["filename"], "paper.pdf");
        assert_eq!(res["attachment"]["downloaded"], true);
        let attachment_id = res["attachment"]["id"].as_str().unwrap().to_owned();

        let ops = dir.join("ops.jsonl");
        let res = c
            .request("library.sync.run", json!({"path": ops.to_str().unwrap()}))
            .await
            .unwrap();
        // Item + favourite + note upsert + note tombstone +
        // attachment row all export (issue #33). The single file
        // carries no blob bytes, and the report says the one
        // attachment is present locally (nothing missing here).
        assert_eq!(res["exported"].as_u64(), Some(5));
        assert_eq!(res["blobs_missing"].as_u64(), Some(0));

        // Attachment + annotation deletes over IPC (tombstones sync).
        let ann_id = ulid::Ulid::new().to_string();
        let res = c
            .request(
                "library.annotation.upsert",
                json!({
                    "annotation": {
                        "id": ann_id, "item_id": item.id, "chunk_id": null,
                        "page": 0, "bbox": "[[1,2,3,4]]", "text": "claim",
                        "note": "", "color": "yellow",
                        "created_at": 0, "updated_at": 0
                    },
                    "now_millis": 1_700_000_000_000_i64
                }),
            )
            .await
            .unwrap();
        assert_eq!(res["saved"], true);
        let res = c
            .request("library.annotation.delete", json!({"id": ann_id}))
            .await
            .unwrap();
        assert_eq!(res["deleted"], true);
        let res = c
            .request("library.attachment.delete", json!({"id": attachment_id}))
            .await
            .unwrap();
        assert_eq!(res["deleted"], true);

        // Dropped-PDF add over IPC: an unidentifiable file still
        // lands as a stub with the PDF attached, never lost.
        let dropped = dir.join("dropped.pdf");
        std::fs::write(&dropped, b"%PDF-1.7 not really a pdf").unwrap();
        let res = c
            .request(
                "library.add_pdf",
                json!({"path": dropped.to_str().unwrap()}),
            )
            .await
            .unwrap();
        assert_eq!(res["outcome"]["status"], "stub");
        assert_eq!(res["outcome"]["title"], "dropped");
        assert_eq!(res["outcome"]["attachment"]["filename"], "dropped.pdf");
        let err = c.request("library.add_pdf", json!({})).await.unwrap_err();
        assert!(matches!(err, IpcError::Rpc { code: -32602, .. }));

        // A missing id is a params error, not a panic.
        let err = c
            .request("library.favorite.set", json!({"favorite": true}))
            .await
            .unwrap_err();
        assert!(matches!(err, IpcError::Rpc { code: -32602, .. }));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The trash methods over the socket: method names, params and result
    /// shapes are the contract the desktop app / CLI will wire against.
    #[tokio::test]
    async fn trash_methods_round_trip() {
        let sock = tmp_sock("trash");
        let engine = Arc::new(AppEngine::open(tmp_db()).unwrap());
        let item = Item::new(ItemType::Book, "Trash Over IPC", 1_700_000_000_000).unwrap();
        engine.upsert_item(&item).unwrap();
        let engine2 = engine.clone();
        let sock2 = sock.clone();
        tokio::spawn(async move { serve(&sock2, engine2).await });
        let mut c = None;
        for _ in 0..50 {
            if let Ok(cl) = Client::connect(&sock).await {
                c = Some(cl);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let mut c = c.expect("server bound");

        // Restoring a live item and purging one are errors, not no-ops.
        let err = c
            .request(
                "library.restore",
                json!({"id": item.id, "now_millis": 1_700_000_001_000i64}),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, IpcError::Rpc { code: -32000, .. }));
        // Missing params are a params error.
        let err = c
            .request("library.restore", json!({"id": item.id}))
            .await
            .unwrap_err();
        assert!(matches!(err, IpcError::Rpc { code: -32602, .. }));

        c.request(
            "library.delete",
            json!({"id": item.id, "now_millis": 1_700_000_001_000i64}),
        )
        .await
        .unwrap();
        let trash = c
            .request("library.trash", json!({"limit": 10}))
            .await
            .unwrap();
        let items = trash["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], item.id);
        assert_eq!(items[0]["title"], "Trash Over IPC");
        assert_eq!(items[0]["updated_at"], 1_700_000_001_000i64);
        assert!(trash["next_cursor"].is_null());

        let entry = c
            .request(
                "library.restore",
                json!({"id": item.id, "now_millis": 1_700_000_002_000i64}),
            )
            .await
            .unwrap();
        assert_eq!(entry["op"]["op"], "restore");
        let trash = c.request("library.trash", json!({})).await.unwrap();
        assert!(trash["items"].as_array().unwrap().is_empty());

        c.request(
            "library.delete",
            json!({"id": item.id, "now_millis": 1_700_000_003_000i64}),
        )
        .await
        .unwrap();
        let entry = c
            .request(
                "library.delete_permanent",
                json!({"id": item.id, "now_millis": 1_700_000_004_000i64}),
            )
            .await
            .unwrap();
        assert_eq!(entry["op"]["op"], "purge");
        let got = c
            .request("library.get_item", json!({"id": item.id}))
            .await
            .unwrap();
        assert!(got.is_null());
    }

    /// The Zotero import, end to end over the socket.
    ///
    /// The method name, the parameter names and the shape of the report are a
    /// contract with the desktop app, so they are pinned here: the app asks
    /// for `zotero_sqlite` and `zotero_storage` and reads the counts back.
    #[tokio::test]
    async fn zotero_import_brings_the_papers_across() {
        let dir =
            std::env::temp_dir().join(format!("scholara-ipc-test-zotero-{}", ulid::Ulid::new()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // A Zotero library, small but real enough for the importer.
        let zdb = dir.join("zotero.sqlite");
        let storage = dir.join("storage");
        std::fs::create_dir_all(&storage).unwrap();
        let conn = rusqlite::Connection::open(&zdb).unwrap();
        conn.execute_batch(
            "CREATE TABLE itemTypes(itemTypeID INTEGER PRIMARY KEY, typeName TEXT);
             CREATE TABLE fields(fieldID INTEGER PRIMARY KEY, fieldName TEXT);
             CREATE TABLE items(itemID INTEGER PRIMARY KEY, itemTypeID INTEGER, key TEXT);
             CREATE TABLE itemData(itemID INTEGER, fieldID INTEGER, valueID INTEGER);
             CREATE TABLE itemDataValues(valueID INTEGER PRIMARY KEY, value TEXT);",
        )
        .unwrap();
        conn.execute("INSERT INTO itemTypes VALUES (1, 'journalArticle')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO fields VALUES (1, 'title'), (2, 'date'), (3, 'DOI')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO items VALUES (10, 1, 'ABC123')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO itemDataValues VALUES (100, 'Imported Over IPC'), (101, '2024'), (102, '10.1000/ipc')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO itemData VALUES (10, 1, 100), (10, 2, 101), (10, 3, 102)",
            [],
        )
        .unwrap();
        drop(conn);

        let sock = tmp_sock("zotero");
        let engine = Arc::new(AppEngine::open(dir.join("library.sqlite")).unwrap());
        let engine2 = engine.clone();
        let sock2 = sock.clone();
        tokio::spawn(async move { serve(&sock2, engine2).await });
        let mut c = None;
        for _ in 0..50 {
            if let Ok(cl) = Client::connect(&sock).await {
                c = Some(cl);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let mut c = c.expect("server bound");

        let res = c
            .request(
                "library.zotero.import",
                json!({
                    "zotero_sqlite": zdb.to_str().unwrap(),
                    "zotero_storage": storage.to_str().unwrap(),
                }),
            )
            .await
            .unwrap();
        assert_eq!(res["items_imported"].as_u64(), Some(1));
        assert_eq!(res["blobs_deduped"].as_u64(), Some(0));
        assert_eq!(res["skipped"].as_u64(), Some(0));
        assert!(res["errors"].as_array().unwrap().is_empty());

        // The paper is really in the library now.
        let page = c
            .request("library.list", json!({"limit": 10}))
            .await
            .unwrap();
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["title"], "Imported Over IPC");
        assert_eq!(items[0]["year"], 2024);

        // Both paths are required: a half-asked import is a params error.
        let err = c
            .request("library.zotero.import", json!({"zotero_sqlite": "/nope"}))
            .await
            .unwrap_err();
        assert!(matches!(err, IpcError::Rpc { code: -32602, .. }));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A malformed request must not take the connection down with it.
    ///
    /// The daemon answers with a JSON-RPC error and keeps the connection
    /// open, so one bad frame from a client does not look like a dead
    /// daemon to everything else on that socket.
    #[tokio::test]
    async fn malformed_request_gets_an_error_and_keeps_the_connection() {
        let sock = tmp_sock("bad");
        let dir = std::env::temp_dir().join(format!("scholara-ipc-bad-{}", ulid::Ulid::new()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let engine = Arc::new(AppEngine::open(dir.join("library.sqlite")).unwrap());

        let engine2 = engine.clone();
        let sock2 = sock.clone();
        tokio::spawn(async move { serve(&sock2, engine2).await });

        let mut stream = None;
        for _ in 0..50 {
            // The crate's own socket type, so the test runs on Windows
            // named pipes as well as Unix domain sockets.
            if let Ok(s) = Stream::connect(endpoint_name(&sock).unwrap()).await {
                stream = Some(s);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let mut stream = stream.expect("server bound");

        // 1. A body that is not JSON at all.
        let bad = b"{not json".to_vec();
        stream.write_u32_le(bad.len() as u32).await.unwrap();
        stream.write_all(&bad).await.unwrap();
        let mut len = [0u8; 4];
        stream.read_exact(&mut len).await.unwrap();
        let mut body = vec![0u8; u32::from_le_bytes(len) as usize];
        stream.read_exact(&mut body).await.unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(reply["error"]["code"], -32700);

        // 2. A request the daemon cannot fulfil (a bad item) — an error
        //    frame, and the connection survives it.
        let bad_item = json!({"item": {"title": 42}});
        let frame = serde_json::to_vec(&json!({
            "jsonrpc": "2.0", "id": 7, "method": "library.upsert", "params": bad_item
        }))
        .unwrap();
        stream.write_u32_le(frame.len() as u32).await.unwrap();
        stream.write_all(&frame).await.unwrap();
        stream.read_exact(&mut len).await.unwrap();
        let mut body = vec![0u8; u32::from_le_bytes(len) as usize];
        stream.read_exact(&mut body).await.unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(reply["id"], 7);
        assert!(reply["error"].is_object(), "expected an error frame");

        // 3. The same connection still serves a good request.
        let good = serde_json::to_vec(&json!({
            "jsonrpc": "2.0", "id": 8, "method": "library.list", "params": {"limit": 5}
        }))
        .unwrap();
        stream.write_u32_le(good.len() as u32).await.unwrap();
        stream.write_all(&good).await.unwrap();
        stream.read_exact(&mut len).await.unwrap();
        let mut body = vec![0u8; u32::from_le_bytes(len) as usize];
        stream.read_exact(&mut body).await.unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(reply["id"], 8);
        assert!(reply["result"].is_object());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
