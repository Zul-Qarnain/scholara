//! Length-prefixed JSON-RPC 2.0 over a local socket (+ `DomainEvent` pushes).
//!
//! Cross-platform transport via `interprocess`: Unix domain socket on Unix,
//! named pipe on Windows (Spec 03).
//!
//! Frame: `u32` little-endian length + UTF-8 JSON (cap 64 MiB). Methods:
//! `library.list`, `library.upsert`, `library.delete`,
//! `library.collections.upsert`, `library.subscribe` (after the ack, the
//! server streams `{"jsonrpc":"2.0","method":"event","params":{...}}`
//! until disconnect). `Client` is reused by `scholara-cli` and tests.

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
use scholara_models::{Annotation, Collection, DomainEvent, Item, ItemFilter};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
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

async fn handle_conn(stream: Stream, engine: Arc<AppEngine>) -> Result<(), IpcError> {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut subscribed: Option<tokio::sync::broadcast::Receiver<DomainEvent>> = None;
    loop {
        tokio::select! {
            biased;
            frame = read_frame(&mut reader), if subscribed.is_none() => {
                let body = frame?;
                let req: RpcRequest = serde_json::from_slice(&body)
                    .map_err(|e| IpcError::Protocol(format!("bad request: {e}")))?;
                if req.jsonrpc != "2.0" {
                    let b = err(&req.id, -32600, "jsonrpc must be 2.0".into());
                    write_frame(&mut writer, &b).await?;
                    continue;
                }
                match req.method.as_str() {
                    "library.list" => {
                        let cursor: Option<String> = req.params.get("cursor").and_then(|v| v.as_str()).map(str::to_owned);
                        let limit: usize = req.params.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
                        let filter: ItemFilter = req.params.get("filter")
                            .map(|v| serde_json::from_value(v.clone()))
                            .transpose()?
                            .unwrap_or_default();
                        match engine.list_items(cursor.as_deref(), limit, &filter) {
                            Ok(page) => { let b = ok(&req.id, serde_json::to_value(page)?); write_frame(&mut writer, &b).await?; }
                            Err(e) => { let b = err(&req.id, -32000, e.to_string()); write_frame(&mut writer, &b).await?; }
                        }
                    }
                    "library.upsert" => {
                        let Some(item_v) = req.params.get("item") else {
                            let b = bad_params(&req.id, "missing item"); write_frame(&mut writer, &b).await?; continue;
                        };
                        let item: Item = serde_json::from_value(item_v.clone())
                            .map_err(|e| IpcError::Protocol(format!("bad item: {e}")))?;
                        match engine.upsert_item(&item) {
                            Ok(entry) => { let b = ok(&req.id, serde_json::to_value(entry)?); write_frame(&mut writer, &b).await?; }
                            Err(e) => { let b = err(&req.id, -32000, e.to_string()); write_frame(&mut writer, &b).await?; }
                        }
                    }
                    "library.get_item" => {
                        let Some(id) = req.params.get("id").and_then(Value::as_str) else {
                            let b = bad_params(&req.id, "need id"); write_frame(&mut writer, &b).await?; continue;
                        };
                        match engine.get_item(id) {
                            Ok(item) => { let b = ok(&req.id, serde_json::to_value(item)?); write_frame(&mut writer, &b).await?; }
                            Err(e) => { let b = err(&req.id, -32000, e.to_string()); write_frame(&mut writer, &b).await?; }
                        }
                    }
                    "library.delete" => {
                        let (Some(id), Some(now)) = (req.params.get("id").and_then(Value::as_str), req.params.get("now_millis").and_then(Value::as_i64)) else {
                            let b = bad_params(&req.id, "need id + now_millis"); write_frame(&mut writer, &b).await?; continue;
                        };
                        match engine.delete_item(id, now) {
                            Ok(entry) => { let b = ok(&req.id, serde_json::to_value(entry)?); write_frame(&mut writer, &b).await?; }
                            Err(e) => { let b = err(&req.id, -32000, e.to_string()); write_frame(&mut writer, &b).await?; }
                        }
                    }
                    "library.collections.upsert" => {
                        let (Some(col_v), Some(now)) = (req.params.get("collection"), req.params.get("now_millis").and_then(Value::as_i64)) else {
                            let b = bad_params(&req.id, "need collection + now_millis"); write_frame(&mut writer, &b).await?; continue;
                        };
                        let col: Collection = serde_json::from_value(col_v.clone())
                            .map_err(|e| IpcError::Protocol(format!("bad collection: {e}")))?;
                        match engine.upsert_collection(&col, now) {
                            Ok(entry) => { let b = ok(&req.id, serde_json::to_value(entry)?); write_frame(&mut writer, &b).await?; }
                            Err(e) => { let b = err(&req.id, -32000, e.to_string()); write_frame(&mut writer, &b).await?; }
                        }
                    }
                    "library.annotation.upsert" => {
                        let (Some(ann_v), Some(now)) = (req.params.get("annotation"), req.params.get("now_millis").and_then(Value::as_i64)) else {
                            let b = bad_params(&req.id, "need annotation + now_millis"); write_frame(&mut writer, &b).await?; continue;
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
                        match engine.upsert_annotation(&ann) {
                            Ok(()) => { let b = ok(&req.id, serde_json::json!({"saved": true})); write_frame(&mut writer, &b).await?; }
                            Err(e) => { let b = err(&req.id, -32000, e.to_string()); write_frame(&mut writer, &b).await?; }
                        }
                    }
                    "library.subscribe" => {
                        subscribed = Some(engine.subscribe());
                        let b = ok(&req.id, serde_json::json!({"subscribed": true}));
                        write_frame(&mut writer, &b).await?;
                    }
                    _ => {
                        let b = err(&req.id, -32601, format!("unknown method {}", req.method));
                        write_frame(&mut writer, &b).await?;
                    }
                }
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
}
