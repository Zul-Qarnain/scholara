//! Library backends for the connector's JSON API.
//!
//! AGENTS.md §3.2 makes `scholara-d` the single writer of `library.sqlite`.
//! The connector therefore does NOT open the database by default: it proxies
//! every operation to the daemon over the IPC socket. `--standalone` is the
//! explicit opt-out for a connector that is itself the only writer.
//!
//! Two implementations:
//!
//! - [`LocalBackend`] — this process owns the database. Calls touch SQLite,
//!   so they are pushed onto the blocking pool (AGENTS.md §3.4: never block a
//!   Tokio worker thread on SQLite).
//! - [`IpcBackend`] — the daemon owns the database; every call is a JSON-RPC
//!   round trip over the daemon's socket.

use crate::{Client, IpcError};
use scholara_core::{AppEngine, CoreError};
use scholara_models::{
    Annotation, DomainEvent, FullTextHit, Item, ItemChunk, ItemFilter, ItemSummary, OpLogEntry,
    Page,
};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio_stream::StreamExt;

/// A boxed `'static` future — keeps the backend trait dyn-safe.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A boxed stream of live domain events.
pub type EventStream = Pin<Box<dyn tokio_stream::Stream<Item = DomainEvent> + Send + 'static>>;

/// Failure of a library operation.
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// The local engine failed.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// The IPC round trip failed.
    #[error(transparent)]
    Ipc(#[from] IpcError),
    /// A payload could not be decoded.
    #[error("payload: {0}")]
    Json(#[from] serde_json::Error),
}

/// The library operations the connector's HTTP API needs.
pub trait LibraryBackend: Send + Sync + 'static {
    /// Insert or replace an item.
    fn upsert_item<'a>(&'a self, item: Item) -> BoxFuture<'a, Result<OpLogEntry, BackendError>>;
    /// One keyset page of items.
    fn list_items<'a>(
        &'a self,
        cursor: Option<String>,
        limit: usize,
        filter: ItemFilter,
    ) -> BoxFuture<'a, Result<Page<ItemSummary>, BackendError>>;
    /// One item by id, or `None`.
    fn get_item<'a>(&'a self, id: String) -> BoxFuture<'a, Result<Option<Item>, BackendError>>;
    /// Soft-delete an item (move it to the trash).
    fn delete_item<'a>(
        &'a self,
        id: String,
        now_millis: i64,
    ) -> BoxFuture<'a, Result<OpLogEntry, BackendError>>;
    /// One keyset page of the trash, most recently trashed first.
    fn list_trashed_items<'a>(
        &'a self,
        cursor: Option<String>,
        limit: usize,
    ) -> BoxFuture<'a, Result<Page<ItemSummary>, BackendError>>;
    /// Restore a trashed item.
    fn restore_item<'a>(
        &'a self,
        id: String,
        now_millis: i64,
    ) -> BoxFuture<'a, Result<OpLogEntry, BackendError>>;
    /// Permanently delete a trashed item.
    fn delete_item_permanent<'a>(
        &'a self,
        id: String,
        now_millis: i64,
    ) -> BoxFuture<'a, Result<OpLogEntry, BackendError>>;
    /// The stored text chunks of one item, oldest first.
    fn item_chunks<'a>(&'a self, id: String)
    -> BoxFuture<'a, Result<Vec<ItemChunk>, BackendError>>;
    /// Permanently delete every trashed item; returns how many.
    fn empty_trash<'a>(&'a self, now_millis: i64) -> BoxFuture<'a, Result<usize, BackendError>>;
    /// Full-text passage search inside indexed PDFs.
    fn search_full_text<'a>(
        &'a self,
        query: String,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<FullTextHit>, BackendError>>;
    /// Save a highlight/annotation on an item.
    fn upsert_annotation<'a>(
        &'a self,
        annotation: Annotation,
    ) -> BoxFuture<'a, Result<(), BackendError>>;
    /// Subscribe to live domain events.
    fn subscribe<'a>(&'a self) -> BoxFuture<'a, Result<EventStream, BackendError>>;
}

/// This process owns the database (the `--standalone` mode).
pub struct LocalBackend {
    engine: Arc<AppEngine>,
}

impl LocalBackend {
    /// Wrap an engine this process opened itself.
    #[must_use]
    pub fn new(engine: Arc<AppEngine>) -> Self {
        Self { engine }
    }
}

impl LibraryBackend for LocalBackend {
    fn upsert_item<'a>(&'a self, item: Item) -> BoxFuture<'a, Result<OpLogEntry, BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            let entry = tokio::task::spawn_blocking(move || engine.upsert_item(&item))
                .await
                .map_err(CoreError::Task)??;
            Ok(entry)
        })
    }

    fn list_items<'a>(
        &'a self,
        cursor: Option<String>,
        limit: usize,
        filter: ItemFilter,
    ) -> BoxFuture<'a, Result<Page<ItemSummary>, BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            let page = tokio::task::spawn_blocking(move || {
                engine.list_items(cursor.as_deref(), limit, &filter)
            })
            .await
            .map_err(CoreError::Task)??;
            Ok(page)
        })
    }

    fn get_item<'a>(&'a self, id: String) -> BoxFuture<'a, Result<Option<Item>, BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            let item = tokio::task::spawn_blocking(move || engine.get_item(&id))
                .await
                .map_err(CoreError::Task)??;
            Ok(item)
        })
    }

    fn delete_item<'a>(
        &'a self,
        id: String,
        now_millis: i64,
    ) -> BoxFuture<'a, Result<OpLogEntry, BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            let entry = tokio::task::spawn_blocking(move || engine.delete_item(&id, now_millis))
                .await
                .map_err(CoreError::Task)??;
            Ok(entry)
        })
    }

    fn list_trashed_items<'a>(
        &'a self,
        cursor: Option<String>,
        limit: usize,
    ) -> BoxFuture<'a, Result<Page<ItemSummary>, BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            let page = tokio::task::spawn_blocking(move || {
                engine.list_trashed_items(cursor.as_deref(), limit)
            })
            .await
            .map_err(CoreError::Task)??;
            Ok(page)
        })
    }

    fn restore_item<'a>(
        &'a self,
        id: String,
        now_millis: i64,
    ) -> BoxFuture<'a, Result<OpLogEntry, BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            let entry = tokio::task::spawn_blocking(move || engine.restore_item(&id, now_millis))
                .await
                .map_err(CoreError::Task)??;
            Ok(entry)
        })
    }

    fn delete_item_permanent<'a>(
        &'a self,
        id: String,
        now_millis: i64,
    ) -> BoxFuture<'a, Result<OpLogEntry, BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            let entry =
                tokio::task::spawn_blocking(move || engine.delete_item_permanent(&id, now_millis))
                    .await
                    .map_err(CoreError::Task)??;
            Ok(entry)
        })
    }

    fn item_chunks<'a>(
        &'a self,
        id: String,
    ) -> BoxFuture<'a, Result<Vec<ItemChunk>, BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            let chunks = tokio::task::spawn_blocking(move || engine.item_chunks(&id))
                .await
                .map_err(CoreError::Task)??;
            Ok(chunks)
        })
    }

    fn empty_trash<'a>(&'a self, now_millis: i64) -> BoxFuture<'a, Result<usize, BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            let n = tokio::task::spawn_blocking(move || engine.empty_trash(now_millis))
                .await
                .map_err(CoreError::Task)??;
            Ok(n)
        })
    }

    fn search_full_text<'a>(
        &'a self,
        query: String,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<FullTextHit>, BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            let hits = tokio::task::spawn_blocking(move || engine.search_full_text(&query, limit))
                .await
                .map_err(CoreError::Task)??;
            Ok(hits)
        })
    }

    fn upsert_annotation<'a>(
        &'a self,
        annotation: Annotation,
    ) -> BoxFuture<'a, Result<(), BackendError>> {
        let engine = self.engine.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || engine.upsert_annotation(&annotation))
                .await
                .map_err(CoreError::Task)??;
            Ok(())
        })
    }

    fn subscribe<'a>(&'a self) -> BoxFuture<'a, Result<EventStream, BackendError>> {
        let rx = self.engine.subscribe();
        // `filter_map` drops lagged receivers: skip the missed events, keep
        // the stream alive.
        let stream = tokio_stream::wrappers::BroadcastStream::new(rx).filter_map(|r| r.ok());
        Box::pin(async move { Ok(Box::pin(stream) as EventStream) })
    }
}

/// The daemon owns the database; this process proxies over IPC.
pub struct IpcBackend {
    socket: PathBuf,
    client: tokio::sync::Mutex<Client>,
}

impl IpcBackend {
    /// Connect to a serving `scholara-d` socket.
    pub async fn connect(socket: &Path) -> Result<Self, IpcError> {
        let client = Client::connect(socket).await?;
        Ok(Self::from_client(socket.to_path_buf(), client))
    }

    /// Wrap an already-connected IPC client.
    ///
    /// The socket path is kept because the event stream opens its own
    /// connection (the request connection is busy with request/response
    /// pairs).
    #[must_use]
    pub fn from_client(socket: PathBuf, client: Client) -> Self {
        Self {
            socket,
            client: tokio::sync::Mutex::new(client),
        }
    }

    /// One JSON-RPC round trip. The daemon answers one request at a time per
    /// connection, so the client lock matches its request/response order.
    async fn call(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, IpcError> {
        let mut client = self.client.lock().await;
        client.request(method, params).await
    }
}

impl LibraryBackend for IpcBackend {
    fn upsert_item<'a>(&'a self, item: Item) -> BoxFuture<'a, Result<OpLogEntry, BackendError>> {
        Box::pin(async move {
            let v = self
                .call("library.upsert", serde_json::json!({ "item": item }))
                .await?;
            Ok(serde_json::from_value(v)?)
        })
    }

    fn list_items<'a>(
        &'a self,
        cursor: Option<String>,
        limit: usize,
        filter: ItemFilter,
    ) -> BoxFuture<'a, Result<Page<ItemSummary>, BackendError>> {
        Box::pin(async move {
            let v = self
                .call(
                    "library.list",
                    serde_json::json!({ "cursor": cursor, "limit": limit, "filter": filter }),
                )
                .await?;
            Ok(serde_json::from_value(v)?)
        })
    }

    fn get_item<'a>(&'a self, id: String) -> BoxFuture<'a, Result<Option<Item>, BackendError>> {
        Box::pin(async move {
            let v = self
                .call("library.get_item", serde_json::json!({ "id": id }))
                .await?;
            Ok(serde_json::from_value(v)?)
        })
    }

    fn delete_item<'a>(
        &'a self,
        id: String,
        now_millis: i64,
    ) -> BoxFuture<'a, Result<OpLogEntry, BackendError>> {
        Box::pin(async move {
            let v = self
                .call(
                    "library.delete",
                    serde_json::json!({ "id": id, "now_millis": now_millis }),
                )
                .await?;
            Ok(serde_json::from_value(v)?)
        })
    }

    fn list_trashed_items<'a>(
        &'a self,
        cursor: Option<String>,
        limit: usize,
    ) -> BoxFuture<'a, Result<Page<ItemSummary>, BackendError>> {
        Box::pin(async move {
            let v = self
                .call(
                    "library.trash",
                    serde_json::json!({ "cursor": cursor, "limit": limit }),
                )
                .await?;
            Ok(serde_json::from_value(v)?)
        })
    }

    fn restore_item<'a>(
        &'a self,
        id: String,
        now_millis: i64,
    ) -> BoxFuture<'a, Result<OpLogEntry, BackendError>> {
        Box::pin(async move {
            let v = self
                .call(
                    "library.restore",
                    serde_json::json!({ "id": id, "now_millis": now_millis }),
                )
                .await?;
            Ok(serde_json::from_value(v)?)
        })
    }

    fn delete_item_permanent<'a>(
        &'a self,
        id: String,
        now_millis: i64,
    ) -> BoxFuture<'a, Result<OpLogEntry, BackendError>> {
        Box::pin(async move {
            let v = self
                .call(
                    "library.delete_permanent",
                    serde_json::json!({ "id": id, "now_millis": now_millis }),
                )
                .await?;
            Ok(serde_json::from_value(v)?)
        })
    }

    fn item_chunks<'a>(
        &'a self,
        id: String,
    ) -> BoxFuture<'a, Result<Vec<ItemChunk>, BackendError>> {
        Box::pin(async move {
            let v = self
                .call("library.item_chunks", serde_json::json!({ "id": id }))
                .await?;
            Ok(serde_json::from_value(v["chunks"].clone())?)
        })
    }

    fn empty_trash<'a>(&'a self, now_millis: i64) -> BoxFuture<'a, Result<usize, BackendError>> {
        Box::pin(async move {
            let v = self
                .call(
                    "library.trash.empty",
                    serde_json::json!({ "now_millis": now_millis }),
                )
                .await?;
            Ok(v["emptied"].as_u64().unwrap_or(0) as usize)
        })
    }

    fn search_full_text<'a>(
        &'a self,
        query: String,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<FullTextHit>, BackendError>> {
        Box::pin(async move {
            let v = self
                .call(
                    "library.search.full_text",
                    serde_json::json!({ "query": query, "limit": limit }),
                )
                .await?;
            Ok(serde_json::from_value(v["hits"].clone())?)
        })
    }

    fn upsert_annotation<'a>(
        &'a self,
        annotation: Annotation,
    ) -> BoxFuture<'a, Result<(), BackendError>> {
        Box::pin(async move {
            let now_millis = annotation.updated_at.max(annotation.created_at);
            self.call(
                "library.annotation.upsert",
                serde_json::json!({ "annotation": annotation, "now_millis": now_millis }),
            )
            .await?;
            Ok(())
        })
    }

    fn subscribe<'a>(&'a self) -> BoxFuture<'a, Result<EventStream, BackendError>> {
        let socket = self.socket.clone();
        Box::pin(async move {
            let (tx, rx) = tokio::sync::mpsc::channel::<DomainEvent>(64);
            tokio::spawn(async move {
                // The event stream needs its OWN connection: the request
                // connection is busy with request/response pairs.
                let Ok(mut client) = Client::connect(&socket).await else {
                    return;
                };
                if client
                    .request("library.subscribe", serde_json::json!({}))
                    .await
                    .is_err()
                {
                    return;
                }
                loop {
                    match client.next_frame().await {
                        Ok(frame) => {
                            // Event frames look like
                            // {"jsonrpc":"2.0","method":"event","params":{...}}.
                            let Some(ev) = frame
                                .get("params")
                                .cloned()
                                .and_then(|p| serde_json::from_value::<DomainEvent>(p).ok())
                            else {
                                continue;
                            };
                            if tx.send(ev).await.is_err() {
                                return; // receiver dropped
                            }
                        }
                        Err(_) => return,
                    }
                }
            });
            let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
            Ok(Box::pin(stream) as EventStream)
        })
    }
}

/// Build a broadcast receiver that never receives anything — used when a
/// caller wants the local event type without an engine.
#[must_use]
pub fn empty_events() -> broadcast::Receiver<DomainEvent> {
    let (_tx, rx) = broadcast::channel(1);
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::ItemType;

    fn tmp_sock(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("scholara-ipc-backend-{name}.sock"));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn tmp_db() -> PathBuf {
        let p =
            std::env::temp_dir().join(format!("scholara-ipc-backend-{}.sqlite", ulid::Ulid::new()));
        let _ = std::fs::remove_file(&p);
        p
    }

    /// The IPC backend must behave exactly like the local engine, over the
    /// wire: this is the path every non-daemon process uses, so it is the
    /// path the single-writer rule depends on.
    #[tokio::test]
    async fn ipc_backend_round_trips_over_the_daemon() {
        let sock = tmp_sock("roundtrip");
        let engine = Arc::new(AppEngine::open(tmp_db()).unwrap());
        let sock2 = sock.clone();
        tokio::spawn(async move { crate::serve(&sock2, engine).await });

        // Wait for the listener to bind.
        let backend = loop {
            match IpcBackend::connect(&sock).await {
                Ok(b) => break b,
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
            }
        };

        let mut item =
            Item::new(ItemType::JournalArticle, "Over the wire", 1_700_000_000_000).unwrap();
        item.year = Some(2024);

        // upsert
        let entry = backend.upsert_item(item.clone()).await.unwrap();
        assert!(!entry.hlc.is_empty());

        // list
        let page = backend
            .list_items(None, 10, ItemFilter::default())
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].title, "Over the wire");

        // get
        let got = backend.get_item(item.id.clone()).await.unwrap().unwrap();
        assert_eq!(got.title, "Over the wire");
        assert_eq!(got.year, Some(2024));

        // delete -> trash
        let del = backend
            .delete_item(item.id.clone(), 1_700_000_001_000)
            .await
            .unwrap();
        assert!(!del.hlc.is_empty());
        let page = backend
            .list_items(None, 10, ItemFilter::default())
            .await
            .unwrap();
        assert!(page.items.is_empty(), "deleted item must not come back");
        let trash = backend.list_trashed_items(None, 10).await.unwrap();
        assert_eq!(trash.items.len(), 1);
        assert_eq!(trash.items[0].id, item.id);

        // restore brings it back; restoring again errors.
        backend
            .restore_item(item.id.clone(), 1_700_000_002_000)
            .await
            .unwrap();
        assert!(
            backend
                .list_trashed_items(None, 10)
                .await
                .unwrap()
                .items
                .is_empty()
        );
        assert!(
            backend
                .restore_item(item.id.clone(), 1_700_000_002_001)
                .await
                .is_err(),
            "restoring a live item must error"
        );

        // permanent delete is trash-only, then gone for good.
        assert!(
            backend
                .delete_item_permanent(item.id.clone(), 1_700_000_003_000)
                .await
                .is_err(),
            "purging a live item must error"
        );
        backend
            .delete_item(item.id.clone(), 1_700_000_003_001)
            .await
            .unwrap();
        backend
            .delete_item_permanent(item.id.clone(), 1_700_000_003_002)
            .await
            .unwrap();
        assert!(backend.get_item(item.id.clone()).await.unwrap().is_none());
        assert!(
            backend
                .list_trashed_items(None, 10)
                .await
                .unwrap()
                .items
                .is_empty()
        );
    }

    /// A missing item is `None`, not an error.
    #[tokio::test]
    async fn ipc_backend_missing_item_is_none() {
        let sock = tmp_sock("missing");
        let engine = Arc::new(AppEngine::open(tmp_db()).unwrap());
        let sock2 = sock.clone();
        tokio::spawn(async move { crate::serve(&sock2, engine).await });

        let backend = loop {
            match IpcBackend::connect(&sock).await {
                Ok(b) => break b,
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(20)).await,
            }
        };
        assert!(backend.get_item("nope".to_owned()).await.unwrap().is_none());
    }

    /// The local backend is the same contract, in-process.
    #[tokio::test]
    async fn local_backend_round_trips_in_process() {
        let engine = Arc::new(AppEngine::open(tmp_db()).unwrap());
        let backend = LocalBackend::new(engine);

        let mut item = Item::new(ItemType::Preprint, "In process", 1_700_000_000_000).unwrap();
        item.year = Some(2025);
        backend.upsert_item(item.clone()).await.unwrap();

        let page = backend
            .list_items(None, 10, ItemFilter::default())
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert!(!page.items[0].is_favorite);

        let got = backend.get_item(item.id.clone()).await.unwrap().unwrap();
        assert_eq!(got.title, "In process");

        backend
            .delete_item(item.id.clone(), 1_700_000_001_000)
            .await
            .unwrap();
        let page = backend
            .list_items(None, 10, ItemFilter::default())
            .await
            .unwrap();
        assert!(page.items.is_empty());
    }
}
