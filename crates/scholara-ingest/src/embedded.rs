//! Clean-room embedded-metadata capture (issue #32).
//!
//! Generic extractors over public, standardised page metadata — never a
//! per-site translator corpus:
//!
//! - HighWire `citation_*` meta tags (the Google Scholar convention),
//! - Dublin Core `DC.*` / `dcterms.*` meta tags,
//! - schema.org JSON-LD (`ScholarlyArticle`, `Article`, `Book`, …),
//! - OpenGraph `og:*` (plus `article:*`) meta tags,
//! - COinS (`span.Z3988`, OpenURL KEV in the `title` attribute).
//!
//! Plus three hand-written site rules taken from public URL structure
//! only: arXiv abs/pdf pages, PubMed article pages, and doi.org links
//! ([`site_identifier`]).
//!
//! The browser extension harvests the same shapes from the live DOM and
//! posts them to the connector as an [`EmbeddedCapture`]; the connector
//! maps them onto an `Item` with [`EmbeddedCapture::normalized`] +
//! [`apply_captured`]. [`extract_from_html`] produces the identical
//! capture from raw HTML, so the mapping is testable with fake fixtures
//! and reusable anywhere HTML is available. Field priority is
//! `citation_*` > JSON-LD > Dublin Core > COinS > OpenGraph: the most
//! bibliographic source wins, the sparsest only fills gaps.

use crate::resolvers::{Identifier, normalize_arxiv_id, normalize_doi, normalize_isbn};
use scholara_models::{Creator, Item, ItemType};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// One page's embedded metadata, grouped by source standard. This is
/// the wire shape the extension sends inside `POST /v1/save` as
/// `embedded`; every group is optional and unknown fields are ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedCapture {
    #[serde(default)]
    pub citation: CitationMeta,
    #[serde(default)]
    pub dublin_core: DublinCoreMeta,
    /// The raw schema.org JSON-LD object/array as found on the page.
    #[serde(default)]
    pub json_ld: Option<Value>,
    #[serde(default)]
    pub open_graph: OpenGraphMeta,
    /// COinS OpenURL KEV pairs, e.g. `rft.atitle` → `["…"]`. A bare
    /// string value is also accepted and read as a one-element list.
    #[serde(default, deserialize_with = "de_coins")]
    pub coins: BTreeMap<String, Vec<String>>,
}

/// HighWire `citation_*` meta tags.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CitationMeta {
    #[serde(default)]
    pub title: Option<String>,
    /// One `citation_author` tag per author, in page order.
    #[serde(default)]
    pub authors: Vec<String>,
    /// `citation_date` / `citation_publication_date` / `citation_online_date`.
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub journal_title: Option<String>,
    #[serde(default)]
    pub conference_title: Option<String>,
    #[serde(default)]
    pub volume: Option<String>,
    #[serde(default)]
    pub issue: Option<String>,
    #[serde(default)]
    pub firstpage: Option<String>,
    #[serde(default)]
    pub lastpage: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    #[serde(default)]
    pub isbn: Option<String>,
    #[serde(default)]
    pub issn: Option<String>,
    #[serde(default)]
    pub doi: Option<String>,
    #[serde(default)]
    pub arxiv_id: Option<String>,
    #[serde(default)]
    pub pmid: Option<String>,
    /// `citation_pdf_url`: the page's own advertised PDF. The connector
    /// downloads it only through the validated attach path (`%PDF-`
    /// magic + size cap); a failure never loses the save.
    #[serde(default)]
    pub pdf_url: Option<String>,
    #[serde(default, alias = "abstract")]
    pub abstract_text: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
}

/// Dublin Core `DC.*` / `dcterms.*` meta tags.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DublinCoreMeta {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub creator: Vec<String>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    /// `DC.identifier` values: DOIs, ISBNs, PMIDs, URLs, … — scanned
    /// for recognisable identifiers during normalisation.
    #[serde(default)]
    pub identifier: Vec<String>,
    /// `DC.source`: the journal/proceedings the item appeared in.
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub subject: Vec<String>,
    #[serde(default, rename = "type")]
    pub type_: Option<String>,
}

/// OpenGraph `og:*` / `article:*` meta tags (the sparse fallback).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OpenGraphMeta {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, rename = "type")]
    pub type_: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub site_name: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    /// `article:published_time`.
    #[serde(default)]
    pub published_time: Option<String>,
}

/// The capture mapped onto library fields, source priority applied.
/// Every field is optional: a sparse page yields a sparse record, and
/// identifier enrichment (CrossRef/arXiv/…) fills what remains missing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CapturedMetadata {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub date: Option<String>,
    pub year: Option<i32>,
    pub container_title: Option<String>,
    pub volume: Option<String>,
    pub issue: Option<String>,
    pub pages: Option<String>,
    pub publisher: Option<String>,
    pub isbn: Option<String>,
    pub issn: Option<String>,
    pub doi: Option<String>,
    pub arxiv_id: Option<String>,
    pub pmid: Option<String>,
    pub pdf_url: Option<String>,
    pub abstract_text: Option<String>,
    pub keywords: Vec<String>,
    pub url: Option<String>,
    pub item_type: Option<ItemType>,
}

impl CapturedMetadata {
    /// The strongest identifier the capture carries, for enrichment:
    /// DOI first (the published record), then arXiv, PMID, ISBN.
    #[must_use]
    pub fn identifier(&self) -> Option<Identifier> {
        if let Some(doi) = &self.doi {
            return Some(Identifier::Doi(doi.clone()));
        }
        if let Some(arxiv) = &self.arxiv_id {
            return Some(Identifier::Arxiv(arxiv.clone()));
        }
        if let Some(pmid) = &self.pmid {
            return Some(Identifier::Pmid(pmid.clone()));
        }
        self.isbn.clone().map(Identifier::Isbn)
    }

    /// True when the capture carried nothing usable at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

fn de_coins<'de, D>(de: D) -> Result<BTreeMap<String, Vec<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    let raw = BTreeMap::<String, OneOrMany>::deserialize(de)?;
    Ok(raw
        .into_iter()
        .map(|(k, v)| {
            let v = match v {
                OneOrMany::One(s) => vec![s],
                OneOrMany::Many(v) => v,
            };
            (k, v)
        })
        .collect())
}

fn clean(s: &Option<String>) -> Option<String> {
    s.as_deref()
        .map(|v| v.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|v| !v.is_empty())
}

fn clean_list(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in list {
        for part in entry.split([';', '\n']) {
            let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
            if !part.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&part)) {
                out.push(part);
            }
        }
    }
    out
}

/// First plausible 4-digit year in a date string (`2024-03-15`,
/// `15/03/2024`, `March 2024`, …).
#[must_use]
pub fn year_from_date(date: &str) -> Option<i32> {
    let bytes = date.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let window = &bytes[i..i + 4];
        let glued = (i > 0 && bytes[i - 1].is_ascii_digit())
            || bytes.get(i + 4).is_some_and(u8::is_ascii_digit);
        if !glued
            && window.iter().all(u8::is_ascii_digit)
            && let Ok(year) = std::str::from_utf8(window).unwrap_or("").parse::<i32>()
            && (1400..=2100).contains(&year)
        {
            return Some(year);
        }
        i += 1;
    }
    None
}

/// Split a display name into (given, family): "Family, Given" and
/// "Given Family" both occur in embedded metadata.
fn split_name(full: &str) -> (String, String) {
    let full = full.trim();
    if let Some((fam, giv)) = full.split_once(',') {
        return (giv.trim().to_owned(), fam.trim().to_owned());
    }
    match full.rsplit_once(' ') {
        Some((given, family)) => (given.trim().to_owned(), family.trim().to_owned()),
        None => (String::new(), full.to_owned()),
    }
}

// ------------------------------------------------------------ JSON-LD

/// The schema.org node worth reading: the first object (top level,
/// array element, or `@graph` member) whose `@type` is a bibliographic
/// kind, else the first object carrying a headline/name.
fn json_ld_node(value: &Value) -> Option<&Value> {
    const KINDS: [&str; 10] = [
        "ScholarlyArticle",
        "Article",
        "Book",
        "Chapter",
        "Thesis",
        "Report",
        "WebPage",
        "Periodical",
        "PublicationIssue",
        "PublicationVolume",
    ];
    fn objects<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
        match v {
            Value::Array(items) => items.iter().for_each(|i| objects(i, out)),
            Value::Object(_) => {
                out.push(v);
                if let Some(graph) = v.get("@graph") {
                    objects(graph, out);
                }
            }
            _ => {}
        }
    }
    let mut all = Vec::new();
    objects(value, &mut all);
    let type_of = |v: &Value| -> Vec<String> {
        match v.get("@type") {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        }
    };
    all.iter()
        .copied()
        .find(|v| type_of(v).iter().any(|t| KINDS.contains(&t.as_str())))
        .or_else(|| {
            all.into_iter()
                .find(|v| v.get("headline").is_some() || v.get("name").is_some())
        })
}

fn ld_str(node: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| match node.get(k) {
        Some(Value::String(s)) => clean(&Some(s.clone())),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Object(o)) => o
            .get("name")
            .and_then(Value::as_str)
            .and_then(|s| clean(&Some(s.to_owned()))),
        _ => None,
    })
}

fn ld_authors(node: &Value) -> Vec<String> {
    fn one(v: &Value) -> Option<String> {
        match v {
            Value::String(s) => clean(&Some(s.clone())),
            Value::Object(o) => {
                let given = o.get("givenName").and_then(Value::as_str).unwrap_or("");
                let family = o.get("familyName").and_then(Value::as_str).unwrap_or("");
                if !family.is_empty() {
                    return clean(&Some(format!("{family}, {given}")));
                }
                o.get("name")
                    .and_then(Value::as_str)
                    .and_then(|s| clean(&Some(s.to_owned())))
            }
            _ => None,
        }
    }
    match node.get("author").or_else(|| node.get("creator")) {
        Some(Value::Array(items)) => items.iter().filter_map(one).collect(),
        Some(other) => one(other).into_iter().collect(),
        None => Vec::new(),
    }
}

/// Identifiers hiding in a JSON-LD `identifier`/`doi`/`sameAs` value:
/// a bare string, a `{propertyID, value}` object, or an array of either.
fn ld_identifiers(node: &Value) -> Vec<String> {
    fn push(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Array(items) => items.iter().for_each(|i| push(i, out)),
            Value::Object(o) => {
                if let Some(value) = o.get("value").and_then(Value::as_str) {
                    let kind = o
                        .get("propertyID")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    out.push(if kind.is_empty() {
                        value.to_owned()
                    } else {
                        format!("{kind}:{value}")
                    });
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for key in ["doi", "identifier", "sameAs", "@id"] {
        if let Some(v) = node.get(key) {
            push(v, &mut out);
        }
    }
    out
}

fn ld_pdf_url(node: &Value) -> Option<String> {
    fn from_encoding(v: &Value) -> Option<String> {
        match v {
            Value::Array(items) => items.iter().find_map(from_encoding),
            Value::Object(o) => {
                let format = o
                    .get("encodingFormat")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let url = o.get("contentUrl").and_then(Value::as_str)?;
                (format.contains("pdf") || url.to_ascii_lowercase().contains(".pdf"))
                    .then(|| url.to_owned())
            }
            _ => None,
        }
    }
    node.get("encoding")
        .and_then(from_encoding)
        .or_else(|| node.get("associatedMedia").and_then(from_encoding))
}

fn ld_item_type(node: &Value) -> Option<ItemType> {
    let types: Vec<String> = match node.get("@type") {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    types.iter().find_map(|t| match t.as_str() {
        "ScholarlyArticle" | "Article" => Some(ItemType::JournalArticle),
        "Book" => Some(ItemType::Book),
        "Chapter" => Some(ItemType::BookSection),
        "Thesis" => Some(ItemType::Thesis),
        "Report" => Some(ItemType::Report),
        "WebPage" => Some(ItemType::WebPage),
        _ => None,
    })
}

// ------------------------------------------------------- normalisation

/// Scan free-form identifier strings (DC.identifier, JSON-LD
/// identifier, COinS `rft_id`) for a DOI / arXiv id / ISBN / PMID.
fn scan_identifiers(values: &[String], out: &mut CapturedMetadata) {
    for raw in values {
        let value = raw.trim();
        let lower = value.to_ascii_lowercase();
        if out.doi.is_none() {
            out.doi = normalize_doi(value)
                .or_else(|| lower.strip_prefix("urn:doi:").and_then(normalize_doi))
                .or_else(|| lower.strip_prefix("info:doi/").and_then(normalize_doi));
        }
        if out.arxiv_id.is_none()
            && (lower.contains("arxiv") || lower.starts_with("oai:arxiv.org:"))
        {
            let tail = value.rsplit([':', '/']).next().unwrap_or(value);
            out.arxiv_id = normalize_arxiv_id(value).or_else(|| normalize_arxiv_id(tail));
        }
        if out.isbn.is_none() {
            let candidate = lower
                .strip_prefix("urn:isbn:")
                .or_else(|| lower.strip_prefix("isbn:"))
                .unwrap_or(value);
            out.isbn = normalize_isbn(candidate);
        }
        if out.pmid.is_none() {
            let digits = lower
                .strip_prefix("pmid:")
                .or_else(|| lower.strip_prefix("pubmed:"))
                .map(str::trim);
            if let Some(digits) = digits
                && !digits.is_empty()
                && digits.chars().all(|c| c.is_ascii_digit())
            {
                out.pmid = Some(digits.to_owned());
            }
        }
    }
}

impl EmbeddedCapture {
    /// Map the grouped capture onto library fields. Priority per field:
    /// `citation_*` > JSON-LD > Dublin Core > COinS > OpenGraph.
    // Field-by-field priority chains read better than one giant
    // struct literal with the fallbacks interleaved.
    #[allow(clippy::field_reassign_with_default)]
    #[must_use]
    pub fn normalized(&self) -> CapturedMetadata {
        let c = &self.citation;
        let dc = &self.dublin_core;
        let og = &self.open_graph;
        let ld = self.json_ld.as_ref().and_then(json_ld_node);
        let coins = |key: &str| -> Option<String> {
            self.coins
                .get(key)
                .and_then(|v| v.first())
                .and_then(|s| clean(&Some(s.clone())))
        };
        let coins_list = |key: &str| -> Vec<String> {
            self.coins
                .get(key)
                .map(|v| clean_list(v))
                .unwrap_or_default()
        };

        let mut out = CapturedMetadata::default();
        out.title = clean(&c.title)
            .or_else(|| ld.and_then(|n| ld_str(n, &["headline", "name"])))
            .or_else(|| clean(&dc.title))
            .or_else(|| coins("rft.atitle"))
            .or_else(|| coins("rft.btitle"))
            .or_else(|| coins("rft.title"))
            .or_else(|| clean(&og.title));

        out.authors = clean_list(&c.authors);
        if out.authors.is_empty()
            && let Some(node) = ld
        {
            out.authors = ld_authors(node);
        }
        if out.authors.is_empty() {
            out.authors = clean_list(&dc.creator);
        }
        if out.authors.is_empty() {
            out.authors = coins_list("rft.au");
            if out.authors.is_empty()
                && let (Some(last), first) = (coins("rft.aulast"), coins("rft.aufirst"))
            {
                out.authors = vec![match first {
                    Some(first) => format!("{last}, {first}"),
                    None => last,
                }];
            }
        }
        if out.authors.is_empty() {
            out.authors = clean_list(&og.authors);
        }

        out.date = clean(&c.date)
            .or_else(|| ld.and_then(|n| ld_str(n, &["datePublished", "dateCreated"])))
            .or_else(|| clean(&dc.date))
            .or_else(|| coins("rft.date"))
            .or_else(|| clean(&og.published_time));
        out.year = out.date.as_deref().and_then(year_from_date);

        let ld_part = ld.and_then(|n| n.get("isPartOf"));
        out.container_title = clean(&c.journal_title)
            .or_else(|| clean(&c.conference_title))
            .or_else(|| ld_part.and_then(|p| ld_str(p, &["name"])))
            .or_else(|| clean(&dc.source))
            .or_else(|| coins("rft.jtitle"))
            .or_else(|| coins("rft.btitle"))
            .or_else(|| clean(&og.site_name));
        out.volume = clean(&c.volume)
            .or_else(|| ld.and_then(|n| ld_str(n, &["volumeNumber"])))
            .or_else(|| ld_part.and_then(|p| ld_str(p, &["volumeNumber"])))
            .or_else(|| coins("rft.volume"));
        out.issue = clean(&c.issue)
            .or_else(|| ld.and_then(|n| ld_str(n, &["issueNumber"])))
            .or_else(|| ld_part.and_then(|p| ld_str(p, &["issueNumber"])))
            .or_else(|| coins("rft.issue"));
        out.pages = match (clean(&c.firstpage), clean(&c.lastpage)) {
            (Some(first), Some(last)) if first != last => Some(format!("{first}-{last}")),
            (Some(first), _) => Some(first),
            (None, Some(last)) => Some(last),
            (None, None) => ld
                .and_then(|n| ld_str(n, &["pagination"]))
                .or_else(|| {
                    let start = ld.and_then(|n| ld_str(n, &["pageStart"]))?;
                    Some(match ld.and_then(|n| ld_str(n, &["pageEnd"])) {
                        Some(end) if end != start => format!("{start}-{end}"),
                        _ => start,
                    })
                })
                .or_else(|| match (coins("rft.spage"), coins("rft.epage")) {
                    (Some(first), Some(last)) if first != last => Some(format!("{first}-{last}")),
                    (Some(first), _) => Some(first),
                    _ => None,
                }),
        };
        out.publisher = clean(&c.publisher)
            .or_else(|| ld.and_then(|n| ld_str(n, &["publisher"])))
            .or_else(|| clean(&dc.publisher))
            .or_else(|| coins("rft.pub"));
        out.isbn = c
            .isbn
            .as_deref()
            .and_then(normalize_isbn)
            .or_else(|| {
                ld.and_then(|n| ld_str(n, &["isbn"]))
                    .as_deref()
                    .and_then(normalize_isbn)
            })
            .or_else(|| coins("rft.isbn").as_deref().and_then(normalize_isbn));
        out.issn = clean(&c.issn)
            .or_else(|| ld.and_then(|n| ld_str(n, &["issn"])))
            .or_else(|| ld_part.and_then(|p| ld_str(p, &["issn"])))
            .or_else(|| coins("rft.issn"));
        out.doi = c.doi.as_deref().and_then(normalize_doi);
        out.arxiv_id = c.arxiv_id.as_deref().and_then(normalize_arxiv_id);
        out.pmid = clean(&c.pmid).filter(|p| p.chars().all(|ch| ch.is_ascii_digit()));
        if let Some(node) = ld {
            scan_identifiers(&ld_identifiers(node), &mut out);
        }
        scan_identifiers(&dc.identifier, &mut out);
        if let Some(ids) = self.coins.get("rft_id") {
            scan_identifiers(ids, &mut out);
        }

        out.pdf_url = clean(&c.pdf_url).or_else(|| ld.and_then(ld_pdf_url));
        out.abstract_text = clean(&c.abstract_text)
            .or_else(|| ld.and_then(|n| ld_str(n, &["abstract", "description"])))
            .or_else(|| clean(&dc.description))
            .or_else(|| clean(&og.description));
        out.keywords = clean_list(&c.keywords);
        if out.keywords.is_empty()
            && let Some(node) = ld
        {
            out.keywords = match node.get("keywords") {
                Some(Value::Array(items)) => clean_list(
                    &items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect::<Vec<_>>(),
                ),
                Some(Value::String(s)) => clean_list(&[s.replace(',', ";")]),
                _ => Vec::new(),
            };
        }
        if out.keywords.is_empty() {
            out.keywords = clean_list(&dc.subject);
        }
        out.url = clean(&og.url).or_else(|| ld.and_then(|n| ld_str(n, &["url"])));

        out.item_type = if c.conference_title.is_some() {
            Some(ItemType::ConferencePaper)
        } else if c.journal_title.is_some() || out.pmid.is_some() {
            Some(ItemType::JournalArticle)
        } else if out.arxiv_id.is_some() {
            Some(ItemType::Preprint)
        } else {
            // An explicit source type beats the ISBN-implies-book
            // heuristic (journal articles carry ISBNs too).
            ld.and_then(ld_item_type)
                .or_else(|| {
                    clean(&dc.type_).and_then(|t| {
                        let t = t.to_ascii_lowercase();
                        if t.contains("article") {
                            Some(ItemType::JournalArticle)
                        } else if t.contains("book") {
                            Some(ItemType::Book)
                        } else if t.contains("thesis") || t.contains("dissertation") {
                            Some(ItemType::Thesis)
                        } else if t.contains("report") {
                            Some(ItemType::Report)
                        } else {
                            None
                        }
                    })
                })
                .or_else(|| out.isbn.as_ref().map(|_| ItemType::Book))
        };
        out
    }
}

/// Fill `item`'s missing fields from a capture. Submitted values already
/// on the item always win; keywords union into tags. `upgrade_type`
/// lets a bibliographic capture replace the default `WebPage` kind —
/// pass `false` when the user explicitly chose the type.
pub fn apply_captured(item: &mut Item, cap: &CapturedMetadata, upgrade_type: bool) {
    if item.creators.is_empty() && !cap.authors.is_empty() {
        item.creators = cap
            .authors
            .iter()
            .map(|name| {
                let (given_name, family_name) = split_name(name);
                Creator {
                    id: ulid::Ulid::new().to_string(),
                    given_name,
                    family_name,
                    role: "author".into(),
                }
            })
            .collect();
    }
    if item.date.is_none() {
        item.date = cap.date.clone();
    }
    if item.year.is_none() {
        item.year = cap.year;
    }
    if item.container_title.is_none() {
        item.container_title = cap.container_title.clone();
    }
    if item.volume.is_none() {
        item.volume = cap.volume.clone();
    }
    if item.issue.is_none() {
        item.issue = cap.issue.clone();
    }
    if item.pages.is_none() {
        item.pages = cap.pages.clone();
    }
    if item.publisher.is_none() {
        item.publisher = cap.publisher.clone();
    }
    if item.isbn.is_none() {
        item.isbn = cap.isbn.clone();
    }
    if item.issn.is_none() {
        item.issn = cap.issn.clone();
    }
    if item.doi.is_none() {
        item.doi = cap.doi.clone();
    }
    if item.arxiv_id.is_none() {
        item.arxiv_id = cap.arxiv_id.clone();
    }
    if item.pmid.is_none() {
        item.pmid = cap.pmid.clone();
    }
    if item.abstract_text.is_none() {
        item.abstract_text = cap.abstract_text.clone();
    }
    if item.url.is_none() {
        item.url = cap.url.clone();
    }
    for keyword in &cap.keywords {
        if !item.tags.iter().any(|t| t.eq_ignore_ascii_case(keyword)) {
            item.tags.push(keyword.clone());
        }
    }
    if upgrade_type
        && item.item_type == ItemType::WebPage
        && let Some(kind) = &cap.item_type
    {
        item.item_type = kind.clone();
    }
}

// ---------------------------------------------------------- site rules

/// Split a URL into (host, path) without a URL parser dependency:
/// scheme and authority are stripped, query/fragment dropped.
fn host_and_path(url: &str) -> Option<(String, String)> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url.trim());
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or(authority)
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let path = path.split(['?', '#']).next().unwrap_or(path).to_owned();
    (!host.is_empty()).then_some((host, path))
}

/// Hand-written site rules from public URL structure only:
///
/// - `arxiv.org/abs/<id>` and `arxiv.org/pdf/<id>[.pdf]` → arXiv id
///   (version suffix stripped, old-style ids included),
/// - `pubmed.ncbi.nlm.nih.gov/<pmid>/` → PMID,
/// - `doi.org/<doi>` / `dx.doi.org/<doi>` → DOI (percent-decoded).
///
/// Anything else is `None`; generic embedded metadata covers the rest.
#[must_use]
pub fn site_identifier(url: &str) -> Option<Identifier> {
    let (host, path) = host_and_path(url)?;
    match host.as_str() {
        "arxiv.org" | "www.arxiv.org" | "export.arxiv.org" => {
            let rest = path
                .strip_prefix("/abs/")
                .or_else(|| path.strip_prefix("/pdf/"))?;
            normalize_arxiv_id(rest.trim_end_matches('/')).map(Identifier::Arxiv)
        }
        "pubmed.ncbi.nlm.nih.gov" => {
            let pmid = path.trim_matches('/');
            (!pmid.is_empty() && pmid.chars().all(|c| c.is_ascii_digit()))
                .then(|| Identifier::Pmid(pmid.to_owned()))
        }
        "doi.org" | "dx.doi.org" | "www.doi.org" => {
            normalize_doi(path.trim_start_matches('/')).map(Identifier::Doi)
        }
        _ => None,
    }
}

/// The item kind a site rule implies, when the page itself says nothing.
#[must_use]
pub fn site_item_type(url: &str) -> Option<ItemType> {
    match site_identifier(url)? {
        Identifier::Arxiv(_) => Some(ItemType::Preprint),
        Identifier::Pmid(_) | Identifier::Doi(_) => Some(ItemType::JournalArticle),
        Identifier::Isbn(_) => Some(ItemType::Book),
    }
}

/// Resolve a possibly-relative captured URL (a `citation_pdf_url` is
/// often site-relative) against the page URL. Absolute URLs pass
/// through; anything unresolvable is returned unchanged so the
/// downloader's own validation decides.
#[must_use]
pub fn resolve_url(base: &str, maybe_relative: &str) -> String {
    let rel = maybe_relative.trim();
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_owned();
    }
    let Some((scheme, rest)) = base.split_once("://") else {
        return rel.to_owned();
    };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if let Some(path) = rel.strip_prefix("//") {
        return format!("{scheme}://{path}");
    }
    if rel.starts_with('/') {
        return format!("{scheme}://{authority}{rel}");
    }
    // Relative to the page's directory.
    let base_path = &rest[authority_end..];
    let dir = base_path
        .split(['?', '#'])
        .next()
        .unwrap_or(base_path)
        .rsplit_once('/')
        .map(|(d, _)| d)
        .unwrap_or("");
    format!("{scheme}://{authority}{dir}/{rel}")
}

// ------------------------------------------------------- HTML harvest

fn pct_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
                if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    out.push(hi * 16 + lo);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse a COinS OpenURL KEV string (`ctx_ver=Z39.88-2004&rft.atitle=…`).
#[must_use]
pub fn parse_coins(kev: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for pair in kev.split('&') {
        if let Some((key, value)) = pair.split_once('=') {
            let key = pct_decode(key).trim().to_ascii_lowercase();
            let value = pct_decode(value).trim().to_owned();
            if !key.is_empty() && !value.is_empty() {
                out.entry(key).or_default().push(value);
            }
        }
    }
    out
}

/// Harvest the generic capture from raw HTML: `citation_*`, Dublin
/// Core, OpenGraph/article meta tags, JSON-LD scripts, COinS spans,
/// the canonical link and the `<title>` fallback. `page_url` resolves
/// a relative `citation_pdf_url`. No site-specific selectors — the
/// same harvest the extension runs against the live DOM.
#[must_use]
pub fn extract_from_html(html: &str, page_url: Option<&str>) -> EmbeddedCapture {
    let doc = scraper::Html::parse_document(html);
    let mut cap = EmbeddedCapture::default();
    let Ok(meta_sel) = scraper::Selector::parse("meta") else {
        return cap;
    };
    for el in doc.select(&meta_sel) {
        let name = el
            .value()
            .attr("name")
            .or_else(|| el.value().attr("property"))
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let Some(content) = el
            .value()
            .attr("content")
            .map(str::trim)
            .filter(|c| !c.is_empty())
        else {
            continue;
        };
        let value = content.to_owned();
        match name.as_str() {
            "citation_title" => cap.citation.title.get_or_insert(value),
            "citation_author" => {
                cap.citation.authors.push(value);
                continue;
            }
            "citation_date" | "citation_publication_date" | "citation_online_date" => {
                cap.citation.date.get_or_insert(value)
            }
            "citation_journal_title" => cap.citation.journal_title.get_or_insert(value),
            "citation_conference_title" => cap.citation.conference_title.get_or_insert(value),
            "citation_volume" => cap.citation.volume.get_or_insert(value),
            "citation_issue" => cap.citation.issue.get_or_insert(value),
            "citation_firstpage" => cap.citation.firstpage.get_or_insert(value),
            "citation_lastpage" => cap.citation.lastpage.get_or_insert(value),
            "citation_publisher" => cap.citation.publisher.get_or_insert(value),
            "citation_isbn" => cap.citation.isbn.get_or_insert(value),
            "citation_issn" => cap.citation.issn.get_or_insert(value),
            "citation_doi" => cap.citation.doi.get_or_insert(value),
            "citation_arxiv_id" => cap.citation.arxiv_id.get_or_insert(value),
            "citation_pmid" => cap.citation.pmid.get_or_insert(value),
            "citation_pdf_url" => cap.citation.pdf_url.get_or_insert(value),
            "citation_abstract" => cap.citation.abstract_text.get_or_insert(value),
            "citation_keywords" => {
                cap.citation.keywords.push(value);
                continue;
            }
            "dc.title" | "dcterms.title" => cap.dublin_core.title.get_or_insert(value),
            "dc.creator" | "dcterms.creator" => {
                cap.dublin_core.creator.push(value);
                continue;
            }
            "dc.date" | "dcterms.date" | "dcterms.issued" => {
                cap.dublin_core.date.get_or_insert(value)
            }
            "dc.publisher" | "dcterms.publisher" => cap.dublin_core.publisher.get_or_insert(value),
            "dc.identifier" | "dcterms.identifier" => {
                cap.dublin_core.identifier.push(value);
                continue;
            }
            "dc.source" | "dcterms.source" | "dcterms.ispartof" => {
                cap.dublin_core.source.get_or_insert(value)
            }
            "dc.description" | "dcterms.description" | "dcterms.abstract" => {
                cap.dublin_core.description.get_or_insert(value)
            }
            "dc.subject" | "dcterms.subject" => {
                cap.dublin_core.subject.push(value);
                continue;
            }
            "dc.type" | "dcterms.type" => cap.dublin_core.type_.get_or_insert(value),
            "og:title" => cap.open_graph.title.get_or_insert(value),
            "og:description" | "description" => cap.open_graph.description.get_or_insert(value),
            "og:type" => cap.open_graph.type_.get_or_insert(value),
            "og:url" => cap.open_graph.url.get_or_insert(value),
            "og:site_name" => cap.open_graph.site_name.get_or_insert(value),
            "article:author" | "author" => {
                cap.open_graph.authors.push(value);
                continue;
            }
            "article:published_time" => cap.open_graph.published_time.get_or_insert(value),
            _ => continue,
        };
    }
    if cap.json_ld.is_none()
        && let Ok(sel) = scraper::Selector::parse(r#"script[type="application/ld+json"]"#)
    {
        for el in doc.select(&sel) {
            let text: String = el.text().collect();
            if let Ok(value) = serde_json::from_str::<Value>(text.trim())
                && json_ld_node(&value).is_some()
            {
                cap.json_ld = Some(value);
                break;
            }
        }
    }
    if cap.coins.is_empty()
        && let Ok(sel) = scraper::Selector::parse(".Z3988")
        && let Some(el) = doc.select(&sel).next()
        && let Some(title) = el.value().attr("title")
    {
        cap.coins = parse_coins(title);
    }
    if cap.open_graph.url.is_none()
        && let Ok(sel) = scraper::Selector::parse(r#"link[rel="canonical"]"#)
        && let Some(href) = doc
            .select(&sel)
            .next()
            .and_then(|el| el.value().attr("href"))
    {
        cap.open_graph.url = Some(href.to_owned());
    }
    if cap.open_graph.title.is_none()
        && let Ok(sel) = scraper::Selector::parse("title")
        && let Some(el) = doc.select(&sel).next()
    {
        let text: String = el.text().collect();
        cap.open_graph.title = clean(&Some(text));
    }
    if let (Some(base), Some(pdf)) = (page_url, cap.citation.pdf_url.clone()) {
        cap.citation.pdf_url = Some(resolve_url(base, &pdf));
    }
    cap
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000_000;

    #[test]
    fn full_citation_meta_fixture_maps_every_field() {
        let html = r#"<!doctype html><html><head>
          <title>Tab Title | Fake Journal</title>
          <meta name="citation_title" content="Deep Fake Widgets">
          <meta name="citation_author" content="Doe, Jane">
          <meta name="citation_author" content="John Roe">
          <meta name="citation_publication_date" content="2024/03/15">
          <meta name="citation_journal_title" content="Journal of Fake Widgets">
          <meta name="citation_volume" content="12">
          <meta name="citation_issue" content="3">
          <meta name="citation_firstpage" content="101">
          <meta name="citation_lastpage" content="120">
          <meta name="citation_publisher" content="Fake Press">
          <meta name="citation_isbn" content="978-0-13-468599-1">
          <meta name="citation_issn" content="1234-5678">
          <meta name="citation_doi" content="10.1000/fake.2024">
          <meta name="citation_pdf_url" content="/papers/fake.pdf">
          <meta name="citation_abstract" content="We study fake widgets.">
          <meta name="citation_keywords" content="widgets; fakes">
        </head><body></body></html>"#;
        let cap = extract_from_html(html, Some("https://journal.example/articles/1")).normalized();
        assert_eq!(cap.title.as_deref(), Some("Deep Fake Widgets"));
        assert_eq!(cap.authors, ["Doe, Jane", "John Roe"]);
        assert_eq!(cap.year, Some(2024));
        assert_eq!(
            cap.container_title.as_deref(),
            Some("Journal of Fake Widgets")
        );
        assert_eq!(cap.volume.as_deref(), Some("12"));
        assert_eq!(cap.issue.as_deref(), Some("3"));
        assert_eq!(cap.pages.as_deref(), Some("101-120"));
        assert_eq!(cap.publisher.as_deref(), Some("Fake Press"));
        assert_eq!(cap.isbn.as_deref(), Some("9780134685991"));
        assert_eq!(cap.issn.as_deref(), Some("1234-5678"));
        assert_eq!(cap.doi.as_deref(), Some("10.1000/fake.2024"));
        assert_eq!(
            cap.pdf_url.as_deref(),
            Some("https://journal.example/papers/fake.pdf"),
            "relative citation_pdf_url resolves against the page"
        );
        assert_eq!(cap.abstract_text.as_deref(), Some("We study fake widgets."));
        assert_eq!(cap.keywords, ["widgets", "fakes"]);
        assert_eq!(cap.item_type, Some(ItemType::JournalArticle));
        assert_eq!(
            cap.identifier(),
            Some(Identifier::Doi("10.1000/fake.2024".into()))
        );
    }

    #[test]
    fn json_ld_scholarly_article_fixture() {
        let html = r#"<html><head><title>x</title>
        <script type="application/ld+json">
        {"@context":"https://schema.org","@type":"ScholarlyArticle",
         "headline":"Linked Fake Data",
         "author":[{"@type":"Person","givenName":"Ada","familyName":"Lovelace"},
                   {"@type":"Person","name":"Alan Turing"}],
         "datePublished":"2023-11-02",
         "isPartOf":{"@type":"Periodical","name":"Fake Annals","volumeNumber":"7","issueNumber":"2","issn":"9999-8888"},
         "pageStart":"5","pageEnd":"19",
         "publisher":{"@type":"Organization","name":"Fake Society"},
         "identifier":{"@type":"PropertyValue","propertyID":"doi","value":"10.5555/linked"},
         "abstract":"About linked fakes.",
         "keywords":"linked data, fakes",
         "encoding":{"@type":"MediaObject","encodingFormat":"application/pdf","contentUrl":"https://example.org/linked.pdf"}}
        </script></head></html>"#;
        let cap = extract_from_html(html, None).normalized();
        assert_eq!(cap.title.as_deref(), Some("Linked Fake Data"));
        assert_eq!(cap.authors, ["Lovelace, Ada", "Alan Turing"]);
        assert_eq!(cap.year, Some(2023));
        assert_eq!(cap.container_title.as_deref(), Some("Fake Annals"));
        assert_eq!(cap.volume.as_deref(), Some("7"));
        assert_eq!(cap.issue.as_deref(), Some("2"));
        assert_eq!(cap.pages.as_deref(), Some("5-19"));
        assert_eq!(cap.publisher.as_deref(), Some("Fake Society"));
        assert_eq!(cap.issn.as_deref(), Some("9999-8888"));
        assert_eq!(cap.doi.as_deref(), Some("10.5555/linked"));
        assert_eq!(
            cap.pdf_url.as_deref(),
            Some("https://example.org/linked.pdf")
        );
        assert_eq!(cap.keywords, ["linked data", "fakes"]);
        assert_eq!(cap.item_type, Some(ItemType::JournalArticle));
    }

    #[test]
    fn dublin_core_fixture() {
        let html = r#"<html><head>
          <meta name="DC.title" content="Core Fake Studies">
          <meta name="DC.creator" content="Hopper, Grace">
          <meta name="DC.creator" content="Edsger Dijkstra">
          <meta name="DC.date" content="2022">
          <meta name="DC.publisher" content="Core Press">
          <meta name="DC.source" content="Fake Core Review">
          <meta name="DC.identifier" content="doi:10.7777/core">
          <meta name="DC.identifier" content="urn:isbn:9780134685991">
          <meta name="DC.description" content="Core abstract.">
          <meta name="DC.subject" content="compilers">
          <meta name="DC.type" content="journal article">
        </head></html>"#;
        let cap = extract_from_html(html, None).normalized();
        assert_eq!(cap.title.as_deref(), Some("Core Fake Studies"));
        assert_eq!(cap.authors, ["Hopper, Grace", "Edsger Dijkstra"]);
        assert_eq!(cap.year, Some(2022));
        assert_eq!(cap.container_title.as_deref(), Some("Fake Core Review"));
        assert_eq!(cap.doi.as_deref(), Some("10.7777/core"));
        assert_eq!(cap.isbn.as_deref(), Some("9780134685991"));
        assert_eq!(cap.keywords, ["compilers"]);
        assert_eq!(cap.item_type, Some(ItemType::JournalArticle));
    }

    #[test]
    fn sparse_open_graph_fixture() {
        let html = r#"<html><head><title>Fallback Tab Title</title>
          <meta property="og:title" content="A Fake Blog Post">
          <meta property="og:description" content="Just a post.">
          <meta property="og:type" content="article">
          <meta property="og:url" content="https://blog.example/post">
          <meta property="og:site_name" content="Fake Blog">
          <meta property="article:published_time" content="2025-01-20T10:00:00Z">
        </head></html>"#;
        let cap = extract_from_html(html, None).normalized();
        assert_eq!(cap.title.as_deref(), Some("A Fake Blog Post"));
        assert_eq!(cap.abstract_text.as_deref(), Some("Just a post."));
        assert_eq!(cap.year, Some(2025));
        assert_eq!(cap.url.as_deref(), Some("https://blog.example/post"));
        assert!(cap.authors.is_empty());
        assert_eq!(cap.item_type, None, "og article is not a journal article");
        assert_eq!(cap.identifier(), None);
    }

    #[test]
    fn coins_fixture() {
        let html = r#"<html><head><title>x</title></head><body>
          <span class="Z3988" title="ctx_ver=Z39.88-2004&amp;rft_val_fmt=info%3Aofi%2Ffmt%3Akev%3Amtx%3Ajournal&amp;rft.atitle=Coins+Fake+Paper&amp;rft.jtitle=Fake+Coins+Journal&amp;rft.au=Doe%2C+Jane&amp;rft.au=Roe%2C+John&amp;rft.date=2021&amp;rft.volume=4&amp;rft.spage=1&amp;rft.epage=9&amp;rft_id=info%3Adoi%2F10.2222%2Fcoins"></span>
        </body></html>"#;
        let cap = extract_from_html(html, None).normalized();
        assert_eq!(cap.title.as_deref(), Some("Coins Fake Paper"));
        assert_eq!(cap.authors, ["Doe, Jane", "Roe, John"]);
        assert_eq!(cap.container_title.as_deref(), Some("Fake Coins Journal"));
        assert_eq!(cap.year, Some(2021));
        assert_eq!(cap.pages.as_deref(), Some("1-9"));
        assert_eq!(cap.doi.as_deref(), Some("10.2222/coins"));
    }

    #[test]
    fn site_rules_from_url_structure() {
        assert_eq!(
            site_identifier("https://arxiv.org/abs/2101.00001v3"),
            Some(Identifier::Arxiv("2101.00001".into()))
        );
        assert_eq!(
            site_identifier("https://arxiv.org/pdf/hep-th/9901001.pdf"),
            Some(Identifier::Arxiv("hep-th/9901001".into()))
        );
        assert_eq!(
            site_identifier("https://pubmed.ncbi.nlm.nih.gov/12345678/"),
            Some(Identifier::Pmid("12345678".into()))
        );
        assert_eq!(
            site_identifier("https://pubmed.ncbi.nlm.nih.gov/12345678/?format=pubmed"),
            Some(Identifier::Pmid("12345678".into()))
        );
        assert_eq!(
            site_identifier("https://doi.org/10.1000/xyz"),
            Some(Identifier::Doi("10.1000/xyz".into()))
        );
        assert_eq!(
            site_identifier("https://dx.doi.org/10.1000%2Fxyz"),
            Some(Identifier::Doi("10.1000/xyz".into()))
        );
        assert_eq!(site_identifier("https://example.com/abs/2101.00001"), None);
        assert_eq!(
            site_identifier("https://pubmed.ncbi.nlm.nih.gov/about/"),
            None
        );
        assert_eq!(
            site_item_type("https://arxiv.org/abs/2101.00001"),
            Some(ItemType::Preprint)
        );
        assert_eq!(
            site_item_type("https://pubmed.ncbi.nlm.nih.gov/12345678/"),
            Some(ItemType::JournalArticle)
        );
    }

    #[test]
    fn arxiv_and_pubmed_page_fixtures() {
        // arXiv abs pages carry citation_* tags; the URL rule agrees.
        let arxiv_html = r#"<html><head>
          <meta name="citation_title" content="Quantum Fake Widgets">
          <meta name="citation_author" content="Curie, Marie">
          <meta name="citation_arxiv_id" content="2101.00001">
          <meta name="citation_pdf_url" content="https://arxiv.org/pdf/2101.00001">
        </head></html>"#;
        let cap =
            extract_from_html(arxiv_html, Some("https://arxiv.org/abs/2101.00001")).normalized();
        assert_eq!(cap.arxiv_id.as_deref(), Some("2101.00001"));
        assert_eq!(cap.item_type, Some(ItemType::Preprint));
        assert_eq!(
            site_identifier("https://arxiv.org/abs/2101.00001"),
            cap.identifier()
        );

        let pubmed_html = r#"<html><head>
          <meta name="citation_title" content="Clinical Fake Trial">
          <meta name="citation_author" content="Smith, Ann">
          <meta name="citation_pmid" content="12345678">
          <meta name="citation_doi" content="10.3333/clinical">
          <meta name="citation_journal_title" content="Fake Medicine">
        </head></html>"#;
        let cap = extract_from_html(
            pubmed_html,
            Some("https://pubmed.ncbi.nlm.nih.gov/12345678/"),
        )
        .normalized();
        assert_eq!(cap.pmid.as_deref(), Some("12345678"));
        assert_eq!(cap.doi.as_deref(), Some("10.3333/clinical"));
        assert_eq!(cap.item_type, Some(ItemType::JournalArticle));
    }

    #[test]
    fn apply_fills_only_missing_and_unions_keywords() {
        let mut item = Item::new(ItemType::WebPage, "Submitted Title", NOW).unwrap();
        item.year = Some(1999);
        item.tags = vec!["mine".into()];
        let cap = CapturedMetadata {
            authors: vec!["Doe, Jane".into(), "John Roe".into()],
            year: Some(2024),
            container_title: Some("Fake Journal".into()),
            keywords: vec!["Mine".into(), "widgets".into()],
            item_type: Some(ItemType::JournalArticle),
            ..Default::default()
        };
        apply_captured(&mut item, &cap, true);
        assert_eq!(item.title, "Submitted Title");
        assert_eq!(item.year, Some(1999), "submitted year wins");
        assert_eq!(item.creators.len(), 2);
        assert_eq!(item.creators[0].family_name, "Doe");
        assert_eq!(item.creators[1].given_name, "John");
        assert_eq!(item.tags, ["mine", "widgets"]);
        assert_eq!(item.item_type, ItemType::JournalArticle);

        // An explicit user-chosen type is not upgraded.
        let mut item = Item::new(ItemType::WebPage, "T", NOW).unwrap();
        apply_captured(&mut item, &cap, false);
        assert_eq!(item.item_type, ItemType::WebPage);
    }

    #[test]
    fn capture_wire_shape_round_trips() {
        // The exact shape the extension posts.
        let wire = serde_json::json!({
            "citation": {"title": "Wire Paper", "authors": ["Doe, Jane"],
                         "pdf_url": "https://example.org/w.pdf"},
            "dublin_core": {"identifier": ["pmid:87654321"]},
            "json_ld": {"@type": "ScholarlyArticle", "headline": "Wire Paper"},
            "open_graph": {"title": "Wire Paper", "type": "article"},
            "coins": {"rft.atitle": "Wire Paper"}
        });
        let cap: EmbeddedCapture = serde_json::from_value(wire).unwrap();
        let norm = cap.normalized();
        assert_eq!(norm.title.as_deref(), Some("Wire Paper"));
        assert_eq!(norm.pmid.as_deref(), Some("87654321"));
        assert_eq!(norm.pdf_url.as_deref(), Some("https://example.org/w.pdf"));
    }
}
