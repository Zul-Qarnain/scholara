//! Scholara MCP server: 8 tools over `AppEngine` (Spec 03).
//!
//! Written against `rmcp` 0.1.5 (manual `ServerHandler`; that version has
//! no `tool_router` macros). v0: `search_library`, `get_item`, `add_paper`,
//! and `get_citation_graph` are live. Chunk/annotation/bibliography/compare
//! tools return explicit unimplemented errors naming the crate that will own
//! them — never fabricated data.

use rmcp::{
    Error as McpError, ServerHandler, ServiceExt,
    handler::server::tool::schema_for_type,
    model::{
        CallToolRequestParam, CallToolResult, Content, Implementation, ListToolsResult,
        PaginatedRequestParam, ServerCapabilities, ServerInfo, Tool, ToolsCapability,
    },
    service::{RequestContext, RoleServer},
    transport::stdio,
};
use scholara_core::AppEngine;
use scholara_ipc::backend::{LibraryBackend, LocalBackend};
use scholara_models::ItemType;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// Shared server state.
#[derive(Clone)]
pub struct ScholaraMcp {
    backend: Arc<dyn LibraryBackend>,
}

impl ScholaraMcp {
    /// Wrap an already-opened engine (this process owns the database).
    pub fn new(engine: Arc<AppEngine>) -> Self {
        Self::with_backend(Arc::new(LocalBackend::new(engine)))
    }

    /// Wrap any backend — including the IPC proxy to `scholara-d`.
    ///
    /// AGENTS.md §3.2: `scholara-mcp` must not open a second read-write
    /// connection while `scholara-d` is running.
    #[must_use]
    pub fn with_backend(backend: Arc<dyn LibraryBackend>) -> Self {
        Self { backend }
    }

    async fn search_library(&self, args: SearchArgs) -> Result<CallToolResult, McpError> {
        let filter = scholara_models::ItemFilter {
            query: args.query,
            ..Default::default()
        };
        let page = self
            .backend
            .list_items(None, args.limit.unwrap_or(20).clamp(1, 50), filter)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        let items: Vec<Value> = page
            .items
            .iter()
            .map(|s| {
                json!({
                    "id": s.id, "title": s.title, "year": s.year,
                    "creators": s.creators, "deep_link": deep_link(&s.id),
                })
            })
            .collect();
        Ok(text(
            json!({"items": items, "next_cursor": page.next_cursor}),
        ))
    }

    async fn get_item(&self, args: GetArgs) -> Result<CallToolResult, McpError> {
        match self.backend.get_item(args.id.clone()).await {
            Ok(Some(item)) if !item.deleted => Ok(text(
                json!({"item": item, "deep_link": deep_link(&item.id)}),
            )),
            Ok(_) => Err(McpError::invalid_params(
                format!("unknown item {}", args.id),
                None,
            )),
            Err(e) => Err(McpError::internal_error(e.to_string(), None)),
        }
    }

    async fn add_paper(&self, args: AddArgs) -> Result<CallToolResult, McpError> {
        let title = args.title.trim().to_owned();
        if title.is_empty() {
            return Err(McpError::invalid_params("title must not be empty", None));
        }
        let item_type = match args.item_type.as_deref() {
            None => ItemType::Preprint,
            Some(s) => s
                .parse()
                .map_err(|_| McpError::invalid_params("bad item_type", None))?,
        };
        let mut item = scholara_models::Item::new(item_type, title, now_ms())
            .map_err(|e| McpError::invalid_params(e.to_string(), None))?;
        item.year = args.year;
        let item_id = item.id.clone();
        let entry = self
            .backend
            .upsert_item(item)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(text(
            json!({"id": item_id, "hlc": entry.hlc, "deep_link": deep_link(&item_id)}),
        ))
    }

    async fn get_citation_graph(&self, args: GraphArgs) -> Result<CallToolResult, McpError> {
        let _depth = args.depth.unwrap_or(1).clamp(1, 3);
        match self.backend.get_item(args.id.clone()).await {
            Ok(Some(_)) => Ok(text(json!({"nodes": [{"id": args.id}], "edges": []}))),
            Ok(None) => Err(McpError::invalid_params(
                format!("unknown item {}", args.id),
                None,
            )),
            Err(e) => Err(McpError::internal_error(e.to_string(), None)),
        }
    }

    async fn export_bibliography(&self, args: ExportArgs) -> Result<CallToolResult, McpError> {
        let mut items = Vec::with_capacity(args.ids.len());
        for id in &args.ids {
            match self.backend.get_item(id.clone()).await {
                Ok(Some(item)) if !item.deleted => items.push(item),
                Ok(_) => {
                    return Err(McpError::invalid_params(format!("unknown item {id}"), None));
                }
                Err(e) => return Err(McpError::internal_error(e.to_string(), None)),
            }
        }
        let bib = scholara_bib::export_biblatex(&items)
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(text(json!({"biblatex": bib})))
    }
}

fn internal(msg: impl Into<std::borrow::Cow<'static, str>>) -> McpError {
    McpError::internal_error(msg, None)
}

fn text(value: Value) -> CallToolResult {
    CallToolResult::success(vec![Content::text(
        serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into()),
    )])
}

fn deep_link(id: &str) -> String {
    format!("scholara://item/{id}")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

#[derive(Debug, Deserialize, schemars::JsonSchema, Default)]
struct SearchArgs {
    query: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema, Default)]
struct GetArgs {
    id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema, Default)]
struct AddArgs {
    title: String,
    item_type: Option<String>,
    year: Option<i32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema, Default)]
struct GraphArgs {
    id: String,
    depth: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema, Default)]
struct ExportArgs {
    ids: Vec<String>,
}

fn tool_def<T: schemars::JsonSchema>(name: &'static str, description: &'static str) -> Tool {
    Tool::new(name, description, schema_for_type::<T>())
}

fn parse<T: serde::de::DeserializeOwned>(
    args: Option<rmcp::model::JsonObject>,
) -> Result<T, McpError> {
    let v = args.map(Value::Object).unwrap_or(Value::Null);
    serde_json::from_value(v).map_err(|e| McpError::invalid_params(e.to_string(), None))
}

impl ServerHandler for ScholaraMcp {
    fn get_info(&self) -> ServerInfo {
        ServerInfo {
            protocol_version: Default::default(),
            capabilities: ServerCapabilities {
                tools: Some(ToolsCapability {
                    list_changed: Some(false),
                }),
                ..Default::default()
            },
            server_info: Implementation {
                name: "scholara-mcp".into(),
                version: env!("CARGO_PKG_VERSION").into(),
            },
            instructions: Some("Local-first reference manager. Start with search_library.".into()),
        }
    }

    async fn list_tools(
        &self,
        _request: PaginatedRequestParam,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult {
            tools: vec![
                tool_def::<SearchArgs>(
                    "search_library",
                    "Search the Scholara library by title keywords",
                ),
                tool_def::<GetArgs>("get_item", "Fetch one full Scholara item by id"),
                tool_def::<AddArgs>("add_paper", "Add a paper stub to the Scholara library"),
                tool_def::<GraphArgs>(
                    "get_citation_graph",
                    "Citation graph around an item (v0: node only)",
                ),
                tool_def::<GetArgs>(
                    "get_paper_chunks",
                    "Retrieve RAG chunks for a paper (v0: unimplemented)",
                ),
                tool_def::<Value>("create_annotation", "Annotate an item (v0: unimplemented)"),
                tool_def::<ExportArgs>("export_bibliography", "Export items as BibLaTeX"),
                tool_def::<Value>("compare_papers", "Compare two papers (v0: unimplemented)"),
            ],
            ..Default::default()
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParam,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        match request.name.as_ref() {
            "search_library" => self.search_library(parse(request.arguments)?).await,
            "get_item" => self.get_item(parse(request.arguments)?).await,
            "add_paper" => self.add_paper(parse(request.arguments)?).await,
            "get_citation_graph" => self.get_citation_graph(parse(request.arguments)?).await,
            "get_paper_chunks" => Err(internal(
                "unimplemented in v0: chunk store lands with scholara-pdf (spec 02)",
            )),
            "create_annotation" => Err(internal(
                "unimplemented in v0: annotation store (spec 01 follow-up)",
            )),
            "export_bibliography" => self.export_bibliography(parse(request.arguments)?).await,
            "compare_papers" => Err(internal(
                "unimplemented in v0: int8 embeddings land with scholara-ai (spec 02)",
            )),
            other => Err(McpError::invalid_params(
                format!("unknown tool {other}"),
                None,
            )),
        }
    }
}

/// Serve MCP over stdio (default transport per Spec 03).
pub async fn serve_stdio(engine: Arc<AppEngine>) -> Result<(), std::io::Error> {
    serve_stdio_with_backend(Arc::new(LocalBackend::new(engine))).await
}

/// Serve MCP over stdio over any backend (local engine or the IPC proxy).
pub async fn serve_stdio_with_backend(
    backend: Arc<dyn LibraryBackend>,
) -> Result<(), std::io::Error> {
    let service = ScholaraMcp::with_backend(backend)
        .serve(stdio())
        .await
        .map_err(std::io::Error::other)?;
    service.waiting().await.map_err(std::io::Error::other)?;
    Ok(())
}
