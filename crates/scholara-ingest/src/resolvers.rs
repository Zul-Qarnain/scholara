//! Tier-1 native metadata resolvers (Spec 05): CrossRef, arXiv, OpenAlex.
//!
//! Pure JSON/XML over `reqwest`. `base` params make tests hermetic: point at
//! `https://api.crossref.org`, `https://export.arxiv.org/api`,
//! `https://api.openalex.org` in prod, at a mock server in tests.
//!
//! Capture-path enrichment lives here too: [`extract_identifier`] finds a
//! DOI / arXiv id in a URL or free text (manual scanning, no regex), and
//! [`MetadataEnricher`] resolves it and fills only the fields a submitted
//! item is missing. Resolution failure never mutates the item, so a save
//! that worked offline keeps working offline.

use super::IngestError;
use scholara_models::{Creator, Item, ItemType, RetractionNotice};
use serde_json::Value;

fn creator_id() -> String {
    ulid::Ulid::new().to_string()
}

/// Split a display name into (given, family). Handles "Family, Given" and
/// "Given Family"; single tokens become the family name.
fn split_name(full: &str) -> (String, String) {
    let full = full.trim();
    if let Some((fam, giv)) = full.split_once(',') {
        return (giv.trim().to_owned(), fam.trim().to_owned());
    }
    let mut parts = full.rsplitn(2, ' ');
    let family = parts.next().unwrap_or("").to_owned();
    let given = parts.next().unwrap_or("").to_owned();
    (given, family)
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Percent-encode the characters that would break a URL path/query.
/// `/` stays raw in DOI paths (CrossRef routes on it); everything else
/// outside the unreserved set is encoded byte-wise.
fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Strip markup (CrossRef abstracts arrive as JATS XML) down to plain text.
fn strip_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    collapse_ws(&out)
}

fn non_empty(s: String) -> Option<String> {
    let s = s.trim().to_owned();
    (!s.is_empty()).then_some(s)
}

async fn get_json(client: &reqwest::Client, url: &str) -> Result<Value, IngestError> {
    Ok(client
        .get(url)
        .header(
            "User-Agent",
            "scholara/0.1 (+https://github.com/Zul-Qarnain/scholara)",
        )
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

fn crossref_type(t: &str) -> ItemType {
    match t {
        "journal-article" => ItemType::JournalArticle,
        "proceedings-article" => ItemType::ConferencePaper,
        "book" => ItemType::Book,
        "book-section" | "book-chapter" => ItemType::BookSection,
        "posted-content" => ItemType::Preprint,
        "report" | "report-series" => ItemType::Report,
        "dissertation" => ItemType::Thesis,
        other => ItemType::Other(format!("crossref:{other}")),
    }
}

fn crossref_year(m: &Value) -> Option<i32> {
    for key in [
        "published",
        "published-print",
        "published-online",
        "created",
    ] {
        if let Some(y) = m[key]["date-parts"]
            .as_array()
            .and_then(|d| d.first())
            .and_then(|d| d.as_array())
            .and_then(|d| d.first())
            .and_then(Value::as_i64)
        {
            return Some(y as i32);
        }
    }
    None
}

/// Resolve a DOI through CrossRef into a normalized `Item`.
pub async fn resolve_crossref(
    client: &reqwest::Client,
    base: &str,
    doi: &str,
    now_ms: i64,
) -> Result<Item, IngestError> {
    let url = format!("{}/works/{}", base.trim_end_matches('/'), pct_encode(doi));
    let v: Value = client
        .get(&url)
        .header(
            "User-Agent",
            "scholara/0.1 (+https://github.com/Zul-Qarnain/scholara)",
        )
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let m = &v["message"];
    let title = m["title"]
        .as_array()
        .and_then(|t| t.first())
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if title.is_empty() {
        return Err(IngestError::Unsupported("crossref: missing title".into()));
    }
    let mut item = Item::new(
        crossref_type(m["type"].as_str().unwrap_or("")),
        title,
        now_ms,
    )
    .map_err(|e| IngestError::Unsupported(e.to_string()))?;
    if let Some(authors) = m["author"].as_array() {
        for a in authors {
            let (given, family) = match (
                a.get("given").and_then(Value::as_str),
                a.get("family").and_then(Value::as_str),
            ) {
                (Some(g), Some(f)) => (g.to_owned(), f.to_owned()),
                _ => split_name(a.get("name").and_then(Value::as_str).unwrap_or("")),
            };
            if given.is_empty() && family.is_empty() {
                continue;
            }
            item.creators.push(Creator {
                id: creator_id(),
                given_name: given,
                family_name: family,
                role: "author".into(),
            });
        }
    }
    item.year = crossref_year(m);
    item.container_title = m["container-title"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(str::to_owned)
        .and_then(non_empty);
    item.volume = m["volume"].as_str().map(str::to_owned).and_then(non_empty);
    item.issue = m["issue"].as_str().map(str::to_owned).and_then(non_empty);
    item.pages = m["page"].as_str().map(str::to_owned).and_then(non_empty);
    item.publisher = m["publisher"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.isbn = m["ISBN"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .and_then(normalize_isbn);
    item.issn = m["ISSN"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(str::to_owned)
        .and_then(non_empty);
    item.edition = m["edition-number"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.doi = m["DOI"].as_str().map(str::to_owned);
    item.url = m["URL"].as_str().map(str::to_owned);
    item.abstract_text = m["abstract"].as_str().map(strip_markup).and_then(non_empty);
    Ok(item)
}

/// Resolve an arXiv id (e.g. `2101.00001`) into a Preprint `Item`.
pub async fn resolve_arxiv(
    client: &reqwest::Client,
    base: &str,
    arxiv_id: &str,
    now_ms: i64,
) -> Result<Item, IngestError> {
    let url = format!(
        "{}/query?id_list={}",
        base.trim_end_matches('/'),
        pct_encode(arxiv_id)
    );
    let xml = client
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    parse_arxiv_entry(&xml, now_ms)
}

fn sel(s: &str) -> Result<scraper::Selector, IngestError> {
    scraper::Selector::parse(s)
        .map_err(|e| IngestError::Unsupported(format!("selector {s}: {e:?}")))
}

fn parse_arxiv_entry(xml: &str, now_ms: i64) -> Result<Item, IngestError> {
    let doc = scraper::Html::parse_document(xml);
    let entry = doc
        .select(&sel("entry")?)
        .next()
        .ok_or_else(|| IngestError::Unsupported("arxiv: no entry".into()))?;
    let one = |tag: &str| -> Result<String, IngestError> {
        Ok(entry
            .select(&sel(tag)?)
            .next()
            .map(|e| collapse_ws(&e.text().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default())
    };
    let title = one("title")?;
    if title.is_empty() {
        return Err(IngestError::Unsupported("arxiv: missing title".into()));
    }
    let mut item = Item::new(ItemType::Preprint, title, now_ms)
        .map_err(|e| IngestError::Unsupported(e.to_string()))?;
    for a in entry.select(&sel("author")?) {
        let name = a
            .select(&sel("name")?)
            .next()
            .map(|n| collapse_ws(&n.text().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default();
        let (given, family) = split_name(&name);
        if given.is_empty() && family.is_empty() {
            continue;
        }
        item.creators.push(Creator {
            id: creator_id(),
            given_name: given,
            family_name: family,
            role: "author".into(),
        });
    }
    let abs = one("id")?;
    if !abs.is_empty() {
        item.arxiv_id = normalize_arxiv_id(&abs);
        item.url = Some(abs);
    }
    // `<arxiv:journal_ref>` arrives as a plain `journal_ref` tag.
    item.container_title = non_empty(one("journal_ref")?);
    let published = one("published")?;
    item.year = published.get(..4).and_then(|s| s.parse().ok());
    if published.len() >= 10 {
        item.date = Some(published[..10].to_owned());
    }
    item.abstract_text = non_empty(one("summary")?);
    // `<arxiv:doi>` shows up as a plain `doi` tag once the XML is parsed
    // as HTML; only present when the authors registered one.
    item.doi = non_empty(one("doi")?);
    Ok(item)
}

fn openalex_type(t: &str) -> ItemType {
    match t {
        "article" | "review" | "editorial" | "letter" => ItemType::JournalArticle,
        "preprint" => ItemType::Preprint,
        "dataset" => ItemType::Other("dataset".into()),
        "book" => ItemType::Book,
        "dissertation" => ItemType::Thesis,
        "report" => ItemType::Report,
        "proceedings-article" => ItemType::ConferencePaper,
        other => ItemType::Other(format!("openalex:{other}")),
    }
}

/// Resolve a DOI or OpenAlex id (`W…`) into a normalized `Item`.
pub async fn resolve_openalex(
    client: &reqwest::Client,
    base: &str,
    id: &str,
    now_ms: i64,
) -> Result<Item, IngestError> {
    let url = format!("{}/works/{id}", base.trim_end_matches('/'));
    let w: Value = client
        .get(&url)
        .header(
            "User-Agent",
            "scholara/0.1 (+https://github.com/Zul-Qarnain/scholara)",
        )
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let title = w["title"].as_str().unwrap_or("").trim();
    if title.is_empty() {
        return Err(IngestError::Unsupported("openalex: missing title".into()));
    }
    let mut item = Item::new(
        openalex_type(w["type"].as_str().unwrap_or("")),
        title,
        now_ms,
    )
    .map_err(|e| IngestError::Unsupported(e.to_string()))?;
    if let Some(authorships) = w["authorships"].as_array() {
        for a in authorships {
            let name = a["author"]["display_name"].as_str().unwrap_or("");
            let (given, family) = split_name(name);
            if given.is_empty() && family.is_empty() {
                continue;
            }
            item.creators.push(Creator {
                id: creator_id(),
                given_name: given,
                family_name: family,
                role: "author".into(),
            });
        }
    }
    item.year = w["publication_year"].as_i64().map(|y| y as i32);
    item.container_title = w["primary_location"]["source"]["display_name"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.volume = w["biblio"]["volume"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.issue = w["biblio"]["issue"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.pages = match (
        w["biblio"]["first_page"].as_str(),
        w["biblio"]["last_page"].as_str(),
    ) {
        (Some(first), Some(last)) if first != last => Some(format!("{first}-{last}")),
        (Some(first), _) => non_empty(first.to_owned()),
        _ => None,
    };
    item.pmid = w["ids"]["pmid"]
        .as_str()
        .and_then(|u| u.rsplit('/').next())
        .filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_owned);
    item.doi = w["doi"]
        .as_str()
        .and_then(normalize_doi)
        .or_else(|| w["doi"].as_str().map(str::to_owned));
    item.url = w["primary_location"]["landing_page_url"]
        .as_str()
        .or_else(|| w["id"].as_str())
        .map(str::to_owned);
    item.abstract_text = openalex_abstract(&w["abstract_inverted_index"]);
    Ok(item)
}

/// Rebuild an abstract from OpenAlex's `{word: [positions]}` index.
fn openalex_abstract(index: &Value) -> Option<String> {
    let map = index.as_object()?;
    let mut words: Vec<(usize, &str)> = Vec::new();
    for (word, positions) in map {
        if let Some(positions) = positions.as_array() {
            for p in positions {
                if let Some(p) = p.as_u64() {
                    words.push((p as usize, word));
                }
            }
        }
    }
    words.sort_unstable();
    non_empty(
        words
            .into_iter()
            .map(|(_, w)| w)
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// A resolvable paper identifier found in a capture payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identifier {
    /// Bare DOI, e.g. `10.1000/xyz` (no `doi.org/` prefix).
    Doi(String),
    /// arXiv id without version, e.g. `2101.00001` or `hep-th/9901001`.
    Arxiv(String),
    /// Normalised ISBN-13, digits only.
    Isbn(String),
    /// PubMed id, digits only.
    Pmid(String),
}

impl Identifier {
    /// The DOI, when this identifier is one.
    #[must_use]
    pub fn doi(&self) -> Option<&str> {
        match self {
            Self::Doi(d) => Some(d),
            _ => None,
        }
    }

    /// Short human label for status messages, e.g. `DOI 10.1000/xyz`.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Doi(d) => format!("DOI {d}"),
            Self::Arxiv(a) => format!("arXiv:{a}"),
            Self::Isbn(i) => format!("ISBN {i}"),
            Self::Pmid(p) => format!("PMID {p}"),
        }
    }
}

/// Trim sentence punctuation that clings to an identifier in prose/URLs.
/// A trailing `)` is only dropped when unbalanced, so DOIs that genuinely
/// end in `)` survive.
fn trim_trailing(mut s: &str) -> &str {
    loop {
        let Some(last) = s.chars().last() else {
            return s;
        };
        let drop = match last {
            '.' | ',' | ';' | ':' | ']' | '}' | '>' => true,
            ')' => s.matches(')').count() > s.matches('(').count(),
            _ => false,
        };
        if !drop {
            return s;
        }
        s = &s[..s.len() - last.len_utf8()];
    }
}

/// Validate a DOI starting at byte 0 of `s`; return it with any trailing
/// prose punctuation removed. Shape: `10.` + 4–9 digit registrant + `/` +
/// non-empty suffix free of whitespace and angle/quote delimiters.
fn doi_at(s: &str) -> Option<String> {
    let rest = s.strip_prefix("10.")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(4..=9).contains(&digits) || rest.as_bytes().get(digits) != Some(&b'/') {
        return None;
    }
    let suffix = &rest[digits + 1..];
    let end = suffix
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
        .unwrap_or(suffix.len());
    let doi = trim_trailing(&s[..3 + digits + 1 + end]);
    // Suffix must still be non-empty after punctuation trimming.
    (doi.len() > 3 + digits + 1).then(|| doi.to_owned())
}

/// Percent-decode `%XX` sequences (doi.org links sometimes encode the
/// suffix). Invalid sequences pass through unchanged.
fn pct_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(hi * 16 + lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Normalize an explicit DOI field: accepts a bare DOI, a `doi:` prefix,
/// or a doi.org / dx.doi.org URL. `None` when it is not DOI-shaped.
#[must_use]
pub fn normalize_doi(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    let lower = s.to_ascii_lowercase();
    for prefix in [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi.org/",
        "doi:",
    ] {
        if lower.starts_with(prefix) {
            s = s[prefix.len()..].trim_start();
            break;
        }
    }
    // A query/fragment on a doi.org link is not part of the DOI.
    let s = s.split(['?', '#']).next().unwrap_or(s);
    doi_at(&pct_decode(s))
}

/// Validate an arXiv id at byte 0 of `s` (new `YYMM.NNNN[N]` style with a
/// plausible month, or old `archive[.XX]/YYMMNNN` style), stripping any
/// `vN` version suffix. Returns the id and its byte length in `s`.
fn arxiv_at(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let digits = |from: usize, n: usize| {
        bytes
            .get(from..from + n)
            .is_some_and(|w| w.iter().all(u8::is_ascii_digit))
    };
    // New style: 4 digits, '.', 4–5 digits.
    if digits(0, 4) && bytes.get(4) == Some(&b'.') {
        let month: u32 = s.get(2..4)?.parse().ok()?;
        let tail = s[5..].bytes().take_while(u8::is_ascii_digit).count();
        if (1..=12).contains(&month) && (4..=5).contains(&tail) {
            return Some(s[..5 + tail].to_owned());
        }
        return None;
    }
    // Old style: archive name, optional `.XX` subject class, '/', 7 digits.
    let slash = s.find('/')?;
    let (archive, rest) = s.split_at(slash);
    let archive_ok = !archive.is_empty()
        && archive
            .chars()
            .all(|c| c.is_ascii_alphabetic() || matches!(c, '-' | '.'));
    let num = &rest[1..];
    let tail = num.bytes().take_while(u8::is_ascii_digit).count();
    if archive_ok && tail == 7 {
        return Some(format!("{archive}/{}", &num[..7]));
    }
    None
}

/// Normalize an explicit arXiv id field: accepts a bare id, an `arxiv:`
/// prefix, or an arxiv.org abs/pdf URL. `None` when not id-shaped.
#[must_use]
pub fn normalize_arxiv_id(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    let lower = s.to_ascii_lowercase();
    for prefix in [
        "https://arxiv.org/abs/",
        "http://arxiv.org/abs/",
        "https://arxiv.org/pdf/",
        "http://arxiv.org/pdf/",
        "arxiv.org/abs/",
        "arxiv.org/pdf/",
        "arxiv:",
    ] {
        if lower.starts_with(prefix) {
            s = s[prefix.len()..].trim_start();
            break;
        }
    }
    let s = s.split(['?', '#']).next().unwrap_or(s);
    let s = s.strip_suffix(".pdf").unwrap_or(s);
    arxiv_at(s)
}

/// Find the first DOI or arXiv identifier in a URL or free text: doi.org
/// links, `doi:` prefixes, bare DOIs, arxiv.org abs/pdf links, and
/// `arxiv:` prefixes. A bare new-style arXiv id in prose is deliberately
/// NOT matched — `1706.03762` alone is indistinguishable from a number;
/// it must arrive via an explicit field or an arxiv.org URL.
#[must_use]
pub fn extract_identifier(text: &str) -> Option<Identifier> {
    let lower = text.to_ascii_lowercase();
    let mut candidates: Vec<(usize, Identifier)> = Vec::new();

    for marker in ["doi.org/", "dx.doi.org/"] {
        if let Some(at) = lower.find(marker) {
            let rest = &text[at + marker.len()..];
            let rest = rest.split(['?', '#']).next().unwrap_or(rest);
            if let Some(doi) = doi_at(&pct_decode(rest)) {
                candidates.push((at, Identifier::Doi(doi)));
            }
        }
    }
    for marker in ["arxiv.org/abs/", "arxiv.org/pdf/"] {
        if let Some(at) = lower.find(marker)
            && let Some(id) = normalize_arxiv_id(&text[at..])
        {
            candidates.push((at, Identifier::Arxiv(id)));
        }
    }
    if let Some(at) = lower.find("doi:") {
        let rest = text[at + 4..].trim_start();
        if let Some(doi) = doi_at(rest) {
            candidates.push((at, Identifier::Doi(doi)));
        }
    }
    if let Some(at) = lower.find("arxiv:")
        && let Some(id) = arxiv_at(text[at + 6..].trim_start())
    {
        candidates.push((at, Identifier::Arxiv(id)));
    }
    // Bare DOI: scan for `10.` not glued to a longer number.
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(rel) = text[from..].find("10.") {
        let at = from + rel;
        let glued = at > 0 && (bytes[at - 1].is_ascii_digit() || bytes[at - 1] == b'.');
        if !glued && let Some(doi) = doi_at(&text[at..]) {
            candidates.push((at, Identifier::Doi(doi)));
            break;
        }
        from = at + 3;
    }

    candidates
        .into_iter()
        .min_by_key(|(at, _)| *at)
        .map(|(_, id)| id)
}

/// Resolver endpoints. Production defaults; tests point these at a mock.
#[derive(Debug, Clone)]
pub struct ResolverBases {
    /// CrossRef API base, e.g. `https://api.crossref.org`.
    pub crossref: String,
    /// arXiv API base, e.g. `https://export.arxiv.org/api`.
    pub arxiv: String,
    /// OpenAlex API base, e.g. `https://api.openalex.org`.
    pub openalex: String,
    /// Open Library base, e.g. `https://openlibrary.org`.
    pub open_library: String,
    /// Google Books API base, e.g. `https://www.googleapis.com/books/v1`.
    pub google_books: String,
    /// NCBI E-utilities base, e.g. `https://eutils.ncbi.nlm.nih.gov/entrez/eutils`.
    pub pubmed: String,
    /// Unpaywall API base, e.g. `https://api.unpaywall.org/v2`.
    pub unpaywall: String,
    /// arXiv PDF base, e.g. `https://arxiv.org/pdf`.
    pub arxiv_pdf: String,
}

impl Default for ResolverBases {
    fn default() -> Self {
        Self {
            crossref: "https://api.crossref.org".into(),
            arxiv: "https://export.arxiv.org/api".into(),
            openalex: "https://api.openalex.org".into(),
            open_library: "https://openlibrary.org".into(),
            google_books: "https://www.googleapis.com/books/v1".into(),
            pubmed: "https://eutils.ncbi.nlm.nih.gov/entrez/eutils".into(),
            unpaywall: "https://api.unpaywall.org/v2".into(),
            arxiv_pdf: "https://arxiv.org/pdf".into(),
        }
    }
}

/// Resolves capture identifiers into metadata and merges them into a
/// submitted item, filling only what is missing. Any resolver failure
/// (offline, 404, timeout) leaves the item exactly as submitted.
#[derive(Clone)]
pub struct MetadataEnricher {
    client: reqwest::Client,
    bases: ResolverBases,
}

impl MetadataEnricher {
    /// Enricher over `bases` with a short timeout, so a dead network
    /// delays a save by seconds at most, never hangs it.
    #[must_use]
    pub fn new(bases: ResolverBases) -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(6))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { client, bases }
    }

    /// Enricher with a caller-built client (tests, shared pools).
    #[must_use]
    pub fn with_client(client: reqwest::Client, bases: ResolverBases) -> Self {
        Self { client, bases }
    }

    /// Resolve an identifier to a full item; `None` on any failure.
    pub async fn resolve(&self, id: &Identifier, now_ms: i64) -> Option<Item> {
        match id {
            Identifier::Doi(doi) => {
                resolve_crossref(&self.client, &self.bases.crossref, doi, now_ms)
                    .await
                    .ok()
            }
            Identifier::Arxiv(arxiv_id) => {
                resolve_arxiv(&self.client, &self.bases.arxiv, arxiv_id, now_ms)
                    .await
                    .ok()
            }
            Identifier::Isbn(isbn) => resolve_isbn(&self.client, &self.bases, isbn, now_ms)
                .await
                .ok(),
            Identifier::Pmid(pmid) => {
                resolve_pubmed(&self.client, &self.bases.pubmed, pmid, now_ms)
                    .await
                    .ok()
            }
        }
    }

    /// Resolve with the failure reason preserved (magic-wand add must
    /// tell the user *why* nothing was added, and add nothing on error).
    pub async fn resolve_strict(&self, id: &Identifier, now_ms: i64) -> Result<Item, IngestError> {
        match id {
            Identifier::Doi(doi) => {
                match resolve_crossref(&self.client, &self.bases.crossref, doi, now_ms).await {
                    Ok(item) => Ok(item),
                    Err(first) => resolve_openalex(
                        &self.client,
                        &self.bases.openalex,
                        &format!("doi:{doi}"),
                        now_ms,
                    )
                    .await
                    .map_err(|_| first),
                }
            }
            Identifier::Arxiv(arxiv_id) => {
                resolve_arxiv(&self.client, &self.bases.arxiv, arxiv_id, now_ms).await
            }
            Identifier::Isbn(isbn) => resolve_isbn(&self.client, &self.bases, isbn, now_ms).await,
            Identifier::Pmid(pmid) => {
                resolve_pubmed(&self.client, &self.bases.pubmed, pmid, now_ms).await
            }
        }
    }

    /// The legal open-access PDF for an identifier/item, when one is
    /// known. Never a paywall bypass: arXiv's own PDF, Unpaywall's
    /// `best_oa_location`, or OpenAlex's OA location only.
    pub async fn find_oa_pdf(&self, id: &Identifier, item: &Item) -> Option<PdfCandidate> {
        find_oa_pdf(&self.client, &self.bases, id, item).await
    }

    /// CrossRef update notices for a DOI (`message.updated-by`).
    pub async fn retraction_notices(
        &self,
        doi: &str,
    ) -> Result<Vec<RetractionNotice>, IngestError> {
        fetch_crossref_updates(&self.client, &self.bases.crossref, doi).await
    }

    /// Download and validate a PDF (magic bytes + size cap). Downloads
    /// get a longer leash than metadata lookups: the 6 s enrichment
    /// client would abort most real PDFs mid-transfer.
    pub async fn download_pdf(&self, url: &str) -> Result<Vec<u8>, IngestError> {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| self.client.clone());
        download_pdf(&client, url, MAX_PDF_BYTES).await
    }

    /// Fill `item`'s missing fields from the resolved metadata.
    /// Returns whether resolution succeeded; on failure `item` is
    /// untouched, so the caller can always save what was submitted.
    pub async fn enrich(&self, item: &mut Item, id: &Identifier) -> bool {
        let Some(resolved) = self.resolve(id, item.created_at).await else {
            return false;
        };
        merge_missing(item, resolved);
        true
    }
}

/// Normalise a CrossRef update type.
fn notice_kind(raw: &str) -> String {
    match raw
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_")
        .as_str()
    {
        "retraction" | "retracted" => "retraction".into(),
        "withdrawal" | "withdrawn" | "removal" => "withdrawal".into(),
        "expression_of_concern" | "concern" => "expression_of_concern".into(),
        "correction" | "corrigendum" | "erratum" => "correction".into(),
        "reinstatement" | "reinstated" => "reinstatement".into(),
        other => other.to_owned(),
    }
}

/// Parse `message.updated-by` from a CrossRef work record.
///
/// This is the field on the *original* paper. `update-to` lives on the
/// notice and points back, so it is deliberately ignored here.
/// Duplicate publisher/Retraction-Watch entries for the same notice
/// collapse by `(kind, notice_doi)`.
#[must_use]
pub fn parse_crossref_updates(work: &Value) -> Vec<RetractionNotice> {
    let message = work.get("message").unwrap_or(work);
    let Some(entries) = message.get("updated-by").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out: Vec<RetractionNotice> = Vec::new();
    for entry in entries {
        let kind = notice_kind(
            entry
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("update"),
        );
        let notice_doi = entry
            .get("DOI")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .and_then(non_empty);
        if out
            .iter()
            .any(|n| n.kind == kind && n.notice_doi == notice_doi && notice_doi.is_some())
        {
            continue;
        }
        let date = entry
            .get("updated")
            .and_then(|u| u.get("date-parts"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_array)
            .map(|parts| {
                let nums: Vec<String> = parts
                    .iter()
                    .filter_map(Value::as_i64)
                    .enumerate()
                    .map(|(i, n)| {
                        if i == 0 {
                            format!("{n:04}")
                        } else {
                            format!("{n:02}")
                        }
                    })
                    .collect();
                nums.join("-")
            })
            .and_then(non_empty);
        out.push(RetractionNotice {
            kind,
            notice_doi,
            label: entry
                .get("label")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .and_then(non_empty),
            source: entry
                .get("source")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .and_then(non_empty),
            date,
        });
    }
    out
}

/// Fetch CrossRef update notices for one DOI. A configured
/// `SCHOLARA_CONTACT_EMAIL` is sent as the polite-pool `mailto`;
/// it is never invented.
pub async fn fetch_crossref_updates(
    client: &reqwest::Client,
    base: &str,
    doi: &str,
) -> Result<Vec<RetractionNotice>, IngestError> {
    let mut url = format!("{}/works/{}", base.trim_end_matches('/'), pct_encode(doi));
    if let Ok(email) = std::env::var("SCHOLARA_CONTACT_EMAIL") {
        let email = email.trim();
        if email.contains('@') {
            url.push_str(&format!("?mailto={}", pct_encode(email)));
        }
    }
    let value = get_json(client, &url).await?;
    Ok(parse_crossref_updates(&value))
}

/// Copy every field `item` is missing from `resolved`. Submitted values
/// always win; the one upgrade is a default `WebPage` type, which gives
/// way to the resolved kind (journal article, preprint, …).
pub fn merge_missing(item: &mut Item, resolved: Item) {
    if item.title.trim().is_empty() {
        item.title = resolved.title;
    }
    if item.creators.is_empty() {
        item.creators = resolved.creators;
    }
    if item.year.is_none() {
        item.year = resolved.year;
    }
    if item.date.is_none() {
        item.date = resolved.date;
    }
    if item.doi.is_none() {
        item.doi = resolved.doi;
    }
    if item.url.is_none() {
        item.url = resolved.url;
    }
    if item.abstract_text.is_none() {
        item.abstract_text = resolved.abstract_text;
    }
    if item.container_title.is_none() {
        item.container_title = resolved.container_title;
    }
    if item.volume.is_none() {
        item.volume = resolved.volume;
    }
    if item.issue.is_none() {
        item.issue = resolved.issue;
    }
    if item.pages.is_none() {
        item.pages = resolved.pages;
    }
    if item.publisher.is_none() {
        item.publisher = resolved.publisher;
    }
    if item.isbn.is_none() {
        item.isbn = resolved.isbn;
    }
    if item.issn.is_none() {
        item.issn = resolved.issn;
    }
    if item.edition.is_none() {
        item.edition = resolved.edition;
    }
    if item.arxiv_id.is_none() {
        item.arxiv_id = resolved.arxiv_id;
    }
    if item.pmid.is_none() {
        item.pmid = resolved.pmid;
    }
    if item.item_type == ItemType::WebPage {
        item.item_type = resolved.item_type;
    }
}

// ------------------------------------------------- ISBN / PMID parsing

/// Validate an ISBN-10 or ISBN-13 (hyphens/spaces/`ISBN` prefix allowed)
/// and normalise to ISBN-13 digits. `None` when the checksum fails, so a
/// random 13-digit number is never mistaken for a book.
#[must_use]
pub fn normalize_isbn(raw: &str) -> Option<String> {
    let mut text = raw.trim();
    for prefix in [
        "isbn-13:", "isbn-10:", "isbn:", "ISBN-13:", "ISBN-10:", "ISBN:",
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim();
            break;
        }
    }
    if let Some(rest) = text.strip_prefix("ISBN ") {
        text = rest.trim();
    }
    let compact: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_ascii_uppercase();
    let bytes = compact.as_bytes();
    if bytes.len() == 13
        && bytes.iter().all(u8::is_ascii_digit)
        && (compact.starts_with("978") || compact.starts_with("979"))
    {
        let sum: u32 = bytes
            .iter()
            .enumerate()
            .map(|(i, b)| (b - b'0') as u32 * if i % 2 == 0 { 1 } else { 3 })
            .sum();
        return (sum % 10 == 0).then_some(compact);
    }
    if bytes.len() == 10
        && bytes[..9].iter().all(u8::is_ascii_digit)
        && (bytes[9].is_ascii_digit() || bytes[9] == b'X')
    {
        let sum: u32 = bytes
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let digit = if *b == b'X' { 10 } else { (b - b'0') as u32 };
                digit * (10 - i as u32)
            })
            .sum();
        if sum % 11 != 0 {
            return None;
        }
        // Convert to ISBN-13: 978 + first 9 digits + fresh check digit.
        let core = format!("978{}", &compact[..9]);
        let check: u32 = core
            .bytes()
            .enumerate()
            .map(|(i, b)| (b - b'0') as u32 * if i % 2 == 0 { 1 } else { 3 })
            .sum();
        return Some(format!("{core}{}", (10 - check % 10) % 10));
    }
    None
}

/// Parse one whole magic-wand input into an identifier.
///
/// Unlike [`extract_identifier`] (which finds identifiers inside prose),
/// this is strict: the entire trimmed input must be one DOI, arXiv id,
/// ISBN or PMID. Bare new-style arXiv ids and bare PMIDs are accepted
/// here because the user pasted the input into an identifier box on
/// purpose. Returns `None` for anything unrecognised.
#[must_use]
pub fn parse_identifier(raw: &str) -> Option<Identifier> {
    let text = raw.trim().trim_matches(|c| c == '<' || c == '>');
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    // Explicit prefixes first: they disambiguate bare numbers.
    if let Some(rest) = lower.strip_prefix("pmid:") {
        let digits = rest.trim();
        if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            return Some(Identifier::Pmid(digits.to_owned()));
        }
        return None;
    }
    if lower.starts_with("isbn") {
        return normalize_isbn(text).map(Identifier::Isbn);
    }
    if let Some(doi) = normalize_doi(text) {
        // DataCite arXiv DOIs resolve best through arXiv itself.
        if let Some(rest) = doi.strip_prefix("10.48550/arxiv.")
            && let Some(arxiv) = normalize_arxiv_id(rest)
        {
            return Some(Identifier::Arxiv(arxiv));
        }
        return Some(Identifier::Doi(doi));
    }
    if let Some(arxiv) = normalize_arxiv_id(text) {
        return Some(Identifier::Arxiv(arxiv));
    }
    // PubMed URL.
    if let Some(at) = lower.find("pubmed.ncbi.nlm.nih.gov/") {
        let tail = &text[at + "pubmed.ncbi.nlm.nih.gov/".len()..];
        let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            return Some(Identifier::Pmid(digits));
        }
    }
    if let Some(isbn) = normalize_isbn(text) {
        return Some(Identifier::Isbn(isbn));
    }
    // Bare PMID: 4-8 digits (a year or a page number is not a PMID, and
    // anything longer would have been tried as an ISBN above).
    if (4..=8).contains(&text.len()) && text.chars().all(|c| c.is_ascii_digit()) {
        return Some(Identifier::Pmid(text.to_owned()));
    }
    None
}

fn year_from_text(text: &str) -> Option<i32> {
    let bytes = text.as_bytes();
    for start in 0..bytes.len().saturating_sub(3) {
        let window = &text[start..start + 4];
        if window.chars().all(|c| c.is_ascii_digit())
            && let Ok(year) = window.parse::<i32>()
            && (1000..=2100).contains(&year)
        {
            return Some(year);
        }
    }
    None
}

fn creators_from_names(names: &[String]) -> Vec<Creator> {
    names
        .iter()
        .filter(|n| !n.trim().is_empty())
        .map(|name| {
            // "Family, Given" or "Given Family".
            let (given, family) = if let Some((family, given)) = name.split_once(',') {
                (given.trim().to_owned(), family.trim().to_owned())
            } else {
                match name.rsplit_once(' ') {
                    Some((given, family)) => (given.trim().to_owned(), family.trim().to_owned()),
                    None => (String::new(), name.trim().to_owned()),
                }
            };
            Creator {
                id: creator_id(),
                given_name: given,
                family_name: family,
                role: "author".into(),
            }
        })
        .collect()
}

// ------------------------------------------------------- ISBN resolution

/// Resolve an ISBN-13 via Open Library, falling back to Google Books.
pub async fn resolve_isbn(
    client: &reqwest::Client,
    bases: &ResolverBases,
    isbn13: &str,
    now_ms: i64,
) -> Result<Item, IngestError> {
    match resolve_open_library(client, &bases.open_library, isbn13, now_ms).await {
        Ok(item) => Ok(item),
        Err(first) => resolve_google_books(client, &bases.google_books, isbn13, now_ms)
            .await
            .map_err(|_| first),
    }
}

/// Open Library edition record: `GET {base}/isbn/{isbn}.json`, with one
/// best-effort fetch per author key for the display name.
pub async fn resolve_open_library(
    client: &reqwest::Client,
    base: &str,
    isbn13: &str,
    now_ms: i64,
) -> Result<Item, IngestError> {
    let url = format!("{base}/isbn/{}.json", pct_encode(isbn13));
    let v: Value = get_json(client, &url).await?;
    let title = v["title"]
        .as_str()
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| IngestError::Unsupported(format!("Open Library: no title for {isbn13}")))?;
    let mut full_title = title.to_owned();
    if let Some(sub) = v["subtitle"].as_str().filter(|t| !t.trim().is_empty()) {
        full_title = format!("{full_title}: {sub}");
    }
    let mut item = Item::new(ItemType::Book, full_title, now_ms)
        .map_err(|e| IngestError::Unsupported(e.to_string()))?;
    item.isbn = Some(isbn13.to_owned());
    item.publisher = v["publishers"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(str::to_owned)
        .and_then(non_empty);
    item.edition = v["edition_name"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.pages = v["number_of_pages"]
        .as_i64()
        .map(|n| n.to_string())
        .and_then(non_empty);
    item.date = v["publish_date"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.year = item.date.as_deref().and_then(year_from_text);
    item.url = Some(format!("https://openlibrary.org/isbn/{isbn13}"));
    let mut names = Vec::new();
    if let Some(authors) = v["authors"].as_array() {
        for author in authors.iter().take(20) {
            if let Some(key) = author["key"].as_str() {
                let author_url = format!("{base}{key}.json");
                if let Ok(av) = get_json(client, &author_url).await
                    && let Some(name) = av["name"].as_str()
                {
                    names.push(name.to_owned());
                }
            }
        }
    }
    item.creators = creators_from_names(&names);
    Ok(item)
}

/// Google Books fallback: `GET {base}/volumes?q=isbn:{isbn}`.
pub async fn resolve_google_books(
    client: &reqwest::Client,
    base: &str,
    isbn13: &str,
    now_ms: i64,
) -> Result<Item, IngestError> {
    let url = format!("{base}/volumes?q=isbn:{}", pct_encode(isbn13));
    let v: Value = get_json(client, &url).await?;
    let info = &v["items"][0]["volumeInfo"];
    let title = info["title"]
        .as_str()
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| IngestError::Unsupported(format!("Google Books: no match for {isbn13}")))?;
    let mut full_title = title.to_owned();
    if let Some(sub) = info["subtitle"].as_str().filter(|t| !t.trim().is_empty()) {
        full_title = format!("{full_title}: {sub}");
    }
    let mut item = Item::new(ItemType::Book, full_title, now_ms)
        .map_err(|e| IngestError::Unsupported(e.to_string()))?;
    item.isbn = Some(isbn13.to_owned());
    let names: Vec<String> = info["authors"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| n.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    item.creators = creators_from_names(&names);
    item.publisher = info["publisher"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.date = info["publishedDate"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.year = item.date.as_deref().and_then(year_from_text);
    item.pages = info["pageCount"]
        .as_i64()
        .map(|n| n.to_string())
        .and_then(non_empty);
    item.abstract_text = info["description"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.url = info["infoLink"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    Ok(item)
}

// ------------------------------------------------------- PMID resolution

/// NCBI E-utilities summary: `GET {base}/esummary.fcgi?db=pubmed&id=…`.
pub async fn resolve_pubmed(
    client: &reqwest::Client,
    base: &str,
    pmid: &str,
    now_ms: i64,
) -> Result<Item, IngestError> {
    let url = format!(
        "{base}/esummary.fcgi?db=pubmed&id={}&retmode=json",
        pct_encode(pmid)
    );
    let v: Value = get_json(client, &url).await?;
    let rec = &v["result"][pmid];
    let title = rec["title"]
        .as_str()
        .map(|t| t.trim().trim_end_matches('.').to_owned())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| IngestError::Unsupported(format!("PubMed: no record for {pmid}")))?;
    let mut item = Item::new(ItemType::JournalArticle, title, now_ms)
        .map_err(|e| IngestError::Unsupported(e.to_string()))?;
    item.pmid = Some(pmid.to_owned());
    let names: Vec<String> = rec["authors"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| n["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    item.creators = creators_from_names(&names);
    item.container_title = rec["fulljournalname"]
        .as_str()
        .or_else(|| rec["source"].as_str())
        .map(str::to_owned)
        .and_then(non_empty);
    item.volume = rec["volume"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.issue = rec["issue"].as_str().map(str::to_owned).and_then(non_empty);
    item.pages = rec["pages"].as_str().map(str::to_owned).and_then(non_empty);
    item.date = rec["pubdate"]
        .as_str()
        .map(str::to_owned)
        .and_then(non_empty);
    item.year = item.date.as_deref().and_then(year_from_text);
    item.doi = rec["articleids"]
        .as_array()
        .and_then(|ids| {
            ids.iter()
                .find(|id| id["idtype"].as_str() == Some("doi"))
                .and_then(|id| id["value"].as_str())
                .map(str::to_owned)
        })
        .or_else(|| {
            rec["elocationid"]
                .as_str()
                .and_then(|e| normalize_doi(e.trim_start_matches("doi: ")))
        });
    item.issn = rec["issn"].as_str().map(str::to_owned).and_then(non_empty);
    item.url = Some(format!("https://pubmed.ncbi.nlm.nih.gov/{pmid}/"));
    Ok(item)
}

// ------------------------------------------------- open-access PDF fetch

/// Largest PDF the magic wand will download (50 MiB).
pub const MAX_PDF_BYTES: usize = 50 * 1024 * 1024;

/// A legal open-access PDF location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfCandidate {
    /// Direct PDF URL.
    pub url: String,
    /// Where it was found: `arXiv`, `Unpaywall` or `OpenAlex`.
    pub source: &'static str,
}

/// Find a legal open-access PDF for an identifier/item. Sources, in
/// order: arXiv's own PDF for arXiv ids; Unpaywall's best OA location
/// for DOIs; OpenAlex's best OA location for DOIs/PMIDs. Paywalled
/// locations are never returned.
pub async fn find_oa_pdf(
    client: &reqwest::Client,
    bases: &ResolverBases,
    id: &Identifier,
    item: &Item,
) -> Option<PdfCandidate> {
    if let Identifier::Arxiv(arxiv) = id {
        return Some(PdfCandidate {
            url: format!("{}/{arxiv}", bases.arxiv_pdf.trim_end_matches('/')),
            source: "arXiv",
        });
    }
    if let Some(arxiv) = &item.arxiv_id {
        return Some(PdfCandidate {
            url: format!("{}/{arxiv}", bases.arxiv_pdf.trim_end_matches('/')),
            source: "arXiv",
        });
    }
    if let Some(doi) = item.doi.as_deref().or_else(|| id.doi()) {
        // Unpaywall requires a real contact email; without one configured
        // (SCHOLARA_CONTACT_EMAIL) it is skipped, never faked, and the
        // OpenAlex OA lookup below still runs.
        if let Ok(email) = std::env::var("SCHOLARA_CONTACT_EMAIL")
            && email.contains('@')
        {
            let url = format!(
                "{}/{}?email={}",
                bases.unpaywall.trim_end_matches('/'),
                pct_encode(doi),
                pct_encode(&email)
            );
            if let Ok(v) = get_json(client, &url).await
                && v["is_oa"].as_bool() == Some(true)
                && let Some(pdf) = v["best_oa_location"]["url_for_pdf"]
                    .as_str()
                    .filter(|u| u.starts_with("http"))
            {
                return Some(PdfCandidate {
                    url: pdf.to_owned(),
                    source: "Unpaywall",
                });
            }
        }
        if let Some(candidate) =
            openalex_oa_pdf(client, &bases.openalex, &format!("doi:{doi}")).await
        {
            return Some(candidate);
        }
    }
    if let Identifier::Pmid(pmid) = id {
        return openalex_oa_pdf(client, &bases.openalex, &format!("pmid:{pmid}")).await;
    }
    None
}

async fn openalex_oa_pdf(
    client: &reqwest::Client,
    base: &str,
    work_id: &str,
) -> Option<PdfCandidate> {
    let url = format!("{base}/works/{}", pct_encode(work_id));
    let v: Value = get_json(client, &url).await.ok()?;
    if v["open_access"]["is_oa"].as_bool() != Some(true) {
        return None;
    }
    let pdf = v["best_oa_location"]["pdf_url"]
        .as_str()
        .filter(|u| u.starts_with("http"))
        .or_else(|| {
            v["locations"].as_array().and_then(|locations| {
                locations
                    .iter()
                    .find_map(|loc| loc["pdf_url"].as_str().filter(|u| u.starts_with("http")))
            })
        })?;
    Some(PdfCandidate {
        url: pdf.to_owned(),
        source: "OpenAlex",
    })
}

/// Download a PDF and prove it is one: HTTP success, size cap, and the
/// `%PDF-` magic bytes (content-type alone is never trusted — paywall
/// landing pages answer 200 with HTML).
pub async fn download_pdf(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, IngestError> {
    let mut response = client
        .get(url)
        .header("Accept", "application/pdf")
        .send()
        .await?
        .error_for_status()?;
    if let Some(len) = response.content_length()
        && len > max_bytes as u64
    {
        return Err(IngestError::Unsupported(format!(
            "PDF too large: {len} bytes (cap {max_bytes})"
        )));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > max_bytes {
            return Err(IngestError::Unsupported(format!(
                "PDF too large (cap {max_bytes} bytes)"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }
    if !bytes.starts_with(b"%PDF-") {
        return Err(IngestError::Unsupported(
            "downloaded file is not a PDF (no %PDF- header)".into(),
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000_000;

    fn client() -> reqwest::Client {
        reqwest::Client::new()
    }

    /// Minimal canned HTTP server: first path-prefix match wins, else 404.
    async fn mock(routes: Vec<(String, String)>) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let found = routes.iter().find(|(p, _)| path.starts_with(p));
                let (status, body) = match found {
                    Some((_, b)) => ("200 OK".to_owned(), b.clone()),
                    None => (
                        "404 Not Found".to_string(),
                        r#"{"error":"nope"}"#.to_owned(),
                    ),
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                s.write_all(resp.as_bytes()).await.ok();
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn crossref_maps_article() {
        let base = mock(vec![(
            "/works/10.1000/xyz".into(),
            r#"{"message":{"title":["Deep Learning"],"author":[{"given":"Ian","family":"Goodfellow"},{"given":"Yoshua","family":"Bengio"}],"type":"journal-article","DOI":"10.1000/xyz","URL":"https://doi.org/10.1000/xyz","published":{"date-parts":[[2016]]},"abstract":"<jats:p>We  review   deep learning.</jats:p>"}}"#.into(),
        )])
        .await;
        let it = resolve_crossref(&client(), &base, "10.1000/xyz", NOW)
            .await
            .unwrap();
        assert_eq!(it.title, "Deep Learning");
        assert_eq!(it.item_type, ItemType::JournalArticle);
        assert_eq!(it.year, Some(2016));
        assert_eq!(it.creators.len(), 2);
        assert_eq!(it.creators[0].family_name, "Goodfellow");
        assert_eq!(it.doi.as_deref(), Some("10.1000/xyz"));
        assert_eq!(
            it.abstract_text.as_deref(),
            Some("We review deep learning.")
        );
    }

    #[tokio::test]
    async fn crossref_404_is_error() {
        let base = mock(vec![]).await;
        assert!(
            resolve_crossref(&client(), &base, "10.9999/nope", NOW)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn arxiv_maps_entry() {
        let xml = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><id>http://arxiv.org/abs/2101.00001v1</id><published>2021-01-04T00:00:00Z</published><title>Quantum
  Widgets</title><author><name>Marie Curie</name></author><author><name>Niels Bohr</name></author><summary>Abs.</summary></entry></feed>"#;
        let base = mock(vec![("/query".into(), xml.into())]).await;
        let it = resolve_arxiv(&client(), &base, "2101.00001", NOW)
            .await
            .unwrap();
        assert_eq!(it.title, "Quantum Widgets");
        assert_eq!(it.item_type, ItemType::Preprint);
        assert_eq!(it.year, Some(2021));
        assert_eq!(it.creators.len(), 2);
        assert_eq!(it.creators[0].family_name, "Curie");
        assert_eq!(it.url.as_deref(), Some("http://arxiv.org/abs/2101.00001v1"));
        assert_eq!(it.abstract_text.as_deref(), Some("Abs."));
    }

    #[tokio::test]
    async fn openalex_maps_work() {
        let base = mock(vec![(
            "/works/W123".into(),
            r#"{"title":"Attention Is All You Need","type":"article","publication_year":2017,"doi":"https://doi.org/10.5555/3295222","primary_location":{"landing_page_url":"https://arxiv.org/abs/1706.03762"},"authorships":[{"author":{"display_name":"Ashish Vaswani"}},{"author":{"display_name":"Noam Shazeer"}}],"abstract_inverted_index":{"Transformers":[1],"Attention":[0],"rock":[2]}}"#.into(),
        )])
        .await;
        let it = resolve_openalex(&client(), &base, "W123", NOW)
            .await
            .unwrap();
        assert_eq!(it.title, "Attention Is All You Need");
        assert_eq!(it.year, Some(2017));
        assert_eq!(it.creators[1].family_name, "Shazeer");
        assert!(it.url.as_deref().unwrap().contains("arxiv.org"));
        assert_eq!(it.doi.as_deref(), Some("10.5555/3295222"));
        assert_eq!(
            it.abstract_text.as_deref(),
            Some("Attention Transformers rock")
        );
    }

    #[test]
    fn extract_identifier_cases() {
        let doi = |s: &str| Some(Identifier::Doi(s.into()));
        let arxiv = |s: &str| Some(Identifier::Arxiv(s.into()));
        // doi.org URLs, incl. dx host, query strings, encoded suffixes.
        assert_eq!(
            extract_identifier("https://doi.org/10.1000/xyz"),
            doi("10.1000/xyz")
        );
        assert_eq!(
            extract_identifier("https://dx.doi.org/10.1016/j.fake.2024.01?via=ihub"),
            doi("10.1016/j.fake.2024.01")
        );
        assert_eq!(
            extract_identifier("https://doi.org/10.1000%2Fxyz"),
            doi("10.1000/xyz")
        );
        // Bare DOI and doi: prefix in prose, trailing punctuation trimmed.
        assert_eq!(extract_identifier("see 10.1000/xyz."), doi("10.1000/xyz"));
        assert_eq!(extract_identifier("(doi: 10.1000/xyz)"), doi("10.1000/xyz"));
        assert_eq!(
            extract_identifier("DOI:10.48550/arXiv.2101.00001"),
            doi("10.48550/arXiv.2101.00001")
        );
        // arXiv abs/pdf URLs, version stripped; old-style ids.
        assert_eq!(
            extract_identifier("https://arxiv.org/abs/2101.00001v3"),
            arxiv("2101.00001")
        );
        assert_eq!(
            extract_identifier("https://arxiv.org/pdf/1706.03762.pdf"),
            arxiv("1706.03762")
        );
        assert_eq!(
            extract_identifier("https://arxiv.org/abs/hep-th/9901001"),
            arxiv("hep-th/9901001")
        );
        assert_eq!(
            extract_identifier("preprint arXiv:2101.00001 [cs.CL]"),
            arxiv("2101.00001")
        );
        // Earliest identifier in the text wins.
        assert_eq!(
            extract_identifier("10.1000/xyz (also arxiv.org/abs/2101.00001)"),
            doi("10.1000/xyz")
        );
        // Non-identifiers stay unmatched.
        assert_eq!(extract_identifier("https://example.com/paper"), None);
        assert_eq!(
            extract_identifier("version 10.2 of the 1706.03762 build"),
            None
        );
        assert_eq!(extract_identifier("call 10.1000 for details"), None);
    }

    #[test]
    fn normalize_explicit_fields() {
        assert_eq!(
            normalize_doi(" 10.1000/xyz ").as_deref(),
            Some("10.1000/xyz")
        );
        assert_eq!(
            normalize_doi("https://doi.org/10.1000/xyz").as_deref(),
            Some("10.1000/xyz")
        );
        assert_eq!(normalize_doi("not a doi"), None);
        assert_eq!(normalize_doi("10.12/short-registrant"), None);
        assert_eq!(
            normalize_arxiv_id("2101.00001v2").as_deref(),
            Some("2101.00001")
        );
        assert_eq!(
            normalize_arxiv_id("arXiv:hep-th/9901001").as_deref(),
            Some("hep-th/9901001")
        );
        assert_eq!(normalize_arxiv_id("2113.00001"), None, "month 13");
        assert_eq!(normalize_arxiv_id("hello"), None);
    }

    fn enricher(base: String) -> MetadataEnricher {
        MetadataEnricher::with_client(
            client(),
            ResolverBases {
                crossref: base.clone(),
                arxiv: base.clone(),
                openalex: base.clone(),
                open_library: base.clone(),
                google_books: base.clone(),
                pubmed: base.clone(),
                unpaywall: base.clone(),
                arxiv_pdf: base,
            },
        )
    }

    #[tokio::test]
    async fn enrich_fills_missing_and_keeps_submitted() {
        let base = mock(vec![(
            "/works/10.1000/xyz".into(),
            r#"{"message":{"title":["Resolved Title"],"author":[{"given":"Jane","family":"Doe"}],"type":"journal-article","DOI":"10.1000/xyz","URL":"https://doi.org/10.1000/xyz","published":{"date-parts":[[2020]]},"abstract":"<jats:p>An abstract.</jats:p>"}}"#.into(),
        )])
        .await;
        let mut item = Item::new(ItemType::WebPage, "My Own Title", NOW).unwrap();
        item.year = Some(1999);
        let ok = enricher(base)
            .enrich(&mut item, &Identifier::Doi("10.1000/xyz".into()))
            .await;
        assert!(ok);
        assert_eq!(item.title, "My Own Title", "submitted title wins");
        assert_eq!(item.year, Some(1999), "submitted year wins");
        assert_eq!(item.creators.len(), 1);
        assert_eq!(item.creators[0].family_name, "Doe");
        assert_eq!(item.doi.as_deref(), Some("10.1000/xyz"));
        assert_eq!(item.url.as_deref(), Some("https://doi.org/10.1000/xyz"));
        assert_eq!(item.abstract_text.as_deref(), Some("An abstract."));
        assert_eq!(item.item_type, ItemType::JournalArticle);
    }

    #[tokio::test]
    async fn enrich_arxiv_fills_preprint_fields() {
        let xml = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><id>http://arxiv.org/abs/2101.00001v1</id><published>2021-01-04T00:00:00Z</published><title>Quantum Widgets</title><author><name>Marie Curie</name></author><summary>Widget abstract.</summary></entry></feed>"#;
        let base = mock(vec![("/query".into(), xml.into())]).await;
        let mut item = Item::new(ItemType::WebPage, "Quantum Widgets", NOW).unwrap();
        item.url = Some("https://arxiv.org/abs/2101.00001".into());
        let ok = enricher(base)
            .enrich(&mut item, &Identifier::Arxiv("2101.00001".into()))
            .await;
        assert!(ok);
        assert_eq!(item.item_type, ItemType::Preprint);
        assert_eq!(item.year, Some(2021));
        assert_eq!(item.creators[0].family_name, "Curie");
        assert_eq!(item.abstract_text.as_deref(), Some("Widget abstract."));
        assert_eq!(
            item.url.as_deref(),
            Some("https://arxiv.org/abs/2101.00001"),
            "submitted URL wins"
        );
    }

    #[tokio::test]
    async fn enrich_failure_leaves_item_unchanged() {
        // Mock with no routes answers 404 to everything (offline/unknown).
        let base = mock(vec![]).await;
        let mut item = Item::new(ItemType::WebPage, "Offline Save", NOW).unwrap();
        item.url = Some("https://doi.org/10.9999/nope".into());
        item.doi = Some("10.9999/nope".into());
        let before = item.clone();
        let ok = enricher(base)
            .enrich(&mut item, &Identifier::Doi("10.9999/nope".into()))
            .await;
        assert!(!ok);
        assert_eq!(item, before, "failure must not mutate the submission");
    }

    #[test]
    fn split_name_handles_forms() {
        assert_eq!(split_name("Doe, Jane"), ("Jane".into(), "Doe".into()));
        assert_eq!(split_name("Jane Doe"), ("Jane".into(), "Doe".into()));
        assert_eq!(split_name("Plato"), ("".into(), "Plato".into()));
    }
    #[test]
    fn parse_identifier_shapes() {
        assert_eq!(
            parse_identifier("10.1000/xyz.1"),
            Some(Identifier::Doi("10.1000/xyz.1".into()))
        );
        assert_eq!(
            parse_identifier("https://doi.org/10.1000/xyz.1"),
            Some(Identifier::Doi("10.1000/xyz.1".into()))
        );
        assert_eq!(
            parse_identifier("1706.03762"),
            Some(Identifier::Arxiv("1706.03762".into()))
        );
        assert_eq!(
            parse_identifier("arXiv:hep-th/9901001v2"),
            Some(Identifier::Arxiv("hep-th/9901001".into()))
        );
        // ISBN-13 with hyphens, ISBN-10 converted to 13, checksum enforced.
        assert_eq!(
            parse_identifier("978-0-306-40615-7"),
            Some(Identifier::Isbn("9780306406157".into()))
        );
        assert_eq!(
            parse_identifier("ISBN 0-306-40615-2"),
            Some(Identifier::Isbn("9780306406157".into()))
        );
        assert_eq!(parse_identifier("9780306406158"), None, "bad checksum");
        assert_eq!(
            parse_identifier("PMID: 12345678"),
            Some(Identifier::Pmid("12345678".into()))
        );
        assert_eq!(
            parse_identifier("pmid:12345678"),
            Some(Identifier::Pmid("12345678".into()))
        );
        assert_eq!(
            parse_identifier("https://pubmed.ncbi.nlm.nih.gov/12345678/"),
            Some(Identifier::Pmid("12345678".into()))
        );
        assert_eq!(
            parse_identifier("12345678"),
            Some(Identifier::Pmid("12345678".into()))
        );
        assert_eq!(
            parse_identifier("2024"),
            Some(Identifier::Pmid("2024".into()))
        );
        assert_eq!(parse_identifier("not an identifier"), None);
        assert_eq!(parse_identifier(""), None);
    }

    #[tokio::test]
    async fn isbn_resolves_via_open_library() {
        let base = mock(vec![
            (
                "/isbn/9780306406157.json".into(),
                r#"{"title":"The Example Book","subtitle":"A Study","publishers":["Example Press"],"publish_date":"March 2020","number_of_pages":320,"edition_name":"2nd edition","authors":[{"key":"/authors/OL1A"}]}"#.into(),
            ),
            (
                "/authors/OL1A.json".into(),
                r#"{"name":"Jane Doe"}"#.into(),
            ),
        ])
        .await;
        let enr = enricher(base);
        let item = enr
            .resolve_strict(&Identifier::Isbn("9780306406157".into()), NOW)
            .await
            .unwrap();
        assert_eq!(item.title, "The Example Book: A Study");
        assert_eq!(item.item_type, ItemType::Book);
        assert_eq!(item.publisher.as_deref(), Some("Example Press"));
        assert_eq!(item.year, Some(2020));
        assert_eq!(item.pages.as_deref(), Some("320"));
        assert_eq!(item.edition.as_deref(), Some("2nd edition"));
        assert_eq!(item.creators[0].family_name, "Doe");
    }

    #[tokio::test]
    async fn pmid_resolves_via_pubmed() {
        let base = mock(vec![(
            "/esummary.fcgi".into(),
            r#"{"result":{"12345678":{"title":"A Fine Paper.","authors":[{"name":"Doe J"}],"fulljournalname":"Journal of Examples","volume":"12","issue":"3","pages":"123-145","pubdate":"2024 Mar","issn":"2049-3630","articleids":[{"idtype":"doi","value":"10.1000/fine"}]}}}"#.into(),
        )])
        .await;
        let enr = enricher(base);
        let item = enr
            .resolve_strict(&Identifier::Pmid("12345678".into()), NOW)
            .await
            .unwrap();
        assert_eq!(item.title, "A Fine Paper");
        assert_eq!(item.container_title.as_deref(), Some("Journal of Examples"));
        assert_eq!(item.volume.as_deref(), Some("12"));
        assert_eq!(item.pages.as_deref(), Some("123-145"));
        assert_eq!(item.doi.as_deref(), Some("10.1000/fine"));
        assert_eq!(item.pmid.as_deref(), Some("12345678"));
    }

    #[tokio::test]
    async fn oa_pdf_and_download_validation() {
        let base = mock(vec![
            (
                "/10.1000/oa".into(),
                r#"{"is_oa":true,"best_oa_location":{"url_for_pdf":"PDFURL"}}"#.into(),
            ),
            ("/paper.pdf".into(), "%PDF-1.7 fake body".into()),
            ("/landing".into(), "<html>paywall</html>".into()),
        ])
        .await;
        // No SCHOLARA_CONTACT_EMAIL in tests: Unpaywall is skipped and
        // the OpenAlex OA location answers instead.
        let base2 = mock(vec![(
            "/works/doi".into(),
            format!(
                r#"{{"open_access":{{"is_oa":true}},"best_oa_location":{{"pdf_url":"{base}/paper.pdf"}}}}"#
            ),
        )])
        .await;
        let enr = enricher(base2);
        let mut item = Item::new(ItemType::JournalArticle, "OA Paper", NOW).unwrap();
        item.doi = Some("10.1000/oa".into());
        let candidate = enr
            .find_oa_pdf(&Identifier::Doi("10.1000/oa".into()), &item)
            .await
            .expect("OA candidate");
        assert_eq!(candidate.source, "OpenAlex");
        let bytes = enr.download_pdf(&candidate.url).await.unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        // HTML with a 200 is not a PDF.
        assert!(enr.download_pdf(&format!("{base}/landing")).await.is_err());
        // Size cap enforced.
        assert!(
            download_pdf(&client(), &format!("{base}/paper.pdf"), 4)
                .await
                .is_err()
        );
        // arXiv ids always have the arXiv PDF.
        let arxiv = enr
            .find_oa_pdf(&Identifier::Arxiv("1706.03762".into()), &item)
            .await
            .unwrap();
        assert_eq!(arxiv.source, "arXiv");
        assert!(arxiv.url.ends_with("/1706.03762"));
    }
    #[test]
    fn crossref_updated_by_parses_and_dedupes() {
        let work = serde_json::json!({"message": {
            "DOI": "10.1000/example",
            "updated-by": [
                {"DOI": "10.1000/notice", "type": "retraction", "label": "Retraction", "source": "publisher", "updated": {"date-parts": [[2024, 3, 5]]}},
                {"DOI": "10.1000/notice", "type": "retraction", "source": "retraction-watch", "updated": {"date-parts": [[2024, 3, 6]]}},
                {"DOI": "10.1000/fix", "type": "correction", "source": "publisher", "updated": {"date-parts": [[2023, 1]]}}
            ],
            "update-to": [{"DOI": "10.1000/other", "type": "retraction"}]
        }});
        let notices = parse_crossref_updates(&work);
        assert_eq!(notices.len(), 2);
        assert_eq!(notices[0].kind, "retraction");
        assert_eq!(notices[0].notice_doi.as_deref(), Some("10.1000/notice"));
        assert_eq!(notices[0].date.as_deref(), Some("2024-03-05"));
        assert_eq!(notices[1].kind, "correction");
        assert!(
            parse_crossref_updates(
                &serde_json::json!({"message": {"update-to": [{"type": "retraction"}]}})
            )
            .is_empty()
        );
    }
}
