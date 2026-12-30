//! RSS 2.0 / Atom feed parsing and fetching.
//!
//! Clean-room implementation from the public RSS/Atom shapes: entries are
//! normalised into title/link/summary/author/date plus any DOI or arXiv id
//! found in the link or text. Fetching is http/https only, size-capped and
//! time-bounded; credentials in URLs are refused.

use super::IngestError;
use quick_xml::Reader;
use quick_xml::events::Event;

/// One normalised feed entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedEntry {
    /// Stable dedupe key: guid/id, else link, else title.
    pub key: String,
    pub title: String,
    pub link: Option<String>,
    pub summary: Option<String>,
    pub author: Option<String>,
    /// Raw date string from the feed, when present.
    pub date: Option<String>,
    pub doi: Option<String>,
    pub arxiv_id: Option<String>,
}

fn local_name(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    text.rsplit(':').next().unwrap_or("").to_ascii_lowercase()
}

fn clean(text: &str) -> String {
    // Strip simple markup from summaries, collapse whitespace.
    let mut out = String::new();
    let mut in_tag = false;
    for c in text.chars() {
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
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn non_empty(text: String) -> Option<String> {
    let text = clean(&text);
    (!text.is_empty()).then_some(text)
}

#[derive(Default)]
struct RawEntry {
    title: String,
    link: String,
    guid: String,
    summary: String,
    author: String,
    date: String,
}

/// Parse an RSS 2.0 or Atom document into entries. Unknown elements are
/// ignored; malformed XML yields whatever complete entries were read.
#[must_use]
pub fn parse_feed(xml: &str) -> Vec<FeedEntry> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut entries = Vec::new();
    let mut current: Option<RawEntry> = None;
    let mut field: Option<String> = None;
    let mut in_author = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = local_name(e.name().as_ref());
                match name.as_str() {
                    "item" | "entry" => current = Some(RawEntry::default()),
                    "author" | "creator" => {
                        in_author = true;
                        field = Some("author".into());
                    }
                    "title" | "link" | "guid" | "id" | "description" | "summary" | "content"
                    | "pubdate" | "published" | "updated" | "date" | "name"
                        if current.is_some() =>
                    {
                        field = Some(name.clone());
                    }
                    _ => {}
                }
                // Atom links carry the URL in href.
                if name == "link"
                    && let Some(entry) = current.as_mut()
                {
                    for attr in e.attributes().flatten() {
                        if local_name(attr.key.as_ref()) == "href"
                            && let Ok(value) =
                                attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            && entry.link.is_empty()
                        {
                            entry.link = value.into_owned();
                        }
                    }
                }
            }

            Ok(Event::Empty(e)) => {
                if local_name(e.name().as_ref()) == "link"
                    && let Some(entry) = current.as_mut()
                {
                    for attr in e.attributes().flatten() {
                        if local_name(attr.key.as_ref()) == "href"
                            && let Ok(value) =
                                attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            && entry.link.is_empty()
                        {
                            entry.link = value.into_owned();
                        }
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if let (Some(entry), Some(field)) = (current.as_mut(), field.as_deref())
                    && let Ok(text) = e.decode()
                {
                    let text = quick_xml::escape::unescape(&text)
                        .map(|t| t.into_owned())
                        .unwrap_or_else(|_| text.into_owned());
                    let target = match field {
                        "title" => &mut entry.title,
                        "link" => &mut entry.link,
                        "guid" | "id" => &mut entry.guid,
                        "description" | "summary" | "content" => &mut entry.summary,
                        "author" | "creator" | "name" if in_author || field != "name" => {
                            &mut entry.author
                        }
                        "pubdate" | "published" | "updated" | "date" => &mut entry.date,
                        _ => continue,
                    };
                    target.push_str(&text);
                }
            }

            Ok(Event::GeneralRef(e)) => {
                if let (Some(entry), Some(field)) = (current.as_mut(), field.as_deref())
                    && let Ok(name) = e.decode()
                {
                    let raw = format!("&{name};");
                    let text = quick_xml::escape::unescape(&raw)
                        .map(|t| t.into_owned())
                        .unwrap_or(raw);
                    let target = match field {
                        "title" => &mut entry.title,
                        "link" => &mut entry.link,
                        "guid" | "id" => &mut entry.guid,
                        "description" | "summary" | "content" => &mut entry.summary,
                        "author" | "creator" | "name" => &mut entry.author,
                        "pubdate" | "published" | "updated" | "date" => &mut entry.date,
                        _ => continue,
                    };
                    target.push_str(&text);
                }
            }
            Ok(Event::CData(e)) => {
                if let (Some(entry), Some(field)) = (current.as_mut(), field.as_deref()) {
                    let text = String::from_utf8_lossy(&e).into_owned();
                    let target = match field {
                        "title" => &mut entry.title,
                        "description" | "summary" | "content" => &mut entry.summary,
                        _ => continue,
                    };
                    target.push_str(&text);
                }
            }
            Ok(Event::End(e)) => {
                let name = local_name(e.name().as_ref());
                if name == "author" || name == "creator" {
                    in_author = false;
                }
                if (name == "item" || name == "entry")
                    && let Some(raw) = current.take()
                {
                    if let Some(entry) = finish(raw) {
                        entries.push(entry);
                    }
                    field = None;
                } else if field.as_deref() == Some(name.as_str()) {
                    field = None;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    entries
}

fn finish(raw: RawEntry) -> Option<FeedEntry> {
    let title = clean(&raw.title);
    if title.is_empty() {
        return None;
    }
    let link = non_empty(raw.link);
    let summary = non_empty(raw.summary);
    let guid = clean(&raw.guid);
    let key = if !guid.is_empty() {
        guid
    } else if let Some(link) = &link {
        link.clone()
    } else {
        title.clone()
    };
    let haystack = format!(
        "{} {} {}",
        link.as_deref().unwrap_or(""),
        title,
        summary.as_deref().unwrap_or("")
    );
    let (doi, arxiv_id) = match crate::resolvers::extract_identifier(&haystack) {
        Some(crate::resolvers::Identifier::Doi(doi)) => (Some(doi), None),
        Some(crate::resolvers::Identifier::Arxiv(id)) => (None, Some(id)),
        _ => (None, None),
    };
    Some(FeedEntry {
        key,
        title,
        link,
        summary,
        author: non_empty(raw.author),
        date: non_empty(raw.date),
        doi,
        arxiv_id,
    })
}

/// Validate a feed URL: http/https, host present, no credentials.
pub fn validate_feed_url(url: &str) -> Result<(), IngestError> {
    let parsed = reqwest::Url::parse(url.trim())
        .map_err(|e| IngestError::Unsupported(format!("invalid feed URL: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(IngestError::Unsupported(
            "feed URL must be http or https".into(),
        ));
    }
    if parsed.host_str().is_none() {
        return Err(IngestError::Unsupported("feed URL needs a host".into()));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(IngestError::Unsupported(
            "feed URL must not contain credentials".into(),
        ));
    }
    Ok(())
}

/// Fetch and parse one feed (2 MiB cap).
pub async fn fetch_feed(url: &str) -> Result<Vec<FeedEntry>, IngestError> {
    validate_feed_url(url)?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    let response = client
        .get(url.trim())
        .header(
            "User-Agent",
            "scholara/0.1 (+https://github.com/Zul-Qarnain/scholara)",
        )
        .header(
            "Accept",
            "application/rss+xml, application/atom+xml, text/xml",
        )
        .send()
        .await?
        .error_for_status()?;
    let bytes = response.bytes().await?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(IngestError::Unsupported("feed is larger than 2 MiB".into()));
    }
    Ok(parse_feed(&String::from_utf8_lossy(&bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rss_and_atom() {
        let rss = r#"<?xml version="1.0"?><rss><channel><title>Example</title>
        <item><title>Widgets &amp; Gadgets</title><link>https://example.org/10.1000/widgets</link>
        <guid>entry-1</guid><description><![CDATA[<p>A <b>fine</b> paper.</p>]]></description>
        <dc:creator>Doe, Jane</dc:creator><pubDate>Mon, 01 Jan 2024 00:00:00 GMT</pubDate></item>
        <item><title>Second</title><link>https://arxiv.org/abs/1706.03762</link></item>
        </channel></rss>"#;
        let entries = parse_feed(rss);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].key, "entry-1");
        assert_eq!(entries[0].title, "Widgets & Gadgets");
        assert_eq!(entries[0].summary.as_deref(), Some("A fine paper."));
        assert_eq!(entries[0].author.as_deref(), Some("Doe, Jane"));
        assert_eq!(entries[0].doi.as_deref(), Some("10.1000/widgets"));
        assert_eq!(entries[1].arxiv_id.as_deref(), Some("1706.03762"));

        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry>
        <title>Atom Paper</title><link href="https://example.org/paper"/>
        <id>urn:example:1</id><summary>Short.</summary>
        <author><name>Smith, John</name></author><published>2024-02-03T00:00:00Z</published>
        </entry></feed>"#;
        let entries = parse_feed(atom);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].link.as_deref(),
            Some("https://example.org/paper")
        );
        assert_eq!(entries[0].author.as_deref(), Some("Smith, John"));
        assert!(validate_feed_url("https://user:pass@example.org/feed").is_err());
        assert!(validate_feed_url("file:///tmp/feed.xml").is_err());
        assert!(validate_feed_url("https://example.org/feed.xml").is_ok());
    }
}
