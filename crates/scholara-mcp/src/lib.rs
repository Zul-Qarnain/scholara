//! Scholara MCP server: 12 tools over `AppEngine` (Spec 03).
//!
//! Written against `rmcp` 2.1 (manual `ServerHandler`, no `tool_router`
//! macros). All twelve tools are live: `search_library`,
//! `search_full_text`, `get_item`, `get_paper` (alias), `add_paper`,
//! `get_citation_graph`, `citation_graph` (alias), `get_paper_chunks`,
//! `create_annotation`, `export_bibliography`, `compare_papers` and
//! `format_citation`.
//!
//! The citation graph is honest about what Scholara stores: there are
//! no extracted reference lists, so its edges are the links the library
//! itself knows — user-made related-item links and duplicate groups
//! (same DOI/ISBN/normalised title) — never invented citations.

use rmcp::{
    ErrorData as McpError, ServerHandler, ServiceExt,
    handler::server::tool::schema_for_type,
    model::{
        CallToolRequestParams, CallToolResult, ContentBlock, Implementation, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerInfo, Tool, ToolsCapability,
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

    /// Search inside indexed PDFs; hits are grounded passages with
    /// page numbers and bounding boxes.
    async fn search_full_text(&self, args: SearchArgs) -> Result<CallToolResult, McpError> {
        let query = args.query.clone().unwrap_or_default();
        if query.trim().is_empty() {
            return Err(McpError::invalid_params("query must not be empty", None));
        }
        let hits = self
            .backend
            .search_full_text(query, args.limit.unwrap_or(20).clamp(1, 50))
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(text(json!({"hits": hits})))
    }

    async fn get_item(&self, args: GetArgs) -> Result<CallToolResult, McpError> {
        let item = self.fetch_item(&args.id).await?;
        let related = self
            .backend
            .list_related(item.id.clone())
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        let attachments = self
            .backend
            .list_attachments(item.id.clone())
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        let annotations = self
            .backend
            .list_annotations(item.id.clone())
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        // A summary, not the whole highlight corpus: count plus the
        // most recent few, text clipped, so an agent can decide
        // whether to dig further without a huge payload.
        let mut recent: Vec<&scholara_models::Annotation> = annotations.iter().collect();
        recent.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        let recent: Vec<Value> = recent
            .into_iter()
            .take(10)
            .map(|a| {
                json!({
                    "id": a.id, "page": a.page, "color": a.color,
                    "text": clip(&a.text, 280), "note": clip(&a.note, 280),
                })
            })
            .collect();
        Ok(text(json!({
            "item": item,
            "deep_link": deep_link(&item.id),
            "related": related.iter().map(summary_json).collect::<Vec<_>>(),
            "attachments": attachments.iter().map(|a| json!({
                "id": a.id, "filename": a.filename, "mime": a.mime,
                "blob_size": a.blob_size, "downloaded": a.downloaded,
            })).collect::<Vec<_>>(),
            "annotations": {"count": annotations.len(), "recent": recent},
        })))
    }

    /// Fetch one live item, or fail with the id that was asked for.
    async fn fetch_item(&self, id: &str) -> Result<scholara_models::Item, McpError> {
        match self.backend.get_item(id.to_string()).await {
            Ok(Some(item)) if !item.deleted => Ok(item),
            Ok(_) => Err(McpError::invalid_params(format!("unknown item {id}"), None)),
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
        item.doi = args.doi;
        item.container_title = args.container_title;
        item.volume = args.volume;
        item.issue = args.issue;
        item.pages = args.pages;
        item.publisher = args.publisher;
        item.isbn = args.isbn;
        item.issn = args.issn;
        item.edition = args.edition;
        item.arxiv_id = args.arxiv_id;
        item.pmid = args.pmid;
        item.date = args.date;
        item.url = args.url;
        item.abstract_text = args.abstract_text;
        item.creators = args
            .creators
            .unwrap_or_default()
            .into_iter()
            .filter(|c| !c.given_name.trim().is_empty() || !c.family_name.trim().is_empty())
            .map(|c| scholara_models::Creator {
                id: ulid::Ulid::new().to_string(),
                given_name: c.given_name.trim().to_owned(),
                family_name: c.family_name.trim().to_owned(),
                role: c
                    .role
                    .map(|r| r.trim().to_owned())
                    .filter(|r| !r.is_empty())
                    .unwrap_or_else(|| "author".to_owned()),
            })
            .collect();
        let mut tags: Vec<String> = Vec::new();
        for tag in args.tags.unwrap_or_default() {
            let tag = tag.trim().to_owned();
            if !tag.is_empty() && !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        item.tags = tags;
        item.collections = args.collections.unwrap_or_default();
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

    /// The library graph around one paper.
    ///
    /// Scholara stores no extracted reference lists, so this is NOT a
    /// bibliographic citation graph. Edges are exactly the links the
    /// library knows: `related` (user-made related-item links) and
    /// `duplicate` (records grouped as the same paper by DOI, ISBN or
    /// normalised title, named in `matched_on`). Breadth-first to
    /// `depth` (1-3), capped at 200 nodes with `truncated` saying so.
    async fn get_citation_graph(&self, args: GraphArgs) -> Result<CallToolResult, McpError> {
        let depth = args.depth.unwrap_or(1).clamp(1, 3);
        let root = self.fetch_item(&args.id).await?;
        let duplicate_groups = self
            .backend
            .find_duplicates()
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;

        let mut nodes: std::collections::BTreeMap<String, Value> = Default::default();
        nodes.insert(root.id.clone(), paper_summary(&root));
        let mut edges: Vec<Value> = Vec::new();
        let mut seen_edges: std::collections::HashSet<(String, String, String)> =
            Default::default();
        let mut frontier = vec![root.id.clone()];
        let mut truncated = false;
        for _level in 0..depth {
            let mut next: Vec<String> = Vec::new();
            for id in &frontier {
                let mut neighbours: Vec<(scholara_models::ItemSummary, &'static str, Value)> =
                    Vec::new();
                for rel in self
                    .backend
                    .list_related(id.clone())
                    .await
                    .map_err(|e| McpError::internal_error(e.to_string(), None))?
                {
                    neighbours.push((rel, "related", Value::Null));
                }
                for group in &duplicate_groups {
                    if group.items.iter().any(|i| &i.id == id) {
                        let matched_on =
                            serde_json::to_value(group.matched_on).unwrap_or(Value::Null);
                        for other in &group.items {
                            if &other.id != id {
                                neighbours.push((other.clone(), "duplicate", matched_on.clone()));
                            }
                        }
                    }
                }
                for (summary, kind, matched_on) in neighbours {
                    let (a, b) = if id < &summary.id {
                        (id.clone(), summary.id.clone())
                    } else {
                        (summary.id.clone(), id.clone())
                    };
                    if seen_edges.insert((a.clone(), b.clone(), kind.to_owned())) {
                        let mut edge = json!({"source": a, "target": b, "kind": kind});
                        if !matched_on.is_null() {
                            edge["matched_on"] = matched_on;
                        }
                        edges.push(edge);
                    }
                    if !nodes.contains_key(&summary.id) {
                        if nodes.len() >= 200 {
                            truncated = true;
                            continue;
                        }
                        next.push(summary.id.clone());
                        nodes.insert(summary.id.clone(), summary_json(&summary));
                    }
                }
            }
            frontier = next;
            if frontier.is_empty() {
                break;
            }
        }
        Ok(text(json!({
            "root": root.id,
            "depth": depth,
            "nodes": nodes.into_values().collect::<Vec<_>>(),
            "edges": edges,
            "truncated": truncated,
            "note": "Edges are related-item links and duplicate groups stored in the library, not extracted bibliographic citations.",
        })))
    }

    async fn export_bibliography(&self, args: ExportArgs) -> Result<CallToolResult, McpError> {
        let mut items = Vec::with_capacity(args.ids.len());
        for id in &args.ids {
            items.push(self.fetch_item(id).await?);
        }
        let bib = scholara_bib::export_biblatex(&items)
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(text(json!({"biblatex": bib})))
    }

    /// Format one paper as an in-text citation plus its bibliography
    /// entry, in APA 7, MLA 9, Chicago author-date, IEEE or
    /// Vancouver (plain text, plus HTML when asked).
    async fn format_citation(&self, args: CiteArgs) -> Result<CallToolResult, McpError> {
        let style: scholara_bib::Style =
            args.style.as_deref().unwrap_or("apa").parse().map_err(
                |e: scholara_bib::BibError| McpError::invalid_params(e.to_string(), None),
            )?;
        let item = self.fetch_item(&args.id).await?;
        let mut result = json!({
            "id": item.id,
            "style": style.as_str(),
            "citation": scholara_bib::format_citation(&item, style),
            "bibliography_entry": scholara_bib::format_bibliography_entry(&item, style),
            "deep_link": deep_link(&item.id),
        });
        if args.html.unwrap_or(false) {
            result["citation_html"] = json!(scholara_bib::format_citation_html(&item, style));
            result["bibliography_entry_html"] =
                json!(scholara_bib::format_bibliography_entry_html(&item, style));
        }
        Ok(text(result))
    }

    /// Compare two papers.
    ///
    /// The comparison is metadata only — DOI, title, year, creators, tags.
    /// It answers the question an
    /// AI client actually asks: *"are these two records the same paper?"*
    /// and says how sure it is, instead of pretending to measure meaning.
    async fn compare_papers(&self, args: CompareArgs) -> Result<CallToolResult, McpError> {
        let first = self.fetch_item(&args.first).await?;
        let second = self.fetch_item(&args.second).await?;

        let same_doi = match (&first.doi, &second.doi) {
            (Some(a), Some(b)) => normalize_doi(a) == normalize_doi(b),
            _ => false,
        };
        let same_title = normalize_title(&first.title) == normalize_title(&second.title);

        let first_creators = creator_keys(&first.creators);
        let second_creators = creator_keys(&second.creators);
        let shared_creators: Vec<String> = first_creators
            .iter()
            .filter(|key| second_creators.contains(*key))
            .cloned()
            .collect();

        let shared_tags: Vec<String> = first
            .tags
            .iter()
            .filter(|tag| second.tags.contains(*tag))
            .cloned()
            .collect();
        let only_in_first: Vec<String> = first
            .tags
            .iter()
            .filter(|tag| !second.tags.contains(*tag))
            .cloned()
            .collect();
        let only_in_second: Vec<String> = second
            .tags
            .iter()
            .filter(|tag| !first.tags.contains(*tag))
            .cloned()
            .collect();

        let year_delta = match (first.year, second.year) {
            (Some(a), Some(b)) => Some(a - b),
            _ => None,
        };

        // A shared DOI settles it. A shared title only settles it when the
        // same people are on it.
        let verdict = if same_doi || (same_title && !shared_creators.is_empty()) {
            "same_paper"
        } else if same_title {
            "same_title"
        } else {
            "different"
        };

        Ok(text(json!({
            "first": paper_summary(&first),
            "second": paper_summary(&second),
            "comparison": {
                "same_doi": same_doi,
                "same_title": same_title,
                "same_type": first.item_type == second.item_type,
                "year_delta": year_delta,
                "shared_creators": shared_creators,
                "shared_tags": shared_tags,
                "only_in_first_tags": only_in_first,
                "only_in_second_tags": only_in_second,
            },
            "verdict": verdict,
        })))
    }

    async fn get_paper_chunks(&self, args: GetArgs) -> Result<CallToolResult, McpError> {
        // An unknown paper is the same error as `get_item`, not an empty
        // list that could be mistaken for "no chunks stored".
        self.fetch_item(&args.id).await?;
        let chunks = self
            .backend
            .item_chunks(args.id.clone())
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(text(json!({"id": args.id, "chunks": chunks})))
    }

    async fn create_annotation(&self, args: AnnotateArgs) -> Result<CallToolResult, McpError> {
        self.fetch_item(&args.item_id).await?;
        let now = now_ms();
        let annotation = scholara_models::Annotation {
            id: ulid::Ulid::new().to_string(),
            item_id: args.item_id.clone(),
            chunk_id: args.chunk_id,
            page: args.page,
            bbox: args.bbox.unwrap_or_else(|| "[]".to_owned()),
            text: args.text.unwrap_or_default(),
            note: args.note.unwrap_or_default(),
            color: args.color,
            created_at: now,
            updated_at: now,
        };
        let id = annotation.id.clone();
        self.backend
            .upsert_annotation(annotation)
            .await
            .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(text(
            json!({"id": id, "item_id": args.item_id, "saved": true}),
        ))
    }
}

/// The part of a paper the comparison is about.
fn paper_summary(item: &scholara_models::Item) -> Value {
    json!({
        "id": item.id,
        "title": item.title,
        "year": item.year,
        "doi": item.doi,
        "creators": item.creators.iter().map(|c| c.family_name.clone()).collect::<Vec<_>>(),
        "tags": item.tags,
        "deep_link": deep_link(&item.id),
    })
}

/// One list summary as a graph node / related entry.
fn summary_json(summary: &scholara_models::ItemSummary) -> Value {
    json!({
        "id": summary.id,
        "title": summary.title,
        "year": summary.year,
        "creators": summary.creators,
        "container_title": summary.container_title,
        "tags": summary.tags,
        "deep_link": deep_link(&summary.id),
    })
}

/// Clip a long string for a summary payload, on a char boundary.
fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let clipped: String = text.chars().take(max_chars).collect();
        format!("{clipped}…")
    }
}

/// A title reduced to its letters and digits, in lower case.
///
/// "Attention Is All You Need." and "attention is all you need" are the
/// same title as far as a duplicate check is concerned.
fn normalize_title(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// A DOI reduced to its bare form, so `https://doi.org/10.1/x` and
/// `10.1/X` are the same DOI.
fn normalize_doi(doi: &str) -> String {
    let trimmed = doi.trim();
    let bare = trimmed
        .strip_prefix("https://doi.org/")
        .or_else(|| trimmed.strip_prefix("http://doi.org/"))
        .or_else(|| trimmed.strip_prefix("doi:"))
        .unwrap_or(trimmed);
    bare.trim().to_lowercase()
}

/// The people of a paper, as comparable names.
fn creator_keys(creators: &[scholara_models::Creator]) -> Vec<String> {
    creators
        .iter()
        .map(|creator| {
            let family = creator.family_name.trim().to_lowercase();
            if family.is_empty() {
                creator.given_name.trim().to_lowercase()
            } else {
                family
            }
        })
        .filter(|name| !name.is_empty())
        .collect()
}

fn text(value: Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(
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
struct CreatorArgs {
    given_name: String,
    family_name: String,
    /// e.g. author (default), editor, translator.
    role: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema, Default)]
struct AddArgs {
    title: String,
    item_type: Option<String>,
    /// Full creator list, in order.
    creators: Option<Vec<CreatorArgs>>,
    /// Free-form date string, e.g. 2024-03-15.
    date: Option<String>,
    year: Option<i32>,
    url: Option<String>,
    abstract_text: Option<String>,
    tags: Option<Vec<String>>,
    /// Collection ids to file the paper into.
    collections: Option<Vec<String>>,
    doi: Option<String>,
    container_title: Option<String>,
    volume: Option<String>,
    issue: Option<String>,
    pages: Option<String>,
    publisher: Option<String>,
    isbn: Option<String>,
    issn: Option<String>,
    edition: Option<String>,
    arxiv_id: Option<String>,
    pmid: Option<String>,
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

#[derive(Debug, Deserialize, schemars::JsonSchema, Default)]
struct CiteArgs {
    /// The id of the paper to cite.
    id: String,
    /// Citation style: apa, mla, chicago-author-date, ieee or
    /// vancouver (default apa).
    style: Option<String>,
    /// Also return HTML variants (italics, linked DOI).
    html: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema, Default)]
struct AnnotateArgs {
    /// The paper being annotated.
    item_id: String,
    /// The highlighted text, when annotating a span of the paper.
    text: Option<String>,
    /// A free comment attached to the highlight.
    note: Option<String>,
    /// 0-based PDF page, when the annotation is grounded in a page.
    page: Option<i32>,
    /// The chunk this annotation is grounded in, when known.
    chunk_id: Option<i64>,
    /// Bounding box as JSON, e.g. `[[x0,y0,x1,y1]]` in PDF points.
    bbox: Option<String>,
    /// Highlight colour, when the caller chooses one.
    color: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema, Default)]
struct CompareArgs {
    /// The id of the first paper.
    first: String,
    /// The id of the second paper.
    second: String,
}

fn tool_def<T: schemars::JsonSchema + std::any::Any>(
    name: &'static str,
    description: &'static str,
) -> Tool {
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
        // rmcp 2.x model structs are #[non_exhaustive]: builders only.
        // `list_changed: Some(false)` is preserved explicitly — the
        // builder's `enable_tools()` alone would omit it from the wire.
        let mut tools = ToolsCapability::default();
        tools.list_changed = Some(false);
        ServerInfo::new(
            ServerCapabilities::builder()
                .enable_tools_with(tools)
                .build(),
        )
        .with_server_info(Implementation::new(
            "scholara-mcp",
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions("Local-first reference manager. Start with search_library.")
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult {
            tools: vec![
                tool_def::<SearchArgs>(
                    "search_library",
                    "Search the Scholara library by title keywords",
                ),
                tool_def::<SearchArgs>(
                    "search_full_text",
                    "Search inside indexed PDFs; returns grounded passages with page numbers and bounding boxes",
                ),
                tool_def::<GetArgs>(
                    "get_item",
                    "Fetch one full Scholara item by id, with related items, attachments and an annotations summary",
                ),
                tool_def::<GetArgs>(
                    "get_paper",
                    "Alias of get_item: fetch one full paper by id, with related items, attachments and an annotations summary",
                ),
                tool_def::<AddArgs>(
                    "add_paper",
                    "Add a paper with full rich metadata: creators, date, DOI/arXiv/PMID/ISBN/ISSN, container, volume, issue, pages, publisher, edition, URL, abstract, tags and collections",
                ),
                tool_def::<GraphArgs>(
                    "get_citation_graph",
                    "Library graph around an item to depth 1-3: related-item links and duplicate groups (not extracted bibliographic citations)",
                ),
                tool_def::<GraphArgs>(
                    "citation_graph",
                    "Alias of get_citation_graph: related-item and duplicate-group edges around an item",
                ),
                tool_def::<GetArgs>(
                    "get_paper_chunks",
                    "Retrieve the stored RAG text chunks of a paper, oldest first",
                ),
                tool_def::<AnnotateArgs>(
                    "create_annotation",
                    "Save a highlight/annotation on a paper",
                ),
                tool_def::<ExportArgs>("export_bibliography", "Export items as BibLaTeX"),
                tool_def::<CiteArgs>(
                    "format_citation",
                    "Format a paper as an in-text citation and bibliography entry in APA 7, MLA 9, Chicago author-date, IEEE or Vancouver",
                ),
                tool_def::<CompareArgs>(
                    "compare_papers",
                    "Compare two papers by DOI, title, year, creators and tags, and say whether they are the same paper",
                ),
            ],
            ..Default::default()
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        match request.name.as_ref() {
            "search_library" => self.search_library(parse(request.arguments)?).await,
            "search_full_text" => self.search_full_text(parse(request.arguments)?).await,
            "get_item" | "get_paper" => self.get_item(parse(request.arguments)?).await,
            "add_paper" => self.add_paper(parse(request.arguments)?).await,
            "get_citation_graph" | "citation_graph" => {
                self.get_citation_graph(parse(request.arguments)?).await
            }
            "get_paper_chunks" => self.get_paper_chunks(parse(request.arguments)?).await,
            "create_annotation" => self.create_annotation(parse(request.arguments)?).await,
            "export_bibliography" => self.export_bibliography(parse(request.arguments)?).await,
            "compare_papers" => self.compare_papers(parse(request.arguments)?).await,
            "format_citation" => self.format_citation(parse(request.arguments)?).await,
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
