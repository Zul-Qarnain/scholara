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
use scholara_models::{Creator, Item, ItemType};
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
        .header("User-Agent", "scholara/0.1 (mailto:scholara@localhost)")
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
        item.url = Some(abs);
    }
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
        .header("User-Agent", "scholara/0.1 (mailto:scholara@localhost)")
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
}

impl Identifier {
    /// The DOI, when this identifier is one.
    #[must_use]
    pub fn doi(&self) -> Option<&str> {
        match self {
            Self::Doi(d) => Some(d),
            Self::Arxiv(_) => None,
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
}

impl Default for ResolverBases {
    fn default() -> Self {
        Self {
            crossref: "https://api.crossref.org".into(),
            arxiv: "https://export.arxiv.org/api".into(),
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
        }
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
    if item.item_type == ItemType::WebPage {
        item.item_type = resolved.item_type;
    }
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
                arxiv: base,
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
}
