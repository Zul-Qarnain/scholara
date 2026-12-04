//! Tier-1 native metadata resolvers (Spec 05): CrossRef, arXiv, OpenAlex.
//!
//! Pure JSON/XML over `reqwest`. `base` params make tests hermetic: point at
//! `https://api.crossref.org`, `https://export.arxiv.org/api`,
//! `https://api.openalex.org` in prod, at a mock server in tests.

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
    let url = format!("{}/works/{doi}", base.trim_end_matches('/'));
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
    Ok(item)
}

/// Resolve an arXiv id (e.g. `2101.00001`) into a Preprint `Item`.
pub async fn resolve_arxiv(
    client: &reqwest::Client,
    base: &str,
    arxiv_id: &str,
    now_ms: i64,
) -> Result<Item, IngestError> {
    let url = format!("{}/query?id_list={arxiv_id}", base.trim_end_matches('/'));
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
    item.doi = w["doi"].as_str().map(str::to_owned);
    item.url = w["primary_location"]["landing_page_url"]
        .as_str()
        .or_else(|| w["id"].as_str())
        .map(str::to_owned);
    Ok(item)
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
            r#"{"message":{"title":["Deep Learning"],"author":[{"given":"Ian","family":"Goodfellow"},{"given":"Yoshua","family":"Bengio"}],"type":"journal-article","DOI":"10.1000/xyz","URL":"https://doi.org/10.1000/xyz","published":{"date-parts":[[2016]]}}}"#.into(),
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
    }

    #[tokio::test]
    async fn openalex_maps_work() {
        let base = mock(vec![(
            "/works/W123".into(),
            r#"{"title":"Attention Is All You Need","type":"article","publication_year":2017,"doi":"https://doi.org/10.5555/3295222","primary_location":{"landing_page_url":"https://arxiv.org/abs/1706.03762"},"authorships":[{"author":{"display_name":"Ashish Vaswani"}},{"author":{"display_name":"Noam Shazeer"}}]}"#.into(),
        )])
        .await;
        let it = resolve_openalex(&client(), &base, "W123", NOW)
            .await
            .unwrap();
        assert_eq!(it.title, "Attention Is All You Need");
        assert_eq!(it.year, Some(2017));
        assert_eq!(it.creators[1].family_name, "Shazeer");
        assert!(it.url.as_deref().unwrap().contains("arxiv.org"));
    }

    #[test]
    fn split_name_handles_forms() {
        assert_eq!(split_name("Doe, Jane"), ("Jane".into(), "Doe".into()));
        assert_eq!(split_name("Jane Doe"), ("Jane".into(), "Doe".into()));
        assert_eq!(split_name("Plato"), ("".into(), "Plato".into()));
    }
}
