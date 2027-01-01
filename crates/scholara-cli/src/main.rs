//! `scholara` CLI: list/add/delete/trash/restore/collections + IPC serve.
//!
//! Single-writer discipline (AGENTS.md §3.2): `scholara-d` owns
//! `library.sqlite` for writing. This CLI therefore ROUTES EVERY MUTATION
//! over `scholara-ipc` to the running daemon and never opens a competing
//! read-write connection. `--standalone` is the explicit escape hatch for
//! one-off use with no daemon running — it makes THIS process the sole
//! writer for the library file.
//!
//! Reads are always safe: they open the database READ-ONLY, which does not
//! conflict with the daemon's writer.

use clap::{Parser, Subcommand};
use scholara_models::{
    Collection, Creator, Item, ItemFilter, ItemSort, OpLogEntry, SavedSearch, SearchCondition,
    SearchMatchMode, deep_link,
};
// The transports a group can use: a shared folder, a Git repository, a WebDAV server.
use scholara_sync::Transport;
use std::path::{Path, PathBuf};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Ultra-lightweight local-first reference manager.
#[derive(Parser)]
#[command(name = "scholara", version)]
struct Cli {
    /// Library database path.
    #[arg(long, global = true, default_value = "./library.sqlite")]
    db: PathBuf,
    /// IPC socket of the running `scholara-d` daemon.
    #[arg(long, global = true)]
    socket: Option<PathBuf>,
    /// Write directly to the database instead of routing through the daemon.
    ///
    /// Use this ONLY when no `scholara-d` is running: it makes this process
    /// the single writer for the library file.
    #[arg(long, global = true)]
    standalone: bool,
    /// Settings file (theme commands, backup/restore). Defaults to the
    /// shared device settings the desktop app uses.
    #[arg(long, global = true)]
    settings: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum Cmd {
    /// Run the IPC daemon in the foreground (same as `scholara-d`).
    Serve {
        /// Socket path (default: platform socket, see `scholara_ipc::default_socket_path`).
        #[arg(long)]
        socket: Option<PathBuf>,
    },
    /// List items (keyset pages as JSON). Read-only.
    ///
    /// `--tag` is repeatable: `list --tag ml --tag vision` keeps papers
    /// carrying both tags; add `--tag-mode any` for papers carrying at
    /// least one. `--collection <id>` includes subcollections.
    List {
        #[arg(long)]
        query: Option<String>,
        /// Only papers with this tag (repeatable).
        #[arg(long = "tag")]
        tags: Vec<String>,
        /// How repeated `--tag` flags combine: `all` (default) or `any`.
        #[arg(long = "tag-mode", default_value = "all")]
        tag_mode: String,
        /// Only papers in this collection or its subcollections.
        #[arg(long)]
        collection: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Add by identifier (magic wand), or add a manual stub with a title.
    ///
    /// `scholara add --identifier 10.1000/xyz` (or an arXiv ID, ISBN or
    /// PMID) resolves the metadata from the free public APIs and tries
    /// to attach the legal open-access PDF. `scholara add --doi <doi>`
    /// with no title does the same. `scholara add --pdf <file.pdf>`
    /// identifies a dropped PDF from its first pages (DOI / arXiv ID /
    /// ISBN / title), resolves and attaches it — or saves a stub with
    /// the PDF attached when identification fails, so it is never
    /// lost. With a title, a manual stub is added exactly as given
    /// (no network).
    Add {
        title: Option<String>,
        /// DOI, arXiv ID, ISBN or PMID to resolve and add.
        #[arg(long)]
        identifier: Option<String>,
        /// A PDF file to identify from its first pages and add,
        /// with the file attached.
        #[arg(long)]
        pdf: Option<PathBuf>,
        /// Do not try to download the open-access PDF.
        #[arg(long)]
        no_pdf: bool,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        year: Option<i32>,
        /// An author as "Family, Given" (repeatable).
        #[arg(long = "author")]
        authors: Vec<String>,
        #[arg(long)]
        doi: Option<String>,
        /// Journal / proceedings / series name (manual add).
        #[arg(long)]
        container: Option<String>,
        #[arg(long)]
        volume: Option<String>,
        #[arg(long)]
        issue: Option<String>,
        #[arg(long)]
        pages: Option<String>,
        #[arg(long)]
        publisher: Option<String>,
        #[arg(long)]
        isbn: Option<String>,
        #[arg(long)]
        issn: Option<String>,
        #[arg(long)]
        edition: Option<String>,
        /// A tag for the item (repeatable, manual add).
        #[arg(long = "tag")]
        tags: Vec<String>,
    },
    /// Edit a paper's metadata. Only given fields change;
    /// `--clear <field>` empties one (doi, url, container, volume,
    /// issue, pages, publisher, isbn, issn, edition, arxiv, pmid,
    /// abstract, date, year).
    Edit {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        year: Option<i32>,
        #[arg(long)]
        date: Option<String>,
        /// Replace creators: "Family, Given" (repeatable).
        #[arg(long = "author")]
        authors: Vec<String>,
        #[arg(long)]
        doi: Option<String>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        container: Option<String>,
        #[arg(long)]
        volume: Option<String>,
        #[arg(long)]
        issue: Option<String>,
        #[arg(long)]
        pages: Option<String>,
        #[arg(long)]
        publisher: Option<String>,
        #[arg(long)]
        isbn: Option<String>,
        #[arg(long)]
        issn: Option<String>,
        #[arg(long)]
        edition: Option<String>,
        #[arg(long)]
        arxiv: Option<String>,
        #[arg(long)]
        pmid: Option<String>,
        #[arg(long = "abstract")]
        abstract_text: Option<String>,
        #[arg(long = "clear")]
        clear: Vec<String>,
    },
    /// Soft-delete papers: move them to the trash (tombstone + op_log).
    /// One id or many: `delete <id> [<id>…]`.
    Delete {
        /// Paper ids to move to the trash.
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Merge a duplicate record into the one to keep: missing fields,
    /// tags, collections, notes and attachments move across, then the
    /// duplicate goes to the trash.
    Merge {
        /// The record to keep.
        keep: String,
        /// The duplicate to merge in and trash.
        drop: String,
    },
    /// List the trash, most recently trashed first (keyset page as JSON).
    /// Read-only: `updated_at` on each row is when it was trashed.
    Trash {
        /// Print only the exact trash count.
        #[arg(long)]
        count: bool,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Keyset cursor from a previous `trash` page.
        #[arg(long)]
        cursor: Option<String>,
    },
    /// Restore a trashed paper to the library — or, when the argument
    /// is a backup archive (an existing file, or a `.zip` path),
    /// restore the whole library from that backup. Backup restore
    /// validates the archive, makes timestamped safety copies of the
    /// current library and settings beside them, and needs `--yes`.
    /// With a daemon running it routes through the daemon (the single
    /// writer swaps its own connection); `--standalone` restore is
    /// refused while a daemon is listening.
    Restore {
        /// A trashed paper id, or a backup `.zip` path.
        target: String,
        /// Confirm replacing the library from a backup archive.
        #[arg(long)]
        yes: bool,
    },
    /// Back up the whole library to one `.zip`: database snapshot,
    /// settings, and every referenced attachment blob (docs/BACKUP.md).
    /// Routes through the daemon when one is running.
    Backup {
        /// Where to write the backup archive.
        path: PathBuf,
    },
    /// Check for a newer Scholara release on GitHub, and update this
    /// CLI in place (with a backup of the old binary) after asking.
    /// `update --check` only reports; `update` asks first unless
    /// `--yes` is given. Never touches the library or the daemon.
    Update {
        /// Only check and report; download and install nothing.
        #[arg(long)]
        check: bool,
        /// Skip the confirmation prompt.
        #[arg(long)]
        yes: bool,
    },
    /// Colour themes: the built-ins (Midnight, Parchment, Ink) and your
    /// custom themes, in the settings file the desktop app uses.
    /// `theme list`, `theme apply <name>`, `theme import <file>`,
    /// `theme export <name> <file>`, `theme delete <name>`.
    Theme {
        /// What to do.
        #[command(subcommand)]
        action: ThemeAction,
    },
    /// Permanently delete a trashed item. Trash-only: a live item must
    /// go through `delete` first. This cannot be undone.
    #[command(name = "delete-permanent", alias = "purge")]
    DeletePermanent { id: String },
    /// Permanently delete every trashed item. Needs `--yes`.
    #[command(name = "empty-trash")]
    EmptyTrash {
        /// Confirm the permanent deletion.
        #[arg(long)]
        yes: bool,
    },
    /// Export the library in an interchange format. Read-only.
    Export {
        /// `biblatex` (default), `bibtex`, `ris`, `csl-json` or `csv`.
        #[arg(long, default_value = "biblatex")]
        format: String,
        /// Write to this file instead of stdout.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Print in-text citations for papers, in a citation style.
    /// Read-only.
    ///
    /// Styles: `apa` (APA 7), `mla` (MLA 9), `chicago-author-date`,
    /// `ieee` and `vancouver`. Numbered styles (IEEE, Vancouver)
    /// number the papers in the order given. `--bibliography`
    /// prints full bibliography entries instead of in-text
    /// citations; `--html` prints HTML with italic containers and
    /// linked DOIs; `--json` wraps the result as JSON.
    Cite {
        /// Citation style: apa, mla, chicago-author-date, ieee or
        /// vancouver.
        #[arg(long, default_value = "apa")]
        style: String,
        /// Print HTML instead of plain text.
        #[arg(long)]
        html: bool,
        /// Print bibliography entries instead of in-text citations.
        #[arg(long)]
        bibliography: bool,
        /// Print JSON instead of plain text.
        #[arg(long)]
        json: bool,
        /// Paper ids to cite (at least one).
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Print a formatted bibliography. Read-only.
    ///
    /// With no ids, every paper in the library is included.
    /// APA/MLA/Chicago sort alphabetically; IEEE/Vancouver keep the
    /// order given (library order when no ids are given) and number
    /// the entries.
    Bibliography {
        /// Citation style: apa, mla, chicago-author-date, ieee or
        /// vancouver.
        #[arg(long, default_value = "apa")]
        style: String,
        /// Print HTML (`<p>` per entry) instead of plain text.
        #[arg(long)]
        html: bool,
        /// Print JSON instead of plain text.
        #[arg(long)]
        json: bool,
        /// Paper ids to include (default: the whole library).
        ids: Vec<String>,
    },
    /// Import items from a BibTeX (.bib), RIS (.ris), CSL-JSON
    /// (.json) or CSV (.csv) file.
    ///
    /// Records the library already holds (matched by DOI, then ISBN,
    /// then normalised title) are skipped, not duplicated; malformed
    /// CSV rows / CSL records are reported and skipped. Mutations
    /// route through the daemon like `add` does; pass `--standalone`
    /// only when no daemon is running.
    Import {
        /// The .bib, .ris, .json or .csv file to import.
        file: PathBuf,
        /// `bibtex`, `ris`, `csl-json` or `csv`; default: guessed
        /// from the file extension.
        #[arg(long)]
        format: Option<String>,
    },
    /// Collections: `collection create "NAME" [--parent ID]` makes a
    /// (sub)collection, `collection list` prints the tree as JSON,
    /// `collection rename <id> "NAME" [--parent ID|--top-level]` renames
    /// or moves one, `collection delete <id>` deletes one (papers stay;
    /// subcollections move up to its parent). The older flat form
    /// `collection "NAME" [--parent ID]` still creates.
    Collection {
        #[command(subcommand)]
        action: Option<CollectionAction>,
        /// Collection name (flat create form).
        name: Option<String>,
        /// Parent collection id (flat create form).
        #[arg(long)]
        parent: Option<String>,
    },
    /// Set up a group, or ask what the group holds.
    ///
    /// A group is a Git repository the members share: the operation log
    /// lives in it as ordinary files, so the group gets the history, the
    /// blame and the pull request for free.
    Group {
        /// What to do.
        #[command(subcommand)]
        action: GroupAction,
    },
    /// Exchange the operation log with a peer, a shared folder or a group.
    ///
    /// A group library is a shared place: every member points their app at
    /// the same folder or the same Git repository, and the operations are
    /// merged there (last writer wins).
    Sync {
        /// The op-log file, the shared folder, or the local clone of the
        /// group's repo.
        path: PathBuf,
        /// Where the operations travel: `file`, `folder`, `git`, `webdav`
        /// or `s3`.
        #[arg(long, default_value = "file")]
        transport: String,
        /// The group's remote: the git URL, the webdav collection URL, or
        /// the S3/R2 endpoint. WebDAV credentials come from
        /// SCHOLARA_WEBDAV_USERNAME / SCHOLARA_WEBDAV_PASSWORD; S3 bucket,
        /// prefix, region and keys from SCHOLARA_S3_BUCKET /
        /// SCHOLARA_S3_PREFIX / SCHOLARA_S3_REGION (R2: `auto`) and
        /// SCHOLARA_S3_ACCESS_KEY_ID / SCHOLARA_S3_SECRET_ACCESS_KEY
        /// (or the AWS_* spellings). Keys are read from the environment
        /// only and are never stored.
        #[arg(long, default_value = "")]
        remote: String,
        /// The group's branch — the git transport.
        #[arg(long, default_value = "main")]
        branch: String,
    },
    /// Saved searches (smart collections): named conditions, live results.
    #[command(name = "saved-search")]
    SavedSearch {
        #[command(subcommand)]
        action: SavedSearchAction,
    },
    /// Set reading status (unread|reading|read) and/or priority 0-3.
    Status {
        id: String,
        status: Option<String>,
        #[arg(long)]
        priority: Option<i64>,
    },
    /// Check CrossRef for retraction/update notices (one paper, or --all).
    Retractions {
        id: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    /// Related items: list, link or unlink two papers.
    Related {
        id: String,
        #[arg(long)]
        link: Option<String>,
        #[arg(long)]
        unlink: Option<String>,
    },
    /// RSS/Atom feeds: list, add, delete, refresh into a collection.
    Feed {
        #[command(subcommand)]
        action: FeedAction,
    },
    /// The reading queue: unread/reading papers, priority first.
    Queue {
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Tag management: list, rename/merge, colour, delete, add/remove.
    Tag {
        #[command(subcommand)]
        action: TagAction,
    },
    /// Attach a PDF file to a paper (indexes it for full-text search).
    Attach {
        /// The paper id.
        id: String,
        /// The PDF file to attach.
        file: PathBuf,
    },
    /// Index attached PDFs for full-text search (backfill).
    ///
    /// New attachments index automatically in the daemon; this catches
    /// PDFs attached before indexing existed. `--force` re-indexes all.
    Index {
        /// Re-index every attachment, not only unindexed ones.
        #[arg(long)]
        force: bool,
    },
    /// Search the library.
    ///
    /// Without `--semantic` this is the same text search the app does.
    /// With `--semantic` the papers are ranked by how close their embedding
    /// is to the query — no model download, no network, all local.
    Search {
        /// The words to look for.
        query: String,
        /// Rank by embedding similarity instead of the text index.
        #[arg(long)]
        semantic: bool,
        /// Search inside indexed PDFs; prints grounded passages with
        /// page numbers instead of papers.
        #[arg(long)]
        full_text: bool,
        /// How many results to print.
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// How many papers to scan in a semantic search.
        #[arg(long, default_value_t = 500)]
        scan: usize,
    },
}

/// `scholara theme …` actions.
#[derive(Subcommand)]
enum ThemeAction {
    /// List built-in and custom themes; the active one is marked.
    List,
    /// Make a theme the active scheme (built-in or custom name).
    Apply {
        /// Theme name (quote names with spaces).
        name: String,
    },
    /// Import a custom theme from a JSON file (see docs/THEMES.md for
    /// the theme format). Does not change the active scheme.
    Import {
        /// The theme JSON file.
        file: PathBuf,
    },
    /// Export a theme (built-in or custom) as JSON.
    Export {
        /// Theme name (quote names with spaces).
        name: String,
        /// Where to write the theme JSON.
        file: PathBuf,
    },
    /// Delete a custom theme. Built-ins cannot be deleted; deleting
    /// the active custom theme falls back to the last built-in.
    Delete {
        /// Custom theme name (quote names with spaces).
        name: String,
    },
}

/// Where a mutation is routed.
enum Writer {
    /// Routed to the running daemon over IPC — the daemon is the single writer.
    Daemon(scholara_ipc::Client),
    /// This process is the single writer (explicit `--standalone`).
    Local(Box<scholara_core::AppEngine>),
}

impl Writer {
    async fn upsert_item(&mut self, item: &Item) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request("library.upsert", serde_json::json!({ "item": item }))
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e.upsert_item(item).map_err(|e| e.to_string()),
        }
    }

    /// The record this library already holds for `item`, if any:
    /// `(id, title, matched_on)` by DOI/ISBN/arXiv/PMID/title.
    async fn find_duplicate(
        &mut self,
        item: &Item,
    ) -> Result<Option<(String, String, String)>, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.duplicates.check",
                        serde_json::json!({ "item": item }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                match v.get("duplicate") {
                    Some(serde_json::Value::Null) | None => Ok(None),
                    Some(hit) => Ok(Some((
                        hit["id"].as_str().unwrap_or_default().to_string(),
                        hit["title"].as_str().unwrap_or_default().to_string(),
                        hit["matched_on"].as_str().unwrap_or_default().to_string(),
                    ))),
                }
            }
            Writer::Local(e) => e.find_existing_duplicate(item).map_err(|e| e.to_string()),
        }
    }

    async fn list_collections(&mut self) -> Result<Vec<Collection>, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request("library.collections.list", serde_json::json!({}))
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v["collections"].clone()).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e.list_collections().map_err(|e| e.to_string()),
        }
    }

    async fn add_by_identifier(
        &mut self,
        identifier: &str,
        download_pdf: bool,
    ) -> Result<scholara_models::AddIdentifierOutcome, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.add_by_identifier",
                        serde_json::json!({
                            "identifier": identifier,
                            "download_pdf": download_pdf,
                        }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v["outcome"].clone()).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e
                .add_by_identifier(identifier, download_pdf)
                .await
                .map_err(|e| e.to_string()),
        }
    }

    async fn add_pdf(&mut self, file: &Path) -> Result<scholara_models::AddPdfOutcome, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.add_pdf",
                        serde_json::json!({ "path": file.to_string_lossy() }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v["outcome"].clone()).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e.add_pdf(file).await.map_err(|e| e.to_string()),
        }
    }

    async fn merge_items(&mut self, keep: &str, drop: &str) -> Result<Item, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.duplicates.merge",
                        serde_json::json!({ "keep_id": keep, "drop_id": drop }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v["item"].clone()).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e
                .merge_items(keep, drop, now_ms())
                .map_err(|e| e.to_string()),
        }
    }

    async fn delete_item(&mut self, id: &str, now_millis: i64) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.delete",
                        serde_json::json!({ "id": id, "now_millis": now_millis }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e.delete_item(id, now_millis).map_err(|e| e.to_string()),
        }
    }

    /// Move many papers to the trash: `(deleted, failed)` as JSON-ready
    /// values. One failure does not stop the rest.
    async fn delete_many(
        &mut self,
        ids: &[String],
        now_millis: i64,
    ) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => c
                .request(
                    "library.delete_many",
                    serde_json::json!({ "ids": ids, "now_millis": now_millis }),
                )
                .await
                .map_err(|e| e.to_string()),
            Writer::Local(e) => {
                let (deleted, failed) = e.delete_items(ids, now_millis);
                Ok(serde_json::json!({
                    "deleted": deleted,
                    "failed": failed
                        .into_iter()
                        .map(|(id, error)| serde_json::json!({"id": id, "error": error}))
                        .collect::<Vec<_>>(),
                }))
            }
        }
    }

    async fn restore_item(&mut self, id: &str, now_millis: i64) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.restore",
                        serde_json::json!({ "id": id, "now_millis": now_millis }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e.restore_item(id, now_millis).map_err(|e| e.to_string()),
        }
    }

    async fn delete_item_permanent(
        &mut self,
        id: &str,
        now_millis: i64,
    ) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.delete_permanent",
                        serde_json::json!({ "id": id, "now_millis": now_millis }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e
                .delete_item_permanent(id, now_millis)
                .map_err(|e| e.to_string()),
        }
    }

    /// Exchange the operation log with a peer file, a shared folder or a
    /// group repo.
    ///
    /// The daemon is the single writer, so the exchange goes through it;
    /// in standalone mode this process is the writer and does it itself.
    async fn empty_trash(&mut self, now_millis: i64) -> Result<usize, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.trash.empty",
                        serde_json::json!({ "now_millis": now_millis }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(v["emptied"].as_u64().unwrap_or(0) as usize)
            }
            Writer::Local(e) => e.empty_trash(now_millis).map_err(|e| e.to_string()),
        }
    }

    async fn sync(
        &mut self,
        path: &Path,
        transport: &str,
        remote: &str,
        branch: &str,
    ) -> Result<serde_json::Value, String> {
        // WebDAV credentials ride the environment, never the op log.
        let dav_user = std::env::var("SCHOLARA_WEBDAV_USERNAME").unwrap_or_default();
        let dav_pass = std::env::var("SCHOLARA_WEBDAV_PASSWORD").unwrap_or_default();
        // S3/R2 likewise: bucket/prefix/region and keys from the
        // environment only, never stored.
        let s3 = scholara_sync::S3Config::from_env();
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.sync.run",
                        serde_json::json!({
                            "path": path.to_string_lossy(),
                            "transport": transport,
                            "remote": remote,
                            "branch": branch,
                            "username": dav_user,
                            "password": dav_pass,
                            "s3_bucket": s3.bucket,
                            "s3_prefix": s3.prefix,
                            "s3_region": s3.region,
                            "s3_access_key_id": s3.access_key_id,
                            "s3_secret_access_key": s3.secret_access_key,
                            "s3_session_token": s3.session_token.unwrap_or_default(),
                        }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(v)
            }
            Writer::Local(e) => {
                let outcome = match transport {
                    "folder" => e
                        .sync_transport(&scholara_sync::FolderTransport::new(path))
                        .map_err(|e| e.to_string())?,
                    "git" => e
                        .sync_transport(&scholara_sync::GitTransport::new(path, remote, branch))
                        .map_err(|e| e.to_string())?,
                    "webdav" => {
                        let t = scholara_sync::WebDavTransport::new(
                            remote,
                            dav_user.as_str(),
                            dav_pass.as_str(),
                        );
                        // The blocking reqwest client cannot run on an
                        // async worker; block_in_place parks this one
                        // properly (multi-thread runtime, see main).
                        tokio::task::block_in_place(|| e.sync_transport(&t))
                            .map_err(|e| e.to_string())?
                    }
                    "s3" => {
                        let config = s3.with_overrides(remote, "", "", "");
                        let t = scholara_sync::S3Transport::new(config);
                        tokio::task::block_in_place(|| e.sync_transport(&t))
                            .map_err(|e| e.to_string())?
                    }
                    _ => e.sync_ops(path).map_err(|e| e.to_string())?,
                };
                Ok(serde_json::json!({
                    "applied": outcome.applied,
                    "skipped": outcome.skipped,
                    "exported": outcome.exported,
                    "blobs_uploaded": outcome.blobs_uploaded,
                    "blobs_downloaded": outcome.blobs_downloaded,
                    "blobs_missing": outcome.blobs_missing,
                    "blobs_rejected": outcome.blobs_rejected,
                    "blobs_skipped_too_large": outcome.blobs_skipped_too_large,
                }))
            }
        }
    }

    async fn upsert_saved_search(
        &mut self,
        search: &SavedSearch,
        now_millis: i64,
    ) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.saved_searches.upsert",
                        serde_json::json!({"saved_search": search, "now_millis": now_millis}),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v["entry"].clone()).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e
                .upsert_saved_search(search, now_millis)
                .map_err(|e| e.to_string()),
        }
    }

    async fn delete_saved_search(
        &mut self,
        id: &str,
        now_millis: i64,
    ) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.saved_searches.delete",
                        serde_json::json!({"id": id, "now_millis": now_millis}),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v["entry"].clone()).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e
                .delete_saved_search(id, now_millis)
                .map_err(|e| e.to_string()),
        }
    }

    async fn set_reading_state(
        &mut self,
        id: &str,
        status: Option<&str>,
        priority: Option<i64>,
    ) -> Result<(), String> {
        match self {
            Writer::Daemon(c) => c
                .request(
                    "library.reading.set",
                    serde_json::json!({ "id": id, "status": status, "priority": priority }),
                )
                .await
                .map(|_| ())
                .map_err(|e| e.to_string()),
            Writer::Local(e) => e
                .set_reading_state(id, status, priority)
                .map_err(|e| e.to_string()),
        }
    }

    async fn check_retractions(
        &mut self,
        id: Option<&str>,
        limit: usize,
    ) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => {
                if let Some(id) = id {
                    c.request("library.retraction.check", serde_json::json!({"id": id}))
                        .await
                        .map_err(|e| e.to_string())
                } else {
                    c.request(
                        "library.retraction.check_all",
                        serde_json::json!({"limit": limit}),
                    )
                    .await
                    .map_err(|e| e.to_string())
                }
            }
            Writer::Local(e) => {
                if let Some(id) = id {
                    e.check_retraction(id)
                        .await
                        .map(|result| serde_json::json!({"result": result}))
                        .map_err(|e| e.to_string())
                } else {
                    e.check_retractions(limit)
                        .await
                        .map(|report| serde_json::json!({"report": report}))
                        .map_err(|e| e.to_string())
                }
            }
        }
    }

    async fn related(
        &mut self,
        id: &str,
        other: Option<&str>,
        link: bool,
    ) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => {
                let method = if link {
                    "library.related.link"
                } else {
                    "library.related.unlink"
                };
                c.request(
                    method,
                    serde_json::json!({"id": id, "other_id": other, "now_millis": now_ms()}),
                )
                .await
                .map_err(|e| e.to_string())
            }
            Writer::Local(e) => {
                let other = other.ok_or("need other id")?;
                let entry = if link {
                    e.link_items(id, other, now_ms())
                } else {
                    e.unlink_items(id, other, now_ms())
                };
                entry
                    .map(|entry| serde_json::json!({"entry": entry}))
                    .map_err(|e| e.to_string())
            }
        }
    }

    async fn feed_add(
        &mut self,
        name: &str,
        url: &str,
        collection: Option<&str>,
    ) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => c.request("library.feeds.add", serde_json::json!({"name": name, "url": url, "collection_id": collection, "now_millis": now_ms()})).await.map_err(|e| e.to_string()),
            Writer::Local(e) => e.add_feed(name, url, collection, now_ms()).map(|feed| serde_json::json!({"feed": feed})).map_err(|e| e.to_string()),
        }
    }
    async fn feed_delete(&mut self, id: &str) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => c
                .request("library.feeds.delete", serde_json::json!({"id": id}))
                .await
                .map_err(|e| e.to_string()),
            Writer::Local(e) => e
                .delete_feed(id)
                .map(|deleted| serde_json::json!({"deleted": deleted}))
                .map_err(|e| e.to_string()),
        }
    }
    async fn feed_refresh(&mut self, id: &str) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => c
                .request("library.feeds.refresh", serde_json::json!({"id": id}))
                .await
                .map_err(|e| e.to_string()),
            Writer::Local(e) => e
                .refresh_feed(id)
                .await
                .map(|report| serde_json::json!({"report": report}))
                .map_err(|e| e.to_string()),
        }
    }

    async fn update_item_metadata(
        &mut self,
        id: &str,
        patch: &scholara_models::ItemMetadataPatch,
    ) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => c
                .request(
                    "library.item.update",
                    serde_json::json!({ "id": id, "patch": patch, "now_millis": now_ms() }),
                )
                .await
                .map_err(|e| e.to_string()),
            Writer::Local(e) => e
                .update_item_metadata(id, patch.clone(), now_ms())
                .map(|item| serde_json::json!({ "item": item }))
                .map_err(|e| e.to_string()),
        }
    }

    async fn update_tag(
        &mut self,
        name: &str,
        new_name: &str,
        color: Option<Option<&str>>,
    ) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => {
                let mut params = serde_json::json!({
                    "name": name, "new_name": new_name, "now_millis": now_ms(),
                });
                if let Some(color) = color {
                    params["color"] = serde_json::json!(color);
                }
                c.request("library.tags.update", params)
                    .await
                    .map_err(|e| e.to_string())
            }
            Writer::Local(e) => e
                .update_tag(name, new_name, color, now_ms())
                .map(|o| serde_json::to_value(o).unwrap_or(serde_json::Value::Null))
                .map_err(|e| e.to_string()),
        }
    }

    async fn delete_tag(&mut self, name: &str) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => c
                .request(
                    "library.tags.delete",
                    serde_json::json!({ "name": name, "now_millis": now_ms() }),
                )
                .await
                .map_err(|e| e.to_string()),
            Writer::Local(e) => e
                .delete_tag(name, now_ms())
                .map(|o| serde_json::to_value(o).unwrap_or(serde_json::Value::Null))
                .map_err(|e| e.to_string()),
        }
    }

    async fn set_item_tags(
        &mut self,
        id: &str,
        tags: Vec<String>,
    ) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => c
                .request(
                    "library.item.tags.set",
                    serde_json::json!({ "id": id, "tags": tags, "now_millis": now_ms() }),
                )
                .await
                .map_err(|e| e.to_string()),
            Writer::Local(e) => e
                .set_item_tags(id, tags, now_ms())
                .map(|item| serde_json::json!({ "item": item }))
                .map_err(|e| e.to_string()),
        }
    }

    async fn attach_pdf(
        &mut self,
        id: &str,
        file: &std::path::Path,
    ) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => c
                .request(
                    "library.attachment.add",
                    serde_json::json!({ "item_id": id, "path": file.to_string_lossy() }),
                )
                .await
                .map_err(|e| e.to_string()),
            Writer::Local(e) => tokio::task::block_in_place(|| e.attach_pdf(id, file))
                .map(|a| serde_json::json!({ "attachment": a }))
                .map_err(|e| e.to_string()),
        }
    }

    async fn index_backfill(&mut self, force: bool) -> Result<serde_json::Value, String> {
        match self {
            Writer::Daemon(c) => c
                .request("library.index.run", serde_json::json!({ "force": force }))
                .await
                .map_err(|e| e.to_string()),
            Writer::Local(e) => tokio::task::block_in_place(|| e.index_backfill(force))
                .map(|r| serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
                .map_err(|e| e.to_string()),
        }
    }

    async fn upsert_collection(
        &mut self,
        col: &Collection,
        now_millis: i64,
    ) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.collections.upsert",
                        serde_json::json!({ "collection": col, "now_millis": now_millis }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e
                .upsert_collection(col, now_millis)
                .map_err(|e| e.to_string()),
        }
    }

    async fn delete_collection(&mut self, id: &str, now_millis: i64) -> Result<OpLogEntry, String> {
        match self {
            Writer::Daemon(c) => {
                let v = c
                    .request(
                        "library.collections.delete",
                        serde_json::json!({ "id": id, "now_millis": now_millis }),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::from_value(v).map_err(|e| e.to_string())
            }
            Writer::Local(e) => e
                .delete_collection(id, now_millis)
                .map_err(|e| e.to_string()),
        }
    }
}

/// What `scholara collection` can do.
#[derive(Subcommand)]
enum CollectionAction {
    /// Create a collection, optionally under a parent.
    Create {
        name: String,
        /// Parent collection id (makes this a subcollection).
        #[arg(long)]
        parent: Option<String>,
    },
    /// List collections as JSON, in tree order with `depth`.
    List,
    /// Rename a collection, and optionally move it.
    Rename {
        id: String,
        name: String,
        /// Move under this parent collection id.
        #[arg(long, conflicts_with = "top_level")]
        parent: Option<String>,
        /// Move to the top level.
        #[arg(long)]
        top_level: bool,
    },
    /// Delete a collection. Papers stay; subcollections move up to
    /// the deleted collection's parent.
    Delete { id: String },
}

/// What `scholara feed` can do.
#[derive(Subcommand)]
enum FeedAction {
    /// List subscriptions. Read-only.
    List,
    /// Subscribe; entries file into a collection named after the feed
    /// unless --collection gives a collection id.
    Add {
        name: String,
        url: String,
        #[arg(long)]
        collection: Option<String>,
    },
    /// Delete a subscription (saved papers stay).
    Delete { id: String },
    /// Refresh one feed, or all with --all.
    Refresh {
        id: Option<String>,
        #[arg(long)]
        all: bool,
    },
}

/// What `scholara tag` can do.
#[derive(Subcommand)]
enum TagAction {
    /// List tags with colours and live counts. Read-only.
    List,
    /// Rename a tag (renaming onto an existing tag merges them).
    Rename { old: String, new: String },
    /// Set a tag colour (`#rrggbb`), or `--clear` to remove it.
    Color {
        name: String,
        /// The colour, e.g. `#38bdf8`.
        hex: Option<String>,
        #[arg(long)]
        clear: bool,
    },
    /// Delete a tag (papers stay).
    Delete { name: String },
    /// Add a tag to a paper.
    Add { id: String, tag: String },
    /// Remove a tag from a paper.
    Remove { id: String, tag: String },
}

/// What `scholara saved-search` can do.
#[derive(Subcommand)]
enum SavedSearchAction {
    /// List saved searches with live counts. Read-only.
    List,
    /// Create a saved search.
    ///
    /// Conditions are `field:operator:value`, e.g.
    /// `--condition tag:is:ml --condition year:greater_than:2020`.
    /// Fields: title, creator, tag, collection, item_type, year, doi,
    /// container, publisher, abstract, favorite, unfiled, has_pdf,
    /// reading_status, priority, retracted. Operators: contains, is,
    /// is_not, starts_with, greater_than, less_than, is_empty,
    /// is_not_empty.
    Create {
        name: String,
        /// `all` conditions must match, or `any` one of them.
        #[arg(long = "match", default_value = "all")]
        match_mode: String,
        #[arg(long = "condition", required = true)]
        conditions: Vec<String>,
    },
    /// Delete a saved search by id.
    Delete { id: String },
    /// The live results of a saved search. Read-only.
    Items {
        id: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}

/// What `scholara group` can do.
#[derive(Subcommand)]
enum GroupAction {
    /// Prepare the local copy of the group's repository.
    Init {
        /// Where the group's repository lives on this machine.
        #[arg(default_value = "papers-group")]
        path: PathBuf,
        /// The group's remote — a URL, or a path to a bare repository.
        #[arg(long)]
        remote: String,
        /// The branch the group shares.
        #[arg(long, default_value = "main")]
        branch: String,
    },
    /// What the group holds, and what this library has of it.
    Status {
        /// Where the group's repository lives on this machine.
        #[arg(default_value = "papers-group")]
        path: PathBuf,
        /// The group's remote — a URL, or a path to a bare repository.
        #[arg(long, default_value = "")]
        remote: String,
        /// The branch the group shares.
        #[arg(long, default_value = "main")]
        branch: String,
    },
}

/// Everything the command handlers need, split out of `Cli` so the
/// subcommand's own fields can be moved without borrowing the whole CLI.
struct Ctx {
    db: PathBuf,
    socket: Option<PathBuf>,
    standalone: bool,
    settings: Option<PathBuf>,
}

impl Ctx {
    /// The settings file theme/backup commands operate on: the explicit
    /// `--settings`, else the shared device file the desktop app uses.
    fn settings_path(&self) -> PathBuf {
        self.settings
            .clone()
            .unwrap_or_else(scholara_core::settings_file::settings_path)
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn default_socket() -> PathBuf {
    scholara_ipc::default_socket_path()
}

/// Connect to the running daemon, with an actionable error when it is down.
async fn connect_daemon(sock: &Path, db: &Path) -> Result<scholara_ipc::Client, String> {
    match scholara_ipc::Client::connect(sock).await {
        Ok(c) => Ok(c),
        Err(e) => Err(format!(
            "no scholara-d listening on {} ({e})\n\
             hint: start the daemon with `scholara-d --db {}`, or pass --standalone to write directly",
            sock.display(),
            db.display()
        )),
    }
}

/// `scholara update [--check] [--yes]`.
///
/// Shared checker: `scholara_core::update` (same code as the desktop
/// app). A check records `last_check_unix` in settings.json so the
/// desktop's once-a-day automatic check stays honest. Installing
/// downloads the CLI archive for this OS/arch, verifies size/digest,
/// extracts the `scholara` binary and replaces the running executable
/// only after consent, keeping a timestamped backup beside it. Any
/// failure leaves the current binary untouched and says where the
/// download is. Offline is a plain error, exit 1.
async fn update_command(ctx: &Ctx, check_only: bool, yes: bool) {
    use scholara_core::update;
    let current = env!("CARGO_PKG_VERSION");
    let platform = update::Platform::current(update::InstallKind::Cli);
    let settings_path = ctx.settings_path();
    let result = update::fetch_newest(current, &platform).await;
    // Record the attempt either way (best effort: a settings write
    // failure must not fail an update check).
    let mut prefs = update::load_update_prefs(&settings_path);
    prefs.last_check_unix = update::now_unix();
    let _ = update::save_update_prefs(&settings_path, &prefs);
    let info = match result {
        Ok(Some(info)) => info,
        Ok(None) => {
            println!("scholara {current} — no release found on GitHub yet");
            return;
        }
        Err(e) => {
            eprintln!("update: {e}");
            std::process::exit(1);
        }
    };
    if !update::is_newer(&info.tag, current) {
        println!(
            "scholara {current} is up to date (latest release: {})",
            info.tag
        );
        return;
    }
    println!("Update available: {} (you have {current})", info.tag);
    println!("Release: {}", info.page_url);
    let Some(asset) = info.asset() else {
        println!("No CLI download for this platform in that release — see the release page.");
        return;
    };
    println!("Download: {} ({} bytes)", asset.name, asset.size);
    if check_only {
        println!("Run `scholara update` to install it.");
        return;
    }
    if !yes {
        use std::io::Write;
        print!("Download and replace this scholara binary (a backup is kept)? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        if std::io::stdin().read_line(&mut answer).is_err()
            || !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
        {
            println!("Not updating.");
            return;
        }
    }
    let dir = update::downloads_dir();
    let archive = match update::download_asset(&asset, &dir).await {
        Ok(path) => path,
        Err(e) => {
            eprintln!("update: {e}");
            std::process::exit(1);
        }
    };
    println!("Downloaded and verified: {}", archive.display());
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("update: cannot locate the running binary: {e}");
            println!("{}", update::install_instructions(&platform, &archive));
            std::process::exit(1);
        }
    };
    let staged = match update::extract_cli_binary(&archive, &dir) {
        Ok(path) => path,
        Err(e) => {
            eprintln!("update: {e}");
            println!("{}", update::install_instructions(&platform, &archive));
            std::process::exit(1);
        }
    };
    match update::replace_with_backup(&staged, &exe) {
        Ok(backup) => {
            println!("Updated {} -> {}", current, info.tag);
            println!("Previous binary kept at {}", backup.display());
            println!("Restart scholara-d if it is running, so the daemon matches.");
        }
        Err(e) => {
            eprintln!("update: {e}");
            println!("{}", update::install_instructions(&platform, &archive));
            std::process::exit(1);
        }
    }
}

fn main() {
    // Windows gives the main thread a 1 MiB stack; the CLI dispatch +
    // engine call chain (add-by-identifier, PDF identification, sync)
    // overflows it in debug builds. Run on a worker thread with a
    // generous stack, like rustc itself does.
    let child = std::thread::Builder::new()
        .name("scholara-main".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime")
                .block_on(run());
        })
        .expect("spawn main thread");
    if child.join().is_err() {
        std::process::exit(1);
    }
}

async fn run() {
    let cli = Cli::parse();
    let Cli {
        db,
        socket,
        standalone,
        settings,
        cmd,
    } = cli;
    let ctx = Ctx {
        db,
        socket,
        standalone,
        settings,
    };
    match cmd {
        // `serve` IS the daemon: it owns the write connection by definition.
        Cmd::Serve { socket } => {
            let sock = socket.unwrap_or_else(default_socket);
            let engine = scholara_core::AppEngine::open(&ctx.db).unwrap_or_else(|e| {
                eprintln!("open db {}: {e}", ctx.db.display());
                std::process::exit(1);
            });
            eprintln!("scholara serve {} db={}", sock.display(), ctx.db.display());
            if let Err(e) = scholara_ipc::serve(&sock, std::sync::Arc::new(engine)).await {
                eprintln!("serve: {e}");
                std::process::exit(1);
            }
        }
        // Reads are read-only: never conflicts with the daemon's writer.
        Cmd::List {
            query,
            tags,
            tag_mode,
            collection,
            limit,
        } => {
            let tag_mode: SearchMatchMode = match tag_mode.parse() {
                Ok(mode) => mode,
                Err(e) => {
                    eprintln!("list: {e} (use --tag-mode all or any)");
                    std::process::exit(2);
                }
            };
            let filter = ItemFilter {
                query,
                tags,
                tag_mode,
                collection_id: collection,
                ..Default::default()
            };
            // With an explicit socket the daemon serves the read too: it owns
            // the library file, so it knows what the other writers see.
            if let Some(sock) = ctx.socket.clone() {
                let mut client = match connect_daemon(&sock, &ctx.db).await {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1);
                    }
                };
                let page = client
                    .request(
                        "library.list",
                        serde_json::json!({ "limit": limit, "filter": filter }),
                    )
                    .await
                    .unwrap_or_else(|e| {
                        eprintln!("list: {e}");
                        std::process::exit(1);
                    });
                println!("{}", serde_json::to_string_pretty(&page).unwrap());
                return;
            }
            let engine = scholara_core::AppEngine::open_ro(&ctx.db).unwrap_or_else(|e| {
                eprintln!(
                    "open db {} read-only: {e}\nhint: create it first with `scholara-d --db {}`",
                    ctx.db.display(),
                    ctx.db.display()
                );
                std::process::exit(1);
            });
            match engine.list_items(None, limit, &filter) {
                Ok(page) => println!("{}", serde_json::to_string_pretty(&page).unwrap()),
                Err(e) => {
                    eprintln!("list: {e}");
                    std::process::exit(1);
                }
            }
        }
        // Mutations: route through the daemon unless --standalone.
        Cmd::Add {
            title,
            identifier,
            pdf,
            no_pdf,
            kind,
            year,
            authors,
            doi,
            container,
            volume,
            issue,
            pages,
            publisher,
            isbn,
            issn,
            edition,
            tags,
        } => {
            // Dropped PDF: identify from its first pages, resolve,
            // dedupe and attach — or keep a stub with the file.
            if let Some(pdf) = pdf {
                if title.is_some()
                    || identifier.is_some()
                    || doi.is_some()
                    || kind.is_some()
                    || year.is_some()
                    || !authors.is_empty()
                    || !tags.is_empty()
                {
                    eprintln!("add: --pdf takes no title/identifier/manual fields");
                    std::process::exit(2);
                }
                let mut writer = open_writer(&ctx).await;
                match writer.add_pdf(&pdf).await {
                    Ok(outcome) => {
                        println!("{}", serde_json::to_string_pretty(&outcome).unwrap());
                        if outcome.status != scholara_models::AddPdfStatus::Identified {
                            eprintln!("{}", outcome.message);
                        }
                    }
                    Err(e) => {
                        eprintln!("add: {e}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            // Magic wand: an explicit --identifier, or --doi with no
            // title, resolves metadata (and the OA PDF) automatically.
            let wand = identifier.or_else(|| if title.is_none() { doi.clone() } else { None });
            if let Some(identifier) = wand {
                let mut writer = open_writer(&ctx).await;
                match writer.add_by_identifier(&identifier, !no_pdf).await {
                    Ok(outcome) => {
                        println!("{}", serde_json::to_string_pretty(&outcome).unwrap());
                        if outcome.duplicate {
                            eprintln!(
                                "already in library (matched on {}): {}",
                                outcome.matched_on.as_deref().unwrap_or("title"),
                                outcome.title
                            );
                        }
                    }
                    Err(e) => {
                        eprintln!("add: {e}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            let Some(title) = title else {
                eprintln!(
                    "add: give a title, --identifier <DOI|arXiv ID|ISBN|PMID>, or --pdf <file.pdf>"
                );
                std::process::exit(2);
            };
            let item_type = match kind.as_deref() {
                None => scholara_models::ItemType::Preprint,
                Some(s) => match s.parse() {
                    Ok(t) => t,
                    Err(_) => {
                        eprintln!("bad --kind (try preprint, journal_article, book)");
                        std::process::exit(2);
                    }
                },
            };
            let mut item = Item::new(item_type, &title, now_ms()).unwrap_or_else(|e| {
                eprintln!("add: {e}");
                std::process::exit(2);
            });
            item.year = year;
            item.doi = doi;
            item.container_title = container;
            item.volume = volume;
            item.issue = issue;
            item.pages = pages;
            item.publisher = publisher;
            item.isbn = isbn;
            item.issn = issn;
            item.edition = edition;
            item.creators = authors.iter().map(|a| parse_author(a)).collect();
            item.tags = tags;
            let mut writer = open_writer(&ctx).await;
            match writer.upsert_item(&item).await {
                Ok(entry) => println!(
                    "{}",
                    serde_json::json!({"id": item.id, "hlc": entry.hlc, "deep_link": deep_link(&item.id)})
                ),
                Err(e) => {
                    eprintln!("add: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Merge { keep, drop } => {
            let mut writer = open_writer(&ctx).await;
            match writer.merge_items(&keep, &drop).await {
                Ok(item) => println!(
                    "{}",
                    serde_json::json!({"merged_into": item.id, "title": item.title})
                ),
                Err(e) => {
                    eprintln!("merge: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Edit {
            id,
            title,
            kind,
            year,
            date,
            authors,
            doi,
            url,
            container,
            volume,
            issue,
            pages,
            publisher,
            isbn,
            issn,
            edition,
            arxiv,
            pmid,
            abstract_text,
            clear,
        } => {
            let engine = open_ro_or_exit(&ctx);
            let item = match engine.get_item(&id) {
                Ok(Some(item)) => item,
                Ok(None) => {
                    eprintln!("edit: no paper {id}");
                    std::process::exit(1);
                }
                Err(e) => {
                    eprintln!("edit: {e}");
                    std::process::exit(1);
                }
            };
            let mut patch = scholara_models::ItemMetadataPatch::from_item(&item);
            if let Some(title) = title {
                patch.title = title;
            }
            if let Some(kind) = kind {
                match kind.parse() {
                    Ok(k) => patch.item_type = k,
                    Err(_) => {
                        eprintln!("edit: unknown kind {kind:?}");
                        std::process::exit(2);
                    }
                }
            }
            if year.is_some() {
                patch.year = year;
            }
            if date.is_some() {
                patch.date = date;
            }
            if !authors.is_empty() {
                patch.creators = authors.iter().map(|a| parse_author(a)).collect();
            }
            macro_rules! set_field {
                ($field:ident, $value:expr) => {
                    if $value.is_some() {
                        patch.$field = $value;
                    }
                };
            }
            set_field!(doi, doi);
            set_field!(url, url);
            set_field!(container_title, container);
            set_field!(volume, volume);
            set_field!(issue, issue);
            set_field!(pages, pages);
            set_field!(publisher, publisher);
            set_field!(isbn, isbn);
            set_field!(issn, issn);
            set_field!(edition, edition);
            set_field!(arxiv_id, arxiv);
            set_field!(pmid, pmid);
            set_field!(abstract_text, abstract_text);
            for field in &clear {
                match field.as_str() {
                    "doi" => patch.doi = None,
                    "url" => patch.url = None,
                    "container" => patch.container_title = None,
                    "volume" => patch.volume = None,
                    "issue" => patch.issue = None,
                    "pages" => patch.pages = None,
                    "publisher" => patch.publisher = None,
                    "isbn" => patch.isbn = None,
                    "issn" => patch.issn = None,
                    "edition" => patch.edition = None,
                    "arxiv" => patch.arxiv_id = None,
                    "pmid" => patch.pmid = None,
                    "abstract" => patch.abstract_text = None,
                    "date" => patch.date = None,
                    "year" => patch.year = None,
                    other => {
                        eprintln!("edit: cannot clear {other:?}");
                        std::process::exit(2);
                    }
                }
            }
            let mut writer = open_writer(&ctx).await;
            match writer.update_item_metadata(&id, &patch).await {
                Ok(v) => println!(
                    "{}",
                    serde_json::json!({"id": id, "title": v["item"]["title"]})
                ),
                Err(e) => {
                    eprintln!("edit: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Delete { ids } => {
            let mut writer = open_writer(&ctx).await;
            if ids.len() == 1 {
                // The original single-paper output shape.
                match writer.delete_item(&ids[0], now_ms()).await {
                    Ok(entry) => println!(
                        "{}",
                        serde_json::json!({"deleted": ids[0], "hlc": entry.hlc})
                    ),
                    Err(e) => {
                        eprintln!("delete: {e}");
                        std::process::exit(1);
                    }
                }
            } else {
                match writer.delete_many(&ids, now_ms()).await {
                    Ok(report) => {
                        let failed = report["failed"].as_array().map_or(0, Vec::len);
                        println!("{}", serde_json::to_string_pretty(&report).unwrap());
                        if failed > 0 {
                            std::process::exit(1);
                        }
                    }
                    Err(e) => {
                        eprintln!("delete: {e}");
                        std::process::exit(1);
                    }
                }
            }
        }
        // The trash list is a read, like `list`: read-only connection, or
        // the daemon when an explicit socket names one.
        Cmd::Trash {
            count,
            limit,
            cursor,
        } => {
            if count {
                let engine = open_ro_or_exit(&ctx);
                match engine.trash_count() {
                    Ok(n) => println!("{}", serde_json::json!({"trash": n})),
                    Err(e) => {
                        eprintln!("trash: {e}");
                        std::process::exit(1);
                    }
                }
                return;
            }
            if let Some(sock) = ctx.socket.clone() {
                let mut client = match connect_daemon(&sock, &ctx.db).await {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1);
                    }
                };
                let page = client
                    .request(
                        "library.trash",
                        serde_json::json!({ "cursor": cursor, "limit": limit }),
                    )
                    .await
                    .unwrap_or_else(|e| {
                        eprintln!("trash: {e}");
                        std::process::exit(1);
                    });
                println!("{}", serde_json::to_string_pretty(&page).unwrap());
                return;
            }
            let engine = scholara_core::AppEngine::open_ro(&ctx.db).unwrap_or_else(|e| {
                eprintln!(
                    "open db {} read-only: {e}\nhint: create it first with `scholara-d --db {}`",
                    ctx.db.display(),
                    ctx.db.display()
                );
                std::process::exit(1);
            });
            match engine.list_trashed_items(cursor.as_deref(), limit) {
                Ok(page) => println!("{}", serde_json::to_string_pretty(&page).unwrap()),
                Err(e) => {
                    eprintln!("trash: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Restore { target, yes } => {
            let target_path = PathBuf::from(&target);
            let is_backup = target_path.is_file() || target.to_ascii_lowercase().ends_with(".zip");
            if is_backup {
                restore_backup_command(&ctx, &target_path, yes).await;
            } else {
                if yes {
                    eprintln!("restore: --yes is for backup archives, not paper ids");
                    std::process::exit(2);
                }
                let mut writer = open_writer(&ctx).await;
                match writer.restore_item(&target, now_ms()).await {
                    Ok(entry) => {
                        println!(
                            "{}",
                            serde_json::json!({"restored": target, "hlc": entry.hlc})
                        )
                    }
                    Err(e) => {
                        eprintln!("restore: {e}");
                        std::process::exit(1);
                    }
                }
            }
        }
        Cmd::Backup { path } => {
            backup_command(&ctx, &path).await;
        }
        Cmd::Theme { action } => {
            theme_command(&ctx, action);
        }
        Cmd::Update { check, yes } => {
            update_command(&ctx, check, yes).await;
        }
        Cmd::DeletePermanent { id } => {
            let mut writer = open_writer(&ctx).await;
            match writer.delete_item_permanent(&id, now_ms()).await {
                Ok(entry) => println!(
                    "{}",
                    serde_json::json!({"deleted_permanent": id, "hlc": entry.hlc})
                ),
                Err(e) => {
                    eprintln!("delete-permanent: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::EmptyTrash { yes } => {
            let engine = open_ro_or_exit(&ctx);
            let count = engine.trash_count().unwrap_or(0);
            if count == 0 {
                println!("{}", serde_json::json!({"emptied": 0}));
                return;
            }
            if !yes {
                eprintln!(
                    "empty-trash: {count} papers in the trash; re-run with --yes to delete them permanently"
                );
                std::process::exit(2);
            }
            let mut writer = open_writer(&ctx).await;
            match writer.empty_trash(now_ms()).await {
                Ok(n) => println!("{}", serde_json::json!({"emptied": n})),
                Err(e) => {
                    eprintln!("empty-trash: {e}");
                    std::process::exit(1);
                }
            }
        }
        // Export is a read: the read-only connection, like `list`.
        Cmd::Export { format, output } => {
            if !matches!(
                format.as_str(),
                "biblatex" | "bibtex" | "ris" | "csl-json" | "csv"
            ) {
                eprintln!("unknown format {format}: use biblatex, bibtex, ris, csl-json or csv");
                std::process::exit(2);
            }
            let engine = scholara_core::AppEngine::open_ro(&ctx.db).unwrap_or_else(|e| {
                eprintln!(
                    "open db {} read-only: {e}\nhint: create it first with `scholara-d --db {}`",
                    ctx.db.display(),
                    ctx.db.display()
                );
                std::process::exit(1);
            });
            let items = read_all_items(&engine).unwrap_or_else(|e| {
                eprintln!("export: {e}");
                std::process::exit(1);
            });
            let text = export_items(&format, &items).unwrap_or_else(|e| {
                eprintln!("export: {e}");
                std::process::exit(1);
            });
            match output {
                Some(path) => {
                    if let Err(e) = std::fs::write(&path, &text) {
                        eprintln!("export: write {}: {e}", path.display());
                        std::process::exit(1);
                    }
                    println!(
                        "{}",
                        serde_json::json!({
                            "format": format,
                            "items": items.len(),
                            "output": path.to_string_lossy(),
                        })
                    );
                }
                None => print!("{text}"),
            }
        }
        // Citations are reads: the read-only connection, like `export`.
        Cmd::Cite {
            style,
            html,
            bibliography,
            json,
            ids,
        } => {
            let style = parse_style_or_exit(&style);
            let engine = open_ro_or_exit(&ctx);
            let items = resolve_items_or_exit(&engine, &ids, "cite");
            if json {
                let rows: Vec<serde_json::Value> = items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        serde_json::json!({
                            "id": item.id,
                            "citation": if html {
                                scholara_bib::format_citation_numbered_html(item, style, i + 1)
                            } else {
                                scholara_bib::format_citation_numbered(item, style, i + 1)
                            },
                            "bibliography_entry": if html {
                                scholara_bib::format_bibliography_entry_html(item, style)
                            } else {
                                scholara_bib::format_bibliography_entry(item, style)
                            },
                        })
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "style": style.as_str(),
                        "html": html,
                        "citations": rows,
                    }))
                    .unwrap()
                );
            } else if bibliography {
                let text = if html {
                    scholara_bib::format_bibliography_html(&items, style)
                } else {
                    scholara_bib::format_bibliography(&items, style)
                };
                if !text.is_empty() {
                    println!("{text}");
                }
            } else {
                for (i, item) in items.iter().enumerate() {
                    if html {
                        println!(
                            "{}",
                            scholara_bib::format_citation_numbered_html(item, style, i + 1)
                        );
                    } else {
                        println!(
                            "{}",
                            scholara_bib::format_citation_numbered(item, style, i + 1)
                        );
                    }
                }
            }
        }
        Cmd::Bibliography {
            style,
            html,
            json,
            ids,
        } => {
            let style = parse_style_or_exit(&style);
            let engine = open_ro_or_exit(&ctx);
            let items = if ids.is_empty() {
                read_all_items(&engine).unwrap_or_else(|e| {
                    eprintln!("bibliography: {e}");
                    std::process::exit(1);
                })
            } else {
                resolve_items_or_exit(&engine, &ids, "bibliography")
            };
            let text = if html {
                scholara_bib::format_bibliography_html(&items, style)
            } else {
                scholara_bib::format_bibliography(&items, style)
            };
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "style": style.as_str(),
                        "html": html,
                        "items": items.len(),
                        "bibliography": text,
                    }))
                    .unwrap()
                );
            } else if !text.is_empty() {
                println!("{text}");
            }
        }
        // Import parses the whole file first, so a malformed file writes
        // nothing; each item then upserts through the same writer `add`
        // uses (daemon IPC, or this process under `--standalone`).
        Cmd::Import { file, format } => {
            let format = match format {
                // `json` is accepted as a spelling of csl-json.
                Some(f) if f == "json" => "csl-json".to_string(),
                Some(f) => f,
                None => match file
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase)
                    .as_deref()
                {
                    Some("bib" | "bibtex") => "bibtex".to_string(),
                    Some("ris") => "ris".to_string(),
                    Some("json") => "csl-json".to_string(),
                    Some("csv") => "csv".to_string(),
                    _ => {
                        eprintln!(
                            "cannot guess the format of {}: pass --format bibtex|ris|csl-json|csv",
                            file.display()
                        );
                        std::process::exit(2);
                    }
                },
            };
            if !matches!(format.as_str(), "bibtex" | "ris" | "csl-json" | "csv") {
                eprintln!("unknown format {format}: use bibtex, ris, csl-json or csv");
                std::process::exit(2);
            }
            let text = std::fs::read_to_string(&file).unwrap_or_else(|e| {
                eprintln!("import: read {}: {e}", file.display());
                std::process::exit(1);
            });
            let outcome = import_items(&format, &text, now_ms()).unwrap_or_else(|e| {
                eprintln!("import: {e}");
                std::process::exit(1);
            });
            for error in &outcome.errors {
                eprintln!("import: skipped {error}");
            }
            let mut writer = open_writer(&ctx).await;
            // A CSV export carries collection ids from the library it
            // came from; ids this library does not know cannot be
            // filed (foreign key) and are dropped, counted, reported.
            let known_collections: std::collections::HashSet<String> =
                if outcome.items.iter().any(|i| !i.collections.is_empty()) {
                    match writer.list_collections().await {
                        Ok(cols) => cols.into_iter().map(|c| c.id).collect(),
                        Err(e) => {
                            eprintln!("import: list collections: {e}");
                            std::process::exit(1);
                        }
                    }
                } else {
                    std::collections::HashSet::new()
                };
            let total = outcome.items.len();
            let mut ids = Vec::with_capacity(total);
            let mut duplicate_ids = Vec::new();
            let mut collections_dropped = 0usize;
            for item in &outcome.items {
                let mut item = item.clone();
                let before = item.collections.len();
                item.collections.retain(|id| known_collections.contains(id));
                collections_dropped += before - item.collections.len();
                // Skip records the library already holds (DOI, then
                // ISBN, then title): re-importing a file is a no-op,
                // never a second copy. The check runs per item, so
                // duplicates later in the same file are caught too.
                match writer.find_duplicate(&item).await {
                    Ok(Some((existing_id, _, _))) => {
                        duplicate_ids.push(existing_id);
                        continue;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        eprintln!("import: duplicate check: {e}");
                        std::process::exit(1);
                    }
                }
                match writer.upsert_item(&item).await {
                    Ok(_) => ids.push(item.id.clone()),
                    Err(e) => {
                        eprintln!("import: {} of {total} imported, then: {e}", ids.len());
                        std::process::exit(1);
                    }
                }
            }
            println!(
                "{}",
                serde_json::json!({
                    "format": format,
                    "imported": ids.len(),
                    "ids": ids,
                    "duplicates": duplicate_ids.len() + outcome.duplicates_skipped,
                    "duplicate_ids": duplicate_ids,
                    "errors": outcome.errors,
                    "collections_dropped": collections_dropped,
                })
            );
        }
        Cmd::Collection {
            action,
            name,
            parent,
        } => {
            // Flat form `collection "NAME" [--parent ID]` == create.
            let action = match (action, name) {
                (Some(action), _) => action,
                (None, Some(name)) => CollectionAction::Create { name, parent },
                (None, None) => {
                    eprintln!(
                        "collection: give a name, or a subcommand (create|list|rename|delete)"
                    );
                    std::process::exit(2);
                }
            };
            match action {
                CollectionAction::Create { name, parent } => {
                    let col = Collection {
                        id: ulid_id(),
                        name,
                        parent_id: parent,
                    };
                    let mut writer = open_writer(&ctx).await;
                    match writer.upsert_collection(&col, now_ms()).await {
                        Ok(entry) => println!(
                            "{}",
                            serde_json::json!({
                                "id": col.id,
                                "name": col.name,
                                "parent_id": col.parent_id,
                                "hlc": entry.hlc,
                            })
                        ),
                        Err(e) => {
                            eprintln!("collection: {e}");
                            std::process::exit(1);
                        }
                    }
                }
                CollectionAction::List => {
                    let engine = open_ro_or_exit(&ctx);
                    match engine.list_collections() {
                        Ok(cols) => {
                            let rows = scholara_models::collection_tree_rows(&cols, &[]);
                            let out: Vec<_> = rows
                                .iter()
                                .map(|row| {
                                    serde_json::json!({
                                        "id": row.collection.id,
                                        "name": row.collection.name,
                                        "parent_id": row.collection.parent_id,
                                        "depth": row.depth,
                                    })
                                })
                                .collect();
                            println!("{}", serde_json::to_string_pretty(&out).unwrap());
                        }
                        Err(e) => {
                            eprintln!("collection: {e}");
                            std::process::exit(1);
                        }
                    }
                }
                CollectionAction::Rename {
                    id,
                    name,
                    parent,
                    top_level,
                } => {
                    // Read the current row first so a plain rename keeps
                    // the parent it already has.
                    let engine = open_ro_or_exit(&ctx);
                    let current = match engine.list_collections() {
                        Ok(cols) => cols.into_iter().find(|c| c.id == id),
                        Err(e) => {
                            eprintln!("collection: {e}");
                            std::process::exit(1);
                        }
                    };
                    let Some(current) = current else {
                        eprintln!("collection: no collection {id}");
                        std::process::exit(1);
                    };
                    let col = Collection {
                        id,
                        name,
                        parent_id: if top_level {
                            None
                        } else if parent.is_some() {
                            parent
                        } else {
                            current.parent_id
                        },
                    };
                    let mut writer = open_writer(&ctx).await;
                    match writer.upsert_collection(&col, now_ms()).await {
                        Ok(entry) => println!(
                            "{}",
                            serde_json::json!({
                                "id": col.id,
                                "name": col.name,
                                "parent_id": col.parent_id,
                                "hlc": entry.hlc,
                            })
                        ),
                        Err(e) => {
                            eprintln!("collection: {e}");
                            std::process::exit(1);
                        }
                    }
                }
                CollectionAction::Delete { id } => {
                    let mut writer = open_writer(&ctx).await;
                    match writer.delete_collection(&id, now_ms()).await {
                        Ok(entry) => println!(
                            "{}",
                            serde_json::json!({"id": id, "deleted": true, "hlc": entry.hlc})
                        ),
                        Err(e) => {
                            eprintln!("collection: {e}");
                            std::process::exit(1);
                        }
                    }
                }
            }
        }
        Cmd::Group { action } => match action {
            GroupAction::Init {
                path,
                remote,
                branch,
            } => {
                if remote.trim().is_empty() {
                    eprintln!("the group needs a remote: --remote <url>");
                    std::process::exit(1);
                }
                match group_init(&path, &remote, &branch) {
                    Ok(()) => println!(
                        "{}",
                        serde_json::json!({
                            "path": path.to_string_lossy(),
                            "remote": remote,
                            "branch": branch,
                            "transport": "git",
                        })
                    ),
                    Err(e) => {
                        eprintln!("group init: {e}");
                        std::process::exit(1);
                    }
                }
            }
            GroupAction::Status {
                path,
                remote,
                branch,
            } => {
                if remote.trim().is_empty() {
                    eprintln!("the group needs a remote: --remote <url>");
                    std::process::exit(1);
                }
                match group_status(&ctx.db, &path, &remote, &branch) {
                    Ok(report) => println!(
                        "{}",
                        serde_json::to_string_pretty(&report).unwrap_or_default()
                    ),
                    Err(e) => {
                        eprintln!("group status: {e}");
                        std::process::exit(1);
                    }
                }
            }
        },
        Cmd::Sync {
            path,
            transport,
            remote,
            branch,
        } => {
            if !matches!(
                transport.as_str(),
                "file" | "folder" | "git" | "webdav" | "s3"
            ) {
                eprintln!("unknown transport {transport}: use file, folder, git, webdav or s3");
                std::process::exit(1);
            }
            if transport == "git" && remote.trim().is_empty() {
                eprintln!("the git transport needs --remote <url>");
                std::process::exit(1);
            }
            if transport == "webdav" && remote.trim().is_empty() {
                eprintln!("the webdav transport needs --remote <collection-url>");
                std::process::exit(1);
            }
            if transport == "s3"
                && remote.trim().is_empty()
                && std::env::var("SCHOLARA_S3_ENDPOINT")
                    .map(|v| v.trim().is_empty())
                    .unwrap_or(true)
            {
                eprintln!(
                    "the s3 transport needs --remote <endpoint> or SCHOLARA_S3_ENDPOINT, plus SCHOLARA_S3_BUCKET and keys in the environment"
                );
                std::process::exit(1);
            }
            let mut writer = open_writer(&ctx).await;
            match writer.sync(&path, &transport, &remote, &branch).await {
                Ok(mut report) => {
                    report["transport"] = serde_json::json!(transport);
                    // The single file carries no attachment bytes:
                    // say so where the user reads the result, not
                    // only in the docs.
                    if transport == "file" && report["blobs_missing"].as_u64().unwrap_or(0) > 0 {
                        report["note"] = serde_json::json!(
                            "the file transport syncs attachment rows only;                              sync via folder, git, webdav or s3 to fetch the files"
                        );
                    }
                    println!("{report}");
                }
                Err(e) => {
                    eprintln!("sync: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::SavedSearch { action } => match action {
            SavedSearchAction::List => {
                let engine = open_ro_or_exit(&ctx);
                match engine.saved_search_summaries() {
                    Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                    Err(e) => {
                        eprintln!("saved-search: {e}");
                        std::process::exit(1);
                    }
                }
            }
            SavedSearchAction::Create {
                name,
                match_mode,
                conditions,
            } => {
                let mode: SearchMatchMode = match match_mode.parse() {
                    Ok(m) => m,
                    Err(e) => {
                        eprintln!("saved-search: {e}");
                        std::process::exit(2);
                    }
                };
                let mut parsed = Vec::new();
                for raw in &conditions {
                    match SearchCondition::parse(raw) {
                        Ok(c) => parsed.push(c),
                        Err(e) => {
                            eprintln!("saved-search: {e}");
                            std::process::exit(2);
                        }
                    }
                }
                let search = match SavedSearch::new(name, mode, parsed, now_ms()) {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("saved-search: {e}");
                        std::process::exit(2);
                    }
                };
                let mut writer = open_writer(&ctx).await;
                match writer.upsert_saved_search(&search, now_ms()).await {
                    Ok(entry) => println!(
                        "{}",
                        serde_json::json!({"id": search.id, "name": search.name, "hlc": entry.hlc})
                    ),
                    Err(e) => {
                        eprintln!("saved-search: {e}");
                        std::process::exit(1);
                    }
                }
            }
            SavedSearchAction::Delete { id } => {
                let mut writer = open_writer(&ctx).await;
                match writer.delete_saved_search(&id, now_ms()).await {
                    Ok(entry) => {
                        println!("{}", serde_json::json!({"deleted": id, "hlc": entry.hlc}))
                    }
                    Err(e) => {
                        eprintln!("saved-search: {e}");
                        std::process::exit(1);
                    }
                }
            }
            SavedSearchAction::Items { id, limit } => {
                let engine = open_ro_or_exit(&ctx);
                match engine.saved_search_items(&id, None, limit, ItemSort::AddedOldest) {
                    Ok(page) => println!("{}", serde_json::to_string_pretty(&page).unwrap()),
                    Err(e) => {
                        eprintln!("saved-search: {e}");
                        std::process::exit(1);
                    }
                }
            }
        },
        Cmd::Status {
            id,
            status,
            priority,
        } => {
            let mut writer = open_writer(&ctx).await;
            match writer
                .set_reading_state(&id, status.as_deref(), priority)
                .await
            {
                Ok(()) => println!(
                    "{}",
                    serde_json::json!({"id": id, "status": status, "priority": priority})
                ),
                Err(e) => {
                    eprintln!("status: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Retractions { id, all, limit } => {
            if id.is_none() && !all {
                eprintln!("retractions: give a paper id or --all");
                std::process::exit(2);
            }
            let mut writer = open_writer(&ctx).await;
            match writer.check_retractions(id.as_deref(), limit).await {
                Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                Err(e) => {
                    eprintln!("retractions: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Related { id, link, unlink } => {
            if link.is_some() && unlink.is_some() {
                eprintln!("related: use only one of --link / --unlink");
                std::process::exit(2);
            }
            if let Some(other) = link.as_deref().or(unlink.as_deref()) {
                let mut writer = open_writer(&ctx).await;
                match writer.related(&id, Some(other), link.is_some()).await {
                    Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                    Err(e) => {
                        eprintln!("related: {e}");
                        std::process::exit(1);
                    }
                }
            } else {
                let engine = open_ro_or_exit(&ctx);
                match engine.list_related(&id) {
                    Ok(items) => println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({"items": items})).unwrap()
                    ),
                    Err(e) => {
                        eprintln!("related: {e}");
                        std::process::exit(1);
                    }
                }
            }
        }
        Cmd::Feed { action } => match action {
            FeedAction::List => {
                let engine = open_ro_or_exit(&ctx);
                match engine.list_feeds() {
                    Ok(feeds) => println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({"feeds": feeds})).unwrap()
                    ),
                    Err(e) => {
                        eprintln!("feed: {e}");
                        std::process::exit(1);
                    }
                }
            }
            FeedAction::Add {
                name,
                url,
                collection,
            } => {
                let mut writer = open_writer(&ctx).await;
                match writer.feed_add(&name, &url, collection.as_deref()).await {
                    Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                    Err(e) => {
                        eprintln!("feed: {e}");
                        std::process::exit(1);
                    }
                }
            }
            FeedAction::Delete { id } => {
                let mut writer = open_writer(&ctx).await;
                match writer.feed_delete(&id).await {
                    Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                    Err(e) => {
                        eprintln!("feed: {e}");
                        std::process::exit(1);
                    }
                }
            }
            FeedAction::Refresh { id, all } => {
                let ids = if all {
                    let engine = open_ro_or_exit(&ctx);
                    match engine.list_feeds() {
                        Ok(feeds) => feeds.into_iter().map(|f| f.id).collect::<Vec<_>>(),
                        Err(e) => {
                            eprintln!("feed: {e}");
                            std::process::exit(1);
                        }
                    }
                } else if let Some(id) = id {
                    vec![id]
                } else {
                    eprintln!("feed refresh: give a feed id or --all");
                    std::process::exit(2);
                };
                let mut writer = open_writer(&ctx).await;
                let mut reports = Vec::new();
                for id in ids {
                    match writer.feed_refresh(&id).await {
                        Ok(v) => reports.push(v),
                        Err(e) => reports.push(serde_json::json!({"feed_id": id, "error": e})),
                    }
                }
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({"reports": reports})).unwrap()
                );
            }
        },
        Cmd::Queue { limit } => {
            let engine = open_ro_or_exit(&ctx);
            let filter = ItemFilter {
                reading_statuses: vec!["unread".into(), "reading".into()],
                sort: scholara_models::ItemSort::PriorityQueue,
                ..Default::default()
            };
            match engine.list_items(None, limit.clamp(1, 200), &filter) {
                Ok(page) => println!("{}", serde_json::to_string_pretty(&page).unwrap()),
                Err(e) => {
                    eprintln!("queue: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Tag { action } => match action {
            TagAction::List => {
                let engine = open_ro_or_exit(&ctx);
                match engine.list_tags() {
                    Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                    Err(e) => {
                        eprintln!("tag: {e}");
                        std::process::exit(1);
                    }
                }
            }
            TagAction::Rename { old, new } => {
                let mut writer = open_writer(&ctx).await;
                match writer.update_tag(&old, &new, None).await {
                    Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                    Err(e) => {
                        eprintln!("tag: {e}");
                        std::process::exit(1);
                    }
                }
            }
            TagAction::Color { name, hex, clear } => {
                let color = if clear {
                    Some(None)
                } else {
                    match hex.as_deref() {
                        Some(h) => Some(Some(h)),
                        None => {
                            eprintln!("tag color: give a #rrggbb colour or --clear");
                            std::process::exit(2);
                        }
                    }
                };
                let mut writer = open_writer(&ctx).await;
                match writer.update_tag(&name, &name, color).await {
                    Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                    Err(e) => {
                        eprintln!("tag: {e}");
                        std::process::exit(1);
                    }
                }
            }
            TagAction::Delete { name } => {
                let mut writer = open_writer(&ctx).await;
                match writer.delete_tag(&name).await {
                    Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                    Err(e) => {
                        eprintln!("tag: {e}");
                        std::process::exit(1);
                    }
                }
            }
            TagAction::Add { id, tag } => {
                tag_add_remove(&ctx, &id, &tag, true).await;
            }
            TagAction::Remove { id, tag } => {
                tag_add_remove(&ctx, &id, &tag, false).await;
            }
        },
        Cmd::Attach { id, file } => {
            let mut writer = open_writer(&ctx).await;
            match writer.attach_pdf(&id, &file).await {
                Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
                Err(e) => {
                    eprintln!("attach: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Index { force } => {
            let mut writer = open_writer(&ctx).await;
            match writer.index_backfill(force).await {
                Ok(report) => println!("{}", serde_json::to_string_pretty(&report).unwrap()),
                Err(e) => {
                    eprintln!("index: {e}");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Search {
            query,
            semantic,
            full_text,
            limit,
            scan,
        } => {
            let filter = ItemFilter {
                query: (!semantic).then(|| query.clone()),
                ..Default::default()
            };
            let engine = scholara_core::AppEngine::open_ro(&ctx.db).unwrap_or_else(|e| {
                eprintln!(
                    "open db {} read-only: {e}\nhint: create it first with `scholara-d --db {}`",
                    ctx.db.display(),
                    ctx.db.display()
                );
                std::process::exit(1);
            });

            if full_text {
                match engine.search_full_text(&query, limit.clamp(1, 100)) {
                    Ok(hits) => println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({"hits": hits})).unwrap()
                    ),
                    Err(e) => {
                        eprintln!("search: {e}");
                        std::process::exit(1);
                    }
                }
                return;
            }

            if !semantic {
                // The plain search is the app's own: the text index.
                match engine.list_items(None, limit.clamp(1, 200), &filter) {
                    Ok(page) => println!("{}", serde_json::to_string_pretty(&page).unwrap()),
                    Err(e) => {
                        eprintln!("search: {e}");
                        std::process::exit(1);
                    }
                }
                return;
            }

            // The semantic search reads the library and ranks it by the
            // similarity of the embeddings. It is a read: the daemon keeps
            // the single write connection.
            let hits = match semantic_search(&engine, &query, limit, scan) {
                Ok(hits) => hits,
                Err(e) => {
                    eprintln!("search: {e}");
                    std::process::exit(1);
                }
            };
            println!("{}", serde_json::to_string_pretty(&hits).unwrap());
        }
    }
}

/// Prepare the local copy of the group's repository.
///
/// The repository is where the operation log lives, so it is set up with the
/// remote the group shares and a README that tells the next member how to
/// join: what the files are, how to point their library at them and how the
/// merge works.
fn group_init(path: &Path, remote: &str, branch: &str) -> Result<(), String> {
    let transport = scholara_sync::GitTransport::new(path, remote, branch);
    // The transport creates the repository and registers the remote.
    let ops = transport.pull().map_err(|e| e.to_string())?;
    let _ = ops;

    std::fs::create_dir_all(path).map_err(|e| e.to_string())?;
    let readme = path.join("README.md");
    if !readme.exists() {
        std::fs::write(&readme, group_readme(remote, branch)).map_err(|e| e.to_string())?;
    }
    let ignore = path.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(ignore, "*.sqlite\n*.sqlite-wal\n*.sqlite-shm\n")
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The README a new member reads when they clone the group's repository.
fn group_readme(remote: &str, branch: &str) -> String {
    format!(
        "# The Scholara group\n\nThis repository is the shared operation log of the group. Every member's\nlibrary writes its changes here, and every member reads the others'\nchanges from here. The log is a set of append-only batches under `ops/`,\none file per batch, so two members never write the same file and a merge\nis never a real conflict.\n\nThe merge rule is last writer wins, per field, with tombstones for\ndeletions — the same rule the desktop app and the daemon use.\n\n## Joining\n\n```bash\ngit clone {remote} papers-group\n\
scholara --db library.sqlite sync papers-group \\\n\
    --transport git --remote {remote} --branch {branch}\n\
```\n\nIn the app, the same thing: **Sync** -> **Git repository**, the local\nclone, the remote and the branch. The connection is remembered on the\ndevice, so the next sync is one click.\n\n## What is in here\n\nThe operation log under `ops/` (papers, notes, highlights, attachment\nrows) and the attachment files themselves under `blobs/`, named by\ntheir content hash and verified on receipt. A member whose sync has\nnot fetched a file yet sees its attachment as not-downloaded.\n"
    )
}

/// What the group holds, and what this library has of it.
fn group_status(
    db: &Path,
    path: &Path,
    remote: &str,
    branch: &str,
) -> Result<serde_json::Value, String> {
    let transport = scholara_sync::GitTransport::new(path, remote, branch);
    let group_ops = transport.pull().map_err(|e| e.to_string())?;
    let local_ops = match scholara_core::AppEngine::open_ro(db) {
        Ok(engine) => engine.op_count().unwrap_or(0),
        Err(_) => 0,
    };
    Ok(serde_json::json!({
        "transport": "git",
        "path": path.to_string_lossy(),
        "remote": remote,
        "branch": branch,
        "group_ops": group_ops.len(),
        "local_ops": local_ops,
    }))
}

/// Rank the library by how close each paper is to the query.
///
/// The embedding is deterministic and local: the title and the abstract of
/// each paper are hashed into a 384-dim int8 vector, and the papers are
/// ordered by the cosine similarity to the query's vector. It is not a
/// neural encoder — paraphrases that share no words are still missed — but
/// it needs no model, no download and no network.
fn semantic_search(
    engine: &scholara_core::AppEngine,
    query: &str,
    limit: usize,
    scan: usize,
) -> Result<Vec<serde_json::Value>, String> {
    let query_vector = scholara_ai::embed(query);
    let mut hits: Vec<(f32, serde_json::Value)> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut seen = 0usize;

    while seen < scan {
        let page = engine
            .list_items(cursor.as_deref(), 200, &ItemFilter::default())
            .map_err(|e| e.to_string())?;
        if page.items.is_empty() {
            break;
        }
        for summary in &page.items {
            if seen >= scan {
                break;
            }
            seen += 1;
            // The abstract is only in the full record, so it is fetched per
            // paper; the list itself stays cheap.
            let Ok(Some(item)) = engine.get_item(&summary.id) else {
                continue;
            };
            let mut text = item.title.clone();
            if let Some(abstract_text) = &item.abstract_text {
                text.push(' ');
                text.push_str(abstract_text);
            }
            let score = scholara_ai::cosine_similarity(&query_vector, &scholara_ai::embed(&text));
            hits.push((
                score,
                serde_json::json!({
                    "id": item.id,
                    "title": item.title,
                    "year": item.year,
                    "creators": summary.creators,
                    "score": score,
                    "deep_link": deep_link(&item.id),
                }),
            ));
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }

    // The best match first; the id breaks ties so the order is stable.
    hits.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                a.1["id"]
                    .as_str()
                    .unwrap_or_default()
                    .cmp(b.1["id"].as_str().unwrap_or_default())
            })
    });
    hits.truncate(limit);
    Ok(hits.into_iter().map(|(_, hit)| hit).collect())
}

/// Add or remove one tag on one paper (CLI `tag add|remove`).
async fn tag_add_remove(ctx: &Ctx, id: &str, tag: &str, adding: bool) {
    let engine = open_ro_or_exit(ctx);
    let item = match engine.get_item(id) {
        Ok(Some(item)) => item,
        Ok(None) => {
            eprintln!("tag: no paper {id}");
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("tag: {e}");
            std::process::exit(1);
        }
    };
    let mut tags = item.tags.clone();
    if adding {
        if !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
            tags.push(tag.to_owned());
        }
    } else {
        tags.retain(|t| !t.eq_ignore_ascii_case(tag));
    }
    let mut writer = open_writer(ctx).await;
    match writer.set_item_tags(id, tags).await {
        Ok(v) => println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "id": id,
                "tags": v["item"]["tags"],
            }))
            .unwrap()
        ),
        Err(e) => {
            eprintln!("tag: {e}");
            std::process::exit(1);
        }
    }
}

/// Open the library read-only or exit with the usual hint.
fn open_ro_or_exit(ctx: &Ctx) -> scholara_core::AppEngine {
    scholara_core::AppEngine::open_ro(&ctx.db).unwrap_or_else(|e| {
        eprintln!(
            "open db {} read-only: {e}\nhint: create it first with `scholara-d --db {}`",
            ctx.db.display(),
            ctx.db.display()
        );
        std::process::exit(1);
    })
}

/// Build the mutation writer: the daemon over IPC, or this process when
/// `--standalone` says it is the only writer.
async fn open_writer(ctx: &Ctx) -> Writer {
    if ctx.standalone {
        let engine = scholara_core::AppEngine::open(&ctx.db).unwrap_or_else(|e| {
            eprintln!("open db {}: {e}", ctx.db.display());
            std::process::exit(1);
        });
        eprintln!(
            "standalone mode: this process is the single writer for {}",
            ctx.db.display()
        );
        return Writer::Local(Box::new(engine));
    }
    let sock = ctx.socket.clone().unwrap_or_else(default_socket);
    match connect_daemon(&sock, &ctx.db).await {
        Ok(c) => Writer::Daemon(c),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

/// Connect to the daemon when one is listening.
///
/// An explicit `--socket` names the daemon the user expects, so failing
/// to reach it is an error; the default socket is a probe — no daemon
/// there simply means the direct route.
async fn probe_daemon(ctx: &Ctx) -> Result<Option<scholara_ipc::Client>, String> {
    match &ctx.socket {
        Some(sock) => connect_daemon(sock, &ctx.db).await.map(Some),
        None => Ok(scholara_ipc::Client::connect(&default_socket()).await.ok()),
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `scholara backup <path>`: through the daemon when one is running
/// (snapshot under the writer lock), else a read-only snapshot here.
async fn backup_command(ctx: &Ctx, path: &Path) {
    let settings = ctx.settings_path();
    if !ctx.standalone {
        match probe_daemon(ctx).await {
            Ok(Some(mut client)) => {
                match client
                    .request(
                        "library.backup.create",
                        serde_json::json!({
                            "path": absolute(path).to_string_lossy(),
                            "settings_path": absolute(&settings).to_string_lossy(),
                        }),
                    )
                    .await
                {
                    Ok(report) => {
                        println!("{}", serde_json::to_string_pretty(&report).unwrap());
                        return;
                    }
                    Err(e) => {
                        eprintln!("backup: {e}");
                        std::process::exit(1);
                    }
                }
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
    match scholara_core::backup::create_backup(
        &ctx.db,
        Some(&settings),
        path,
        env!("CARGO_PKG_VERSION"),
    ) {
        Ok(report) => println!("{}", serde_json::to_string_pretty(&report).unwrap()),
        Err(e) => {
            eprintln!("backup: {e}");
            std::process::exit(1);
        }
    }
}

/// `scholara restore <backup.zip> [--yes]`.
///
/// The manifest is validated before anything is asked or touched.
/// With a daemon running the restore routes through it — the single
/// writer swaps its own connection. `--standalone` means "I am the
/// only writer", so it is refused while a daemon is actually
/// listening rather than racing it.
async fn restore_backup_command(ctx: &Ctx, path: &Path, yes: bool) {
    let manifest = match scholara_core::backup::read_manifest(path) {
        Ok(manifest) => manifest,
        Err(e) => {
            eprintln!("restore: {e}");
            std::process::exit(1);
        }
    };
    if !yes {
        eprintln!(
            "restore: {} is a Scholara backup from {} (app {}).\n\
             Restoring replaces {} and the settings file; timestamped safety copies \
             of both are kept beside them. Re-run with --yes to restore.",
            path.display(),
            manifest.created_at,
            manifest.app_version,
            ctx.db.display()
        );
        std::process::exit(2);
    }
    let settings = ctx.settings_path();
    match probe_daemon(ctx).await {
        Ok(Some(mut client)) => {
            if ctx.standalone {
                eprintln!(
                    "restore: a scholara-d daemon is listening, so --standalone would race it.\n\
                     Drop --standalone to restore through the daemon, or stop the daemon first."
                );
                std::process::exit(1);
            }
            match client
                .request(
                    "library.backup.restore",
                    serde_json::json!({
                        "path": absolute(path).to_string_lossy(),
                        "settings_path": absolute(&settings).to_string_lossy(),
                    }),
                )
                .await
            {
                Ok(report) => println!("{}", serde_json::to_string_pretty(&report).unwrap()),
                Err(e) => {
                    eprintln!("restore: {e}");
                    std::process::exit(1);
                }
            }
        }
        Ok(None) => match scholara_core::backup::restore_backup(path, &ctx.db, Some(&settings)) {
            Ok(report) => println!("{}", serde_json::to_string_pretty(&report).unwrap()),
            Err(e) => {
                eprintln!("restore: {e}");
                std::process::exit(1);
            }
        },
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

/// `scholara theme …`: the same settings file the desktop app uses.
fn theme_command(ctx: &Ctx, action: ThemeAction) {
    use scholara_core::settings_file;
    let settings = ctx.settings_path();
    let fail = |e: settings_file::SettingsError| -> ! {
        eprintln!("theme: {e}");
        std::process::exit(1);
    };
    match action {
        ThemeAction::List => match settings_file::list_themes(&settings) {
            Ok(entries) => println!("{}", serde_json::to_string_pretty(&entries).unwrap()),
            Err(e) => fail(e),
        },
        ThemeAction::Apply { name } => match settings_file::apply_theme(&settings, &name) {
            Ok(applied) => println!(
                "{}",
                serde_json::json!({"applied": applied, "settings": settings.display().to_string()})
            ),
            Err(e) => fail(e),
        },
        ThemeAction::Import { file } => {
            let text = match std::fs::read_to_string(&file) {
                Ok(text) => text,
                Err(e) => {
                    eprintln!("theme import: cannot read {}: {e}", file.display());
                    std::process::exit(1);
                }
            };
            let theme: scholara_models::CustomTheme = match serde_json::from_str(&text) {
                Ok(theme) => theme,
                Err(e) => {
                    eprintln!("theme import: {} is not a theme file: {e}", file.display());
                    std::process::exit(1);
                }
            };
            let warnings: Vec<String> = theme
                .contrast_warnings()
                .iter()
                .map(ToString::to_string)
                .collect();
            for warning in &warnings {
                eprintln!("theme import: warning: {warning}");
            }
            match settings_file::import_custom_theme(&settings, &theme) {
                Ok(imported) => println!(
                    "{}",
                    serde_json::json!({
                        "imported": imported.name,
                        "settings": settings.display().to_string(),
                        "warnings": warnings,
                    })
                ),
                Err(e) => fail(e),
            }
        }
        ThemeAction::Export { name, file } => match settings_file::find_theme(&settings, &name) {
            Ok(theme) => {
                let text = serde_json::to_string_pretty(&theme.normalized()).unwrap();
                if let Err(e) = std::fs::write(&file, format!("{text}\n")) {
                    eprintln!("theme export: cannot write {}: {e}", file.display());
                    std::process::exit(1);
                }
                println!(
                    "{}",
                    serde_json::json!({"exported": theme.name, "file": file.display().to_string()})
                );
            }
            Err(e) => fail(e),
        },
        ThemeAction::Delete { name } => {
            match settings_file::delete_custom_theme(&settings, &name) {
                Ok(deleted) => println!(
                    "{}",
                    serde_json::json!({"deleted": deleted, "settings": settings.display().to_string()})
                ),
                Err(e) => fail(e),
            }
        }
    }
}

/// Every item in the library, paging the keyset list and fetching each
/// full record (the list rows carry no DOI/abstract).
fn read_all_items(engine: &scholara_core::AppEngine) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = engine
            .list_items(cursor.as_deref(), 200, &ItemFilter::default())
            .map_err(|e| e.to_string())?;
        if page.items.is_empty() {
            break;
        }
        for summary in &page.items {
            if let Some(item) = engine.get_item(&summary.id).map_err(|e| e.to_string())? {
                items.push(item);
            }
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    Ok(items)
}

/// Parse a `--style` value or exit with the list of styles.
fn parse_style_or_exit(style: &str) -> scholara_bib::Style {
    style.parse().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    })
}

/// Fetch full records for `ids`, in the order given, or exit naming
/// the first id that is not a live paper.
fn resolve_items_or_exit(
    engine: &scholara_core::AppEngine,
    ids: &[String],
    cmd: &str,
) -> Vec<Item> {
    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        match engine.get_item(id) {
            Ok(Some(item)) if !item.deleted => items.push(item),
            Ok(_) => {
                eprintln!("{cmd}: no paper {id}");
                std::process::exit(1);
            }
            Err(e) => {
                eprintln!("{cmd}: {e}");
                std::process::exit(1);
            }
        }
    }
    items
}

/// Render items in one of the export formats (`biblatex` is the default,
/// the format the app and connector already speak).
fn export_items(format: &str, items: &[Item]) -> Result<String, String> {
    let rendered = match format {
        "biblatex" => scholara_bib::export_biblatex(items),
        "bibtex" => scholara_bib::export_bibtex(items),
        "ris" => scholara_bib::export_ris(items),
        "csl-json" => scholara_bib::export_csl_json(items),
        "csv" => scholara_bib::export_csv(items),
        other => return Err(format!("unknown format {other}")),
    };
    rendered.map_err(|e| e.to_string())
}

/// Parse an import file in one of the import formats. BibTeX/RIS are
/// all-or-nothing; CSL-JSON/CSV report malformed records in the
/// outcome and import the rest.
fn import_items(
    format: &str,
    text: &str,
    now_millis: i64,
) -> Result<scholara_bib::ImportOutcome, String> {
    let parsed = match format {
        "bibtex" => {
            scholara_bib::import_bibtex(text, now_millis).map(|items| scholara_bib::ImportOutcome {
                items,
                ..Default::default()
            })
        }
        "ris" => {
            scholara_bib::import_ris(text, now_millis).map(|items| scholara_bib::ImportOutcome {
                items,
                ..Default::default()
            })
        }
        "csl-json" => scholara_bib::import_csl_json(text, now_millis),
        "csv" => scholara_bib::import_csv(text, now_millis),
        other => return Err(format!("unknown format {other}")),
    };
    parsed.map_err(|e| e.to_string())
}

/// Parse an `--author` value: "Family, Given", or "Given Family"
/// (last word is the family name). A single word is a family name alone.
fn parse_author(s: &str) -> Creator {
    let (family, given) = match s.split_once(',') {
        Some((f, g)) => (f.trim().to_owned(), g.trim().to_owned()),
        None => match s.trim().rsplit_once(' ') {
            Some((g, f)) => (f.to_owned(), g.to_owned()),
            None => (s.trim().to_owned(), String::new()),
        },
    };
    Creator {
        id: ulid_id(),
        given_name: given,
        family_name: family,
        role: "author".to_string(),
    }
}

fn ulid_id() -> String {
    ulid::Ulid::new().to_string()
}
