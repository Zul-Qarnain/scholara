//! Core domain types for Scholara — items, collections, tags, creators,
//! keyset pages, filters, HLC op-log entries and domain events.
//!
//! Rules: all IDs are ULIDs (time-sortable, good for keyset pagination).
//! `ItemSummary` is the lightweight list-view row — never ship full
//! `Item` lists to the UI; always page with [`Page`] + cursor.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod theme;

pub use theme::{
    BUILTIN_THEME_IDS, BUILTIN_THEME_NAMES, ContrastWarning, CustomTheme, THEME_ROLES, ThemeColors,
    ThemeError, builtin_theme, builtin_themes, contrast_ratio, is_builtin_name, is_hex_color,
    parse_hex_color,
};

/// Validation / conversion errors for model types.
#[derive(Debug, Error)]
pub enum ModelError {
    /// Required field missing or empty (e.g. blank title).
    #[error("invalid item: {0}")]
    InvalidItem(String),
    /// Cursor string is not a valid ULID.
    #[error("invalid cursor: {0}")]
    InvalidCursor(String),
}

/// Zotero-compatible item types (subset; extend per spec 05 as needed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemType {
    Book,
    BookSection,
    JournalArticle,
    ConferencePaper,
    Thesis,
    Report,
    WebPage,
    Preprint,
    Attachment,
    Note,
    /// Forward-compatible catch-all, e.g. `Other("manuscript")`.
    Other(String),
}

impl ItemType {
    /// Stable string stored in SQLite (`item_type` column).
    #[must_use]
    pub fn as_str(&self) -> String {
        match self {
            Self::Book => "book".into(),
            Self::BookSection => "book_section".into(),
            Self::JournalArticle => "journal_article".into(),
            Self::ConferencePaper => "conference_paper".into(),
            Self::Thesis => "thesis".into(),
            Self::Report => "report".into(),
            Self::WebPage => "web_page".into(),
            Self::Preprint => "preprint".into(),
            Self::Attachment => "attachment".into(),
            Self::Note => "note".into(),
            Self::Other(s) => format!("other:{s}"),
        }
    }
}

impl std::str::FromStr for ItemType {
    type Err = std::convert::Infallible;

    /// Parse back from the SQLite `item_type` column. Infallible by design:
    /// unknown strings become `Other`, so stored data always round-trips.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "book" => Self::Book,
            "book_section" => Self::BookSection,
            "journal_article" => Self::JournalArticle,
            "conference_paper" => Self::ConferencePaper,
            "thesis" => Self::Thesis,
            "report" => Self::Report,
            "web_page" => Self::WebPage,
            "preprint" => Self::Preprint,
            "attachment" => Self::Attachment,
            "note" => Self::Note,
            _ => Self::Other(s.strip_prefix("other:").unwrap_or(s).to_owned()),
        })
    }
}

/// A person attached to an item (author, editor, translator…).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Creator {
    /// ULID string.
    pub id: String,
    pub given_name: String,
    pub family_name: String,
    /// e.g. "author", "editor".
    pub role: String,
}

impl Creator {
    /// Display form: "Family, Given".
    #[must_use]
    pub fn display(&self) -> String {
        format!("{}, {}", self.family_name, self.given_name)
    }
}

/// Full item record — detail view only, never used for lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// ULID string (primary key, time-sortable).
    pub id: String,
    pub item_type: ItemType,
    pub title: String,
    /// Free-form date string ("2024", "2024-03-15"…).
    pub date: Option<String>,
    /// Numeric year for sorting/filtering.
    pub year: Option<i32>,
    pub doi: Option<String>,
    pub url: Option<String>,
    /// Journal, book, proceedings or other container the item appeared in.
    #[serde(default)]
    pub container_title: Option<String>,
    #[serde(default)]
    pub volume: Option<String>,
    #[serde(default)]
    pub issue: Option<String>,
    /// Page range as printed, e.g. `123-145` or an article number.
    #[serde(default)]
    pub pages: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    /// Normalised ISBN-13 when known (ISBN-10 inputs are converted).
    #[serde(default)]
    pub isbn: Option<String>,
    #[serde(default)]
    pub issn: Option<String>,
    #[serde(default)]
    pub edition: Option<String>,
    /// arXiv identifier without version, e.g. `1706.03762`.
    #[serde(default)]
    pub arxiv_id: Option<String>,
    /// PubMed identifier, digits only.
    #[serde(default)]
    pub pmid: Option<String>,
    /// The paper's abstract, when the source provided one.
    #[serde(default)]
    pub abstract_text: Option<String>,
    pub creators: Vec<Creator>,
    pub tags: Vec<String>,
    /// Collection ULIDs this item belongs to.
    pub collections: Vec<String>,
    /// Unix millis.
    pub created_at: i64,
    /// Unix millis.
    pub updated_at: i64,
    pub deleted: bool,
}

/// Full-form metadata edit: every editable field present, empty means
/// clear. Tags/collections/favourite/notes/attachments are untouched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemMetadataPatch {
    pub item_type: ItemType,
    pub title: String,
    pub creators: Vec<Creator>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub doi: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub container_title: Option<String>,
    #[serde(default)]
    pub volume: Option<String>,
    #[serde(default)]
    pub issue: Option<String>,
    #[serde(default)]
    pub pages: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    #[serde(default)]
    pub isbn: Option<String>,
    #[serde(default)]
    pub issn: Option<String>,
    #[serde(default)]
    pub edition: Option<String>,
    #[serde(default)]
    pub arxiv_id: Option<String>,
    #[serde(default)]
    pub pmid: Option<String>,
    #[serde(default)]
    pub abstract_text: Option<String>,
}

impl ItemMetadataPatch {
    /// The patch that changes nothing (CLI partial edits start here).
    #[must_use]
    pub fn from_item(item: &Item) -> Self {
        Self {
            item_type: item.item_type.clone(),
            title: item.title.clone(),
            creators: item.creators.clone(),
            date: item.date.clone(),
            year: item.year,
            doi: item.doi.clone(),
            url: item.url.clone(),
            container_title: item.container_title.clone(),
            volume: item.volume.clone(),
            issue: item.issue.clone(),
            pages: item.pages.clone(),
            publisher: item.publisher.clone(),
            isbn: item.isbn.clone(),
            issn: item.issn.clone(),
            edition: item.edition.clone(),
            arxiv_id: item.arxiv_id.clone(),
            pmid: item.pmid.clone(),
            abstract_text: item.abstract_text.clone(),
        }
    }
}

impl Item {
    /// Minimal constructor; validates title non-empty.
    pub fn new(
        item_type: ItemType,
        title: impl Into<String>,
        now_millis: i64,
    ) -> Result<Self, ModelError> {
        let title = title.into();
        if title.trim().is_empty() {
            return Err(ModelError::InvalidItem("title must not be empty".into()));
        }
        let id = ulid::Ulid::new().to_string();
        Ok(Self {
            id,
            item_type,
            title,
            date: None,
            year: None,
            doi: None,
            url: None,
            container_title: None,
            volume: None,
            issue: None,
            pages: None,
            publisher: None,
            isbn: None,
            issn: None,
            edition: None,
            arxiv_id: None,
            pmid: None,
            abstract_text: None,
            creators: Vec::new(),
            tags: Vec::new(),
            collections: Vec::new(),
            created_at: now_millis,
            updated_at: now_millis,
            deleted: false,
        })
    }
}

/// Lightweight list row — what `list_items_keyset` returns per row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemSummary {
    pub id: String,
    pub item_type: ItemType,
    pub title: String,
    pub year: Option<i32>,
    /// Pre-joined creator display names, e.g. "Doe, Jane; Smith, John".
    pub creators: String,
    /// Starred in the library (the sidebar "Favorites" filter).
    pub is_favorite: bool,
    /// Tags carried by the item, for the coloured pills in the library list.
    pub tags: Vec<String>,
    /// Unix millis of the last mutation. For a trashed item this is when it
    /// was moved to the trash (the trash list is ordered by it).
    #[serde(default)]
    pub updated_at: i64,
    /// Journal/proceedings/series, for the list venue line.
    #[serde(default)]
    pub container_title: Option<String>,
    /// `unread` / `reading` / `read` (local reading state).
    #[serde(default = "default_reading_status")]
    pub reading_status: String,
    /// Reading priority 0 (none) to 3 (high).
    #[serde(default)]
    pub priority: i64,
    /// A retraction/withdrawal notice is recorded for this paper.
    #[serde(default)]
    pub retracted: bool,
}

fn default_reading_status() -> String {
    "unread".into()
}

/// What happened to the open-access PDF during an identifier add.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PdfStatus {
    /// A legal open-access PDF was downloaded and attached.
    Downloaded {
        /// Stored attachment filename.
        filename: String,
        /// Where it came from (`arXiv`, `Unpaywall`, `OpenAlex`).
        source: String,
    },
    /// No legal open-access copy was found.
    NoOpenAccess,
    /// An OA copy was known but the download/validation failed.
    Failed {
        /// Human-readable reason.
        reason: String,
    },
    /// The caller asked not to download.
    Skipped,
}

/// Outcome of one magic-wand add-by-identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddIdentifierOutcome {
    /// Id of the added (or already-present) item.
    pub item_id: String,
    /// Title of the added (or already-present) item.
    pub title: String,
    /// True when the item was already in the library and nothing new
    /// was inserted.
    pub duplicate: bool,
    /// Which field matched for a duplicate (`doi`, `isbn`, `arxiv`,
    /// `pmid`, `title`).
    pub matched_on: Option<String>,
    /// Human label of the parsed identifier, e.g. `DOI 10.1000/xyz`.
    pub identifier_label: String,
    /// Open-access PDF outcome.
    pub pdf: PdfStatus,
}

/// How a dropped-PDF add turned out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddPdfStatus {
    /// An identifier was found in the PDF and its metadata resolved.
    Identified,
    /// The paper was already in the library; the PDF was attached to
    /// the existing record instead of creating a duplicate.
    Duplicate,
    /// Identification (or metadata resolution) failed, so a stub was
    /// saved — titled from the PDF's first page when a title could be
    /// read, otherwise from the filename — with the PDF attached.
    /// The file is never lost.
    Stub,
}

/// Outcome of one dropped-PDF add (`scholara add --pdf`, the desktop
/// Add dialog's PDF mode, IPC `library.add_pdf`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddPdfOutcome {
    /// Id of the added (or already-present) item.
    pub item_id: String,
    /// Title of the added (or already-present) item.
    pub title: String,
    /// Identified, duplicate or stub (see [`AddPdfStatus`]).
    pub status: AddPdfStatus,
    /// Which field matched for a duplicate (`doi`, `isbn`, `arxiv`,
    /// `title`).
    pub matched_on: Option<String>,
    /// Human label of the identifier found in the PDF, when one was
    /// found (even if resolving it failed and a stub was saved).
    pub identifier_label: Option<String>,
    /// The stored attachment (an existing one when the same file was
    /// already attached to the duplicate record).
    pub attachment: Attachment,
    /// One-line human summary for the status line / CLI.
    pub message: String,
}

/// Outcome of one import run.
///
/// It lives in the models crate so that the importer, the daemon and the
/// desktop app can all speak about it without the app having to depend on
/// the importer itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    /// How many items were brought across.
    pub items_imported: usize,
    /// How many attachments were already in the blob store.
    pub blobs_deduped: usize,
    /// How many child notes were brought across.
    #[serde(default)]
    pub notes_imported: usize,
    /// How many PDF annotations were brought across.
    #[serde(default)]
    pub annotations_imported: usize,
    /// How many attachment rows were created (these sync; the blob
    /// bytes travel beside the op log).
    #[serde(default)]
    pub attachments_imported: usize,
    /// How many records were skipped.
    pub skipped: usize,
    /// What could not be imported, and why.
    pub errors: Vec<String>,
}

/// A keyset page: `items.len() <= limit`; `next_cursor` is `None` on last page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

/// Why two items were judged to be the same paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateMatch {
    /// Both records carry the same DOI — the strongest signal there is.
    Doi,
    /// Both records carry the same ISBN.
    Isbn,
    /// The titles are the same once case and punctuation are ignored.
    Title,
}

/// A set of library records that look like the same paper.
///
/// Zotero calls this "duplicate items"; Scholara reports the groups so the
/// user can decide which record to keep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateGroup {
    /// The value the records were matched on: the DOI, or the normalised
    /// title when there is no DOI.
    pub key: String,
    /// What the group was matched on.
    pub matched_on: DuplicateMatch,
    /// The records in the group, oldest first.
    pub items: Vec<ItemSummary>,
}

/// Sort order for the library list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ItemSort {
    /// Newest added first (ULID descending).
    AddedNewest,
    /// Oldest added first (ULID ascending) — the default.
    #[default]
    AddedOldest,
    /// Publication year, newest first.
    YearNewest,
    /// Title A→Z (case-insensitive).
    TitleAz,
    /// Reading queue: priority high→low, then oldest added.
    PriorityQueue,
}

/// Filters for [`crate`] list queries. All fields optional (AND-combined).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemFilter {
    /// Substring match on title (case-insensitive).
    pub query: Option<String>,
    /// Only items in this collection ULID.
    pub collection_id: Option<String>,
    /// Legacy single-tag filter, kept so older IPC/CLI clients that send
    /// `{"tag": "ml"}` keep working. Merged into [`Self::tags`] by
    /// [`Self::effective_tags`]; new code sets `tags` instead.
    #[serde(default)]
    pub tag: Option<String>,
    /// Only items carrying these tags, combined per [`Self::tag_mode`]
    /// (the same all/any semantics as saved-search conditions).
    #[serde(default)]
    pub tags: Vec<String>,
    /// `All` (default): an item must carry every selected tag.
    /// `Any`: carrying at least one selected tag is enough.
    #[serde(default)]
    pub tag_mode: SearchMatchMode,
    /// Only this type.
    pub item_type: Option<ItemType>,
    /// Only starred (`true`) or only unstarred (`false`) items.
    pub favorites: Option<bool>,
    /// Only items that belong to no collection at all (`true`), or only items
    /// that belong to at least one collection (`false`).
    pub unfiled: Option<bool>,
    /// Default false — trashed items hidden.
    pub include_deleted: bool,
    /// How the list is ordered.
    #[serde(default)]
    pub sort: ItemSort,
    /// Only these reading statuses (empty = all).
    #[serde(default)]
    pub reading_statuses: Vec<String>,
    /// Only retracted (`true`) or only non-retracted (`false`) items.
    #[serde(default)]
    pub retracted: Option<bool>,
}

impl ItemFilter {
    /// The tags this filter actually tests: the legacy single `tag`
    /// merged with `tags`, trimmed, empties dropped, duplicates removed
    /// (first spelling wins, order preserved).
    pub fn effective_tags(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for raw in self.tag.iter().chain(self.tags.iter()) {
            let tag = raw.trim();
            if !tag.is_empty() && !out.iter().any(|t| t == tag) {
                out.push(tag.to_owned());
            }
        }
        out
    }

    /// Toggle one tag in the multi-tag selection (sidebar click).
    /// Returns true when the tag is selected after the toggle.
    pub fn toggle_tag(&mut self, name: &str) -> bool {
        let mut tags = self.effective_tags();
        let selected = if let Some(pos) = tags.iter().position(|t| t == name) {
            tags.remove(pos);
            false
        } else {
            tags.push(name.to_owned());
            true
        };
        self.tag = None;
        self.tags = tags;
        selected
    }

    /// Drop the whole tag selection (mode is kept for the next pick).
    pub fn clear_tags(&mut self) {
        self.tag = None;
        self.tags.clear();
    }
}

/// Whether every condition in a saved search must match, or any one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMatchMode {
    #[default]
    All,
    Any,
}

impl SearchMatchMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Any => "any",
        }
    }
}
impl std::str::FromStr for SearchMatchMode {
    type Err = ModelError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "all" => Ok(Self::All),
            "any" => Ok(Self::Any),
            other => Err(ModelError::InvalidItem(format!(
                "unknown match mode: {other}"
            ))),
        }
    }
}

/// A field a saved-search condition can test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchField {
    Title,
    Creator,
    Tag,
    Collection,
    ItemType,
    Year,
    Doi,
    Container,
    Publisher,
    Abstract,
    Favorite,
    Unfiled,
    HasPdf,
    ReadingStatus,
    Priority,
    Retracted,
}
impl SearchField {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Creator => "creator",
            Self::Tag => "tag",
            Self::Collection => "collection",
            Self::ItemType => "item_type",
            Self::Year => "year",
            Self::Doi => "doi",
            Self::Container => "container",
            Self::Publisher => "publisher",
            Self::Abstract => "abstract",
            Self::Favorite => "favorite",
            Self::Unfiled => "unfiled",
            Self::HasPdf => "has_pdf",
            Self::ReadingStatus => "reading_status",
            Self::Priority => "priority",
            Self::Retracted => "retracted",
        }
    }
}
impl std::str::FromStr for SearchField {
    type Err = ModelError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(
            match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
                "title" => Self::Title,
                "creator" | "author" => Self::Creator,
                "tag" => Self::Tag,
                "collection" => Self::Collection,
                "item_type" | "type" => Self::ItemType,
                "year" => Self::Year,
                "doi" => Self::Doi,
                "container" | "journal" | "venue" => Self::Container,
                "publisher" => Self::Publisher,
                "abstract" => Self::Abstract,
                "favorite" | "favourite" | "starred" => Self::Favorite,
                "unfiled" => Self::Unfiled,
                "has_pdf" | "pdf" | "attachment" => Self::HasPdf,
                "reading_status" | "status" => Self::ReadingStatus,
                "priority" => Self::Priority,
                "retracted" => Self::Retracted,
                other => {
                    return Err(ModelError::InvalidItem(format!(
                        "unknown search field: {other}"
                    )));
                }
            },
        )
    }
}

/// How a saved-search condition compares its field with its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchOperator {
    Contains,
    Is,
    IsNot,
    StartsWith,
    GreaterThan,
    LessThan,
    IsEmpty,
    IsNotEmpty,
}
impl SearchOperator {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::Is => "is",
            Self::IsNot => "is_not",
            Self::StartsWith => "starts_with",
            Self::GreaterThan => "greater_than",
            Self::LessThan => "less_than",
            Self::IsEmpty => "is_empty",
            Self::IsNotEmpty => "is_not_empty",
        }
    }
}
impl std::str::FromStr for SearchOperator {
    type Err = ModelError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(
            match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
                "contains" => Self::Contains,
                "is" | "=" | "equals" => Self::Is,
                "is_not" | "!=" | "not" => Self::IsNot,
                "starts_with" => Self::StartsWith,
                "greater_than" | ">" | "after" => Self::GreaterThan,
                "less_than" | "<" | "before" => Self::LessThan,
                "is_empty" | "empty" => Self::IsEmpty,
                "is_not_empty" | "not_empty" => Self::IsNotEmpty,
                other => {
                    return Err(ModelError::InvalidItem(format!(
                        "unknown search operator: {other}"
                    )));
                }
            },
        )
    }
}

/// One condition of a saved search: `field operator value`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchCondition {
    pub field: SearchField,
    pub operator: SearchOperator,
    #[serde(default)]
    pub value: String,
}
impl SearchCondition {
    /// Parse the CLI form `field:operator:value` (value may contain `:`).
    pub fn parse(raw: &str) -> Result<Self, ModelError> {
        let mut parts = raw.splitn(3, ':');
        let (Some(field), Some(operator)) = (parts.next(), parts.next()) else {
            return Err(ModelError::InvalidItem(format!(
                "condition must be field:operator:value, got: {raw}"
            )));
        };
        Ok(Self {
            field: field.parse()?,
            operator: operator.parse()?,
            value: parts.next().unwrap_or_default().trim().to_owned(),
        })
    }
    pub fn validate(&self) -> Result<(), ModelError> {
        let needs_value = !matches!(
            self.operator,
            SearchOperator::IsEmpty | SearchOperator::IsNotEmpty
        );
        if needs_value && self.value.trim().is_empty() {
            return Err(ModelError::InvalidItem(format!(
                "{} condition needs a value",
                self.field.as_str()
            )));
        }
        match self.field {
            SearchField::Year | SearchField::Priority
                if needs_value && self.value.trim().parse::<i64>().is_err() =>
            {
                Err(ModelError::InvalidItem(format!(
                    "{} condition needs a number, got: {}",
                    self.field.as_str(),
                    self.value
                )))
            }
            SearchField::Favorite
            | SearchField::Unfiled
            | SearchField::HasPdf
            | SearchField::Retracted
                if needs_value
                    && !matches!(
                        self.value.trim().to_ascii_lowercase().as_str(),
                        "true" | "false" | "yes" | "no" | "1" | "0"
                    ) =>
            {
                Err(ModelError::InvalidItem(format!(
                    "{} condition needs true or false, got: {}",
                    self.field.as_str(),
                    self.value
                )))
            }
            _ => Ok(()),
        }
    }
}

/// A saved search (smart collection): a named set of conditions whose
/// results are always live — nothing is copied, the query re-runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSearch {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub match_mode: SearchMatchMode,
    pub conditions: Vec<SearchCondition>,
    pub created_at: i64,
    pub updated_at: i64,
}
impl SavedSearch {
    pub fn new(
        name: impl Into<String>,
        match_mode: SearchMatchMode,
        conditions: Vec<SearchCondition>,
        now_millis: i64,
    ) -> Result<Self, ModelError> {
        let s = Self {
            id: ulid::Ulid::new().to_string(),
            name: name.into(),
            match_mode,
            conditions,
            created_at: now_millis,
            updated_at: now_millis,
        };
        s.validate()?;
        Ok(s)
    }
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.name.trim().is_empty() {
            return Err(ModelError::InvalidItem("saved search needs a name".into()));
        }
        if self.conditions.is_empty() || self.conditions.len() > 20 {
            return Err(ModelError::InvalidItem(
                "saved search needs between 1 and 20 conditions".into(),
            ));
        }
        for c in &self.conditions {
            c.validate()?;
        }
        Ok(())
    }
}

/// A saved search plus its live result count, for the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSearchSummary {
    pub saved_search: SavedSearch,
    pub count: i64,
}

/// An RSS/Atom subscription. Feed configuration is local-only; papers
/// saved from it sync like any other item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feed {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Collection new entries are filed into.
    pub collection_id: String,
    pub created_at: i64,
    pub last_refreshed_at: Option<i64>,
    pub last_error: Option<String>,
}

/// Outcome of refreshing one feed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedRefreshReport {
    pub feed_id: String,
    pub fetched: usize,
    pub added: usize,
    pub duplicates: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

/// A user collection (folder). `parent_id` builds the tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
}

/// One visible row of the collection tree: a collection, its indent
/// depth, and whether it has children (so the UI can draw a
/// expand/collapse chevron).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionTreeRow {
    pub collection: Collection,
    pub depth: usize,
    pub has_children: bool,
}

/// Flatten collections into tree order for the sidebar.
///
/// Siblings keep the input order (the database returns name order).
/// A collection whose parent is missing (deleted on a peer, not yet
/// synced) renders as a root rather than vanishing, and a parent cycle
/// left by concurrent moves is broken by rendering the unreachable
/// remainder as roots — every collection appears exactly once.
/// Children of a collection in `collapsed` are hidden.
pub fn collection_tree_rows(
    collections: &[Collection],
    collapsed: &[String],
) -> Vec<CollectionTreeRow> {
    use std::collections::{HashMap, HashSet};
    let known: HashSet<&str> = collections.iter().map(|c| c.id.as_str()).collect();
    let mut children: HashMap<&str, Vec<&Collection>> = HashMap::new();
    let mut roots: Vec<&Collection> = Vec::new();
    for col in collections {
        match col.parent_id.as_deref() {
            Some(parent) if parent != col.id && known.contains(parent) => {
                children.entry(parent).or_default().push(col);
            }
            _ => roots.push(col),
        }
    }
    fn walk(
        col: &Collection,
        depth: usize,
        children: &std::collections::HashMap<&str, Vec<&Collection>>,
        collapsed: &[String],
        visited: &mut std::collections::HashSet<String>,
        out: &mut Vec<CollectionTreeRow>,
    ) {
        if !visited.insert(col.id.clone()) {
            return;
        }
        let kids = children.get(col.id.as_str());
        out.push(CollectionTreeRow {
            collection: col.clone(),
            depth,
            has_children: kids.is_some_and(|k| !k.is_empty()),
        });
        if let Some(kids) = kids {
            if collapsed.iter().any(|id| id == &col.id) {
                // Hidden, but still accounted for: without marking the
                // subtree visited it would resurface below as "cycle"
                // roots.
                fn hide(
                    col: &Collection,
                    children: &std::collections::HashMap<&str, Vec<&Collection>>,
                    visited: &mut std::collections::HashSet<String>,
                ) {
                    if visited.insert(col.id.clone())
                        && let Some(kids) = children.get(col.id.as_str())
                    {
                        for kid in kids {
                            hide(kid, children, visited);
                        }
                    }
                }
                for kid in kids {
                    hide(kid, children, visited);
                }
            } else {
                for kid in kids {
                    walk(kid, depth + 1, children, collapsed, visited, out);
                }
            }
        }
    }
    let mut out = Vec::with_capacity(collections.len());
    let mut visited = HashSet::new();
    for root in &roots {
        walk(root, 0, &children, collapsed, &mut visited, &mut out);
    }
    // Whatever is left sits on (or under) a parent cycle: surface it as
    // roots instead of hiding collections the user owns.
    for col in collections {
        if !visited.contains(&col.id) {
            walk(col, 0, &children, collapsed, &mut visited, &mut out);
        }
    }
    out
}

/// Append-only Hybrid Logical Clock log entry (spec 01 §sync).
/// Same-transaction write with the row mutation; replayed LWW by
/// `scholara-sync` for deterministic convergence. `ts` is the physical-ms
/// component of `hlc` (index-friendly copy for range pulls).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpLogEntry {
    /// HLC string `millis-counter-node`, lexicographically sortable.
    pub hlc: String,
    pub node_id: String,
    /// Table/entity name, e.g. "items".
    pub entity: String,
    /// Entity ULID.
    pub entity_id: String,
    /// JSON operation payload (full row snapshot for upserts).
    pub op: serde_json::Value,
    /// Physical millis from `hlc`; mirrors the `op_log.ts` column.
    pub ts: i64,
}

/// Lightweight broadcast event from `scholara-d` over `scholara-ipc`.
/// Defined here so db/core/ipc share one envelope (revisit if framing diverges).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainEvent {
    /// e.g. "item.upserted", "item.deleted".
    pub kind: String,
    pub entity_id: String,
    /// HLC of the originating op.
    pub hlc: String,
}

/// A user note attached to an item (Markdown body).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub item_id: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// A file attached to an item (PDF today; the blob may live in the
/// content-addressed blob store).
///
/// The row syncs through the op log (issue #33): the snapshot carries
/// `blob_size`/`mime` so a peer can show the attachment before (or
/// without) the bytes arriving. `downloaded` is NOT stored and never
/// travels in an op — it is this device's answer to "is the blob file
/// in the local store?", filled in by whoever knows the storage root
/// (core, the desktop store); the database layer leaves it `false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub item_id: String,
    pub blob_hash: Option<String>,
    pub filename: String,
    /// Blob size in bytes, when known.
    #[serde(default)]
    pub blob_size: Option<i64>,
    /// Blob MIME type, when known (`application/pdf` today).
    #[serde(default)]
    pub mime: Option<String>,
    /// True when the blob bytes are present in this device's store.
    /// A synced attachment whose blob has not arrived (or whose
    /// transport does not carry bytes) reads `false`: shown as
    /// not-downloaded, never as a corrupt file.
    #[serde(default)]
    pub downloaded: bool,
}

/// A highlight / annotation on a PDF page, grounded by a bounding box.
///
/// Syncs through the op log as its own entity (issue #33). The op
/// snapshot deliberately carries `chunk_id: null`: chunk ids are local
/// rowids of the indexing pass, meaningless (and possibly dangling)
/// on a peer. Page/bbox/text/note/color are the portable grounding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: String,
    pub item_id: String,
    /// Chunk this annotation was grounded in, when it came from chunked text.
    /// Local-only: never synced (see above).
    #[serde(default)]
    pub chunk_id: Option<i64>,
    /// 0-based PDF page.
    #[serde(default)]
    pub page: Option<i32>,
    /// Bounding box as JSON, e.g. `[[x0,y0,x1,y1]]` in PDF points.
    #[serde(default = "default_bbox")]
    pub bbox: String,
    /// The highlighted text.
    #[serde(default)]
    pub text: String,
    /// Optional user comment on the highlight.
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

fn default_bbox() -> String {
    "[]".to_owned()
}

/// True for a well-formed blob hash: a 64-char lowercase hex BLAKE3
/// digest. Anything else must never reach a filesystem path or a URL
/// — a peer-supplied hash is untrusted input.
#[must_use]
pub fn is_blob_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// One stored text chunk of a paper (chunker output over its full text).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemChunk {
    pub chunk_id: i64,
    pub idx: i64,
    pub text: String,
    /// Bounding boxes as JSON (`[]` when the chunker had none).
    pub bbox: String,
    /// 0-based PDF page the chunk came from, when indexed from a PDF.
    #[serde(default)]
    pub page: Option<i32>,
    /// Attachment the chunk was indexed from, when known.
    #[serde(default)]
    pub attachment_id: Option<String>,
}

/// One full-text hit inside a paper's PDF: the passage, its page, and
/// the bounding box that grounds it on that page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FullTextHit {
    pub item_id: String,
    pub title: String,
    pub chunk_id: i64,
    /// 0-based PDF page.
    pub page: Option<i32>,
    /// Bounding boxes as JSON (`[[x0,y0,x1,y1]]` in PDF points).
    pub bbox: String,
    /// The matching passage (a window of the chunk around the match).
    pub snippet: String,
    /// Fused hybrid score (BM25 + hashed-embedding cosine, RRF).
    pub score: f64,
}

/// Outcome of one PDF indexing run (attach, download, or backfill).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexReport {
    pub attachments_indexed: usize,
    pub chunks_written: usize,
    pub attachments_skipped: usize,
    pub errors: Vec<String>,
}

/// One CrossRef update notice attached to a paper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetractionNotice {
    /// Normalised kind: retraction, withdrawal, expression_of_concern,
    /// correction, reinstatement, or the raw CrossRef type.
    pub kind: String,
    /// DOI of the notice itself, when CrossRef records one.
    pub notice_doi: Option<String>,
    /// Human label from CrossRef, when present.
    pub label: Option<String>,
    /// Source, e.g. publisher or retraction-watch.
    pub source: Option<String>,
    /// Notice date as `YYYY-MM-DD` (partial dates keep known parts).
    pub date: Option<String>,
}

/// Result of checking one paper for retraction/update notices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetractionCheck {
    pub item_id: String,
    pub doi: Option<String>,
    /// False when there is no DOI or CrossRef could not be reached;
    /// prior recorded state is preserved in that case.
    pub checked: bool,
    pub retracted: bool,
    pub note: Option<String>,
    pub notices: Vec<RetractionNotice>,
    pub checked_at: Option<i64>,
}

/// Aggregate result of checking many papers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetractionReport {
    pub checked: usize,
    pub retracted: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub results: Vec<RetractionCheck>,
}

/// Live counts for the left sidebar of the library tree.
///
/// Computed in one round trip so the sidebar never shows counts from
/// different snapshots of the database.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarCounts {
    /// Every non-trashed item.
    pub all: i64,
    /// Items flagged as favourite.
    pub favorites: i64,
    /// Items that belong to no collection.
    pub unfiled: i64,
    /// Per-collection counts, keyed by collection id.
    pub collections: Vec<CollectionCount>,
    /// Per-tag counts, keyed by tag name.
    pub tags: Vec<TagCount>,
    /// Exact number of trashed items.
    #[serde(default)]
    pub trash: i64,
    /// Unread + reading papers (the reading queue).
    #[serde(default)]
    pub reading_queue: i64,
    /// Papers with a recorded retraction notice.
    #[serde(default)]
    pub retracted: i64,
}

/// Item count for one collection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionCount {
    pub collection_id: String,
    /// Papers filed directly in this collection.
    pub count: i64,
    /// Papers in this collection or any descendant (distinct papers),
    /// matching what selecting the collection in the sidebar shows.
    #[serde(default)]
    pub rollup_count: i64,
}

/// Item count for one tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagCount {
    pub tag: String,
    pub count: i64,
    /// Tag colour as `#rrggbb`, when the user assigned one.
    #[serde(default)]
    pub color: Option<String>,
}

/// Outcome of a tag rename/merge/recolour/delete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagOutcome {
    /// The tag name after the operation.
    pub tag: String,
    /// True when a rename merged into an existing tag.
    pub merged: bool,
    /// Papers carrying the tag before the operation.
    pub affected: i64,
}

/// The canonical deep link for an item.
///
/// One definition, shared by the MCP server, the connector and the desktop
/// app — previously each built the string itself and they could drift.
pub fn deep_link(item_id: &str) -> String {
    format!("scholara://item/{item_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> i64 {
        1_700_000_000_000
    }

    #[test]
    fn item_rejects_blank_title() {
        assert!(Item::new(ItemType::Book, "   ", now()).is_err());
    }

    #[test]
    fn item_type_round_trips() {
        for t in [
            ItemType::Book,
            ItemType::JournalArticle,
            ItemType::Other("manuscript".into()),
        ] {
            assert_eq!(t.as_str().parse(), Ok(t));
        }
    }

    #[test]
    fn item_without_rich_fields_still_deserializes() {
        // An op-log snapshot written before the rich fields existed.
        let old = r#"{"id":"01ARZ3NDEKTSV4RRFFQ69G5FAV","item_type":"book",
            "title":"Old Book","date":null,"year":2001,"doi":null,"url":null,
            "creators":[],"tags":[],"collections":[],
            "created_at":1,"updated_at":1,"deleted":false}"#;
        let item: Item = serde_json::from_str(old).unwrap();
        assert_eq!(item.title, "Old Book");
        assert!(item.container_title.is_none());
        assert!(item.isbn.is_none());
        assert!(item.arxiv_id.is_none());
        assert!(item.pmid.is_none());
    }

    #[test]
    fn page_serde_round_trip() {
        let p = Page {
            items: vec![ItemSummary {
                tags: Vec::new(),
                id: ulid::Ulid::new().to_string(),
                item_type: ItemType::Preprint,
                title: "Test".into(),
                year: Some(2024),
                creators: "Doe, Jane".into(),
                is_favorite: false,
                updated_at: 1_700_000_000_000,
                container_title: None,
                reading_status: "unread".into(),
                priority: 0,
                retracted: false,
            }],
            next_cursor: None,
        };
        let s = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Page<ItemSummary>>(&s).unwrap(), p);
    }

    #[test]
    fn multi_tag_filter_merges_legacy_tag_and_toggles() {
        let mut f = ItemFilter {
            tag: Some("ml".into()),
            tags: vec!["vision".into(), "ml".into(), "  ".into()],
            ..Default::default()
        };
        assert_eq!(f.effective_tags(), vec!["ml", "vision"]);
        assert_eq!(f.tag_mode, SearchMatchMode::All);
        assert!(!f.toggle_tag("ml"));
        assert_eq!(f.effective_tags(), vec!["vision"]);
        assert!(f.toggle_tag("nlp"));
        assert_eq!(f.effective_tags(), vec!["vision", "nlp"]);
        f.clear_tags();
        assert!(f.effective_tags().is_empty());
        // An old client sending only {"tag": ...} still parses.
        let old: ItemFilter = serde_json::from_str(
            r#"{"query":null,"collection_id":null,"tag":"ml","item_type":null,
                "favorites":null,"unfiled":null,"include_deleted":false}"#,
        )
        .unwrap();
        assert_eq!(old.effective_tags(), vec!["ml"]);
    }

    #[test]
    fn collection_tree_rows_indent_collapse_and_survive_cycles() {
        let col = |id: &str, parent: Option<&str>| Collection {
            id: id.into(),
            name: id.into(),
            parent_id: parent.map(str::to_owned),
        };
        let cols = vec![
            col("b-child", Some("a-root")),
            col("a-root", None),
            col("c-grandchild", Some("b-child")),
            col("d-orphan", Some("missing")),
            col("e-cycle", Some("f-cycle")),
            col("f-cycle", Some("e-cycle")),
        ];
        let rows = collection_tree_rows(&cols, &[]);
        let shape: Vec<(&str, usize)> = rows
            .iter()
            .map(|r| (r.collection.id.as_str(), r.depth))
            .collect();
        assert_eq!(
            shape,
            vec![
                ("a-root", 0),
                ("b-child", 1),
                ("c-grandchild", 2),
                ("d-orphan", 0),
                ("e-cycle", 0),
                ("f-cycle", 1),
            ]
        );
        assert!(rows[0].has_children && !rows[2].has_children);
        let collapsed = collection_tree_rows(&cols, &["a-root".to_owned()]);
        assert!(
            !collapsed.iter().any(|r| r.collection.id == "b-child"),
            "collapsed children are hidden"
        );
    }
}
