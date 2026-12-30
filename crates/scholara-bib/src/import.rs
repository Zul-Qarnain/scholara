//! Importers for BibTeX, RIS, CSL-JSON and CSV.
//!
//! The BibTeX/RIS/CSV parsers are hand-written, tolerant of the shapes real exporters
//! produce (nested braces, quoted values, `and`-joined authors, RIS
//! continuation lines) and strict about structure: malformed input is a
//! [`BibError::Parse`], never a panic and never a half-built item. The
//! rich bibliographic fields (container, volume/issue/pages, publisher,
//! ISBN/ISSN/edition, arXiv/PMID) are kept alongside the core fields.

use scholara_models::{Creator, Item, ItemType};

use crate::BibError;

fn parse_err(msg: impl Into<String>) -> BibError {
    BibError::Parse(msg.into())
}

/// First plausible 4-digit year in a string ("2024", "2024-03-15", "Mar 2024").
fn extract_year(s: &str) -> Option<i32> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if bytes[i..i + 4].iter().all(u8::is_ascii_digit) {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_digit();
            let after_ok = i + 4 == bytes.len() || !bytes[i + 4].is_ascii_digit();
            if before_ok
                && after_ok
                && let Ok(y) = s[i..i + 4].parse::<i32>()
            {
                return Some(y);
            }
        }
        i += 1;
    }
    None
}

/// "Family, Given" or "Given … Family" or a single name.
fn parse_creator(raw: &str, role: &str, id: String) -> Option<Creator> {
    let name = raw.trim().trim_matches(['{', '}']).trim();
    if name.is_empty() || name.eq_ignore_ascii_case("others") {
        return None;
    }
    let (family, given) = match name.split_once(',') {
        // "Family, Given" — a second comma ("Family, Jr, Given") keeps
        // everything after the first comma as the given part.
        Some((f, g)) => (
            f.trim().to_string(),
            g.trim().trim_start_matches(',').trim().to_string(),
        ),
        None => match name.rsplit_once(char::is_whitespace) {
            Some((g, f)) => (f.trim().to_string(), g.trim().to_string()),
            None => (name.to_string(), String::new()),
        },
    };
    Some(Creator {
        id,
        given_name: given,
        family_name: family,
        role: role.to_string(),
    })
}

/// The rich bibliographic fields both formats can carry.
#[derive(Default)]
struct Rich {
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

fn clean(v: Option<String>) -> Option<String> {
    v.filter(|x| !x.trim().is_empty())
}

/// Build an item from the fields both formats share.
#[allow(clippy::too_many_arguments)]
fn build_item(
    item_type: ItemType,
    title: &str,
    authors: &[String],
    editors: &[String],
    year: Option<i32>,
    date: Option<String>,
    doi: Option<String>,
    url: Option<String>,
    abstract_text: Option<String>,
    tags: Vec<String>,
    rich: Rich,
    now_millis: i64,
) -> Result<Item, BibError> {
    let mut item = Item::new(item_type, title.trim(), now_millis)
        .map_err(|_| parse_err("record has no title"))?;
    item.year = year.or_else(|| date.as_deref().and_then(extract_year));
    item.date = date;
    item.doi = doi.filter(|d| !d.trim().is_empty());
    item.url = url.filter(|u| !u.trim().is_empty());
    item.abstract_text = abstract_text.filter(|a| !a.trim().is_empty());
    item.container_title = clean(rich.container_title);
    item.volume = clean(rich.volume);
    item.issue = clean(rich.issue);
    item.pages = clean(rich.pages);
    item.publisher = clean(rich.publisher);
    item.isbn = clean(rich.isbn);
    item.issn = clean(rich.issn);
    item.edition = clean(rich.edition);
    item.arxiv_id = clean(rich.arxiv_id);
    item.pmid = clean(rich.pmid);
    item.tags = tags;
    for (i, raw) in authors.iter().enumerate() {
        if let Some(c) = parse_creator(raw, "author", format!("{}-c{i}", item.id)) {
            item.creators.push(c);
        }
    }
    let base = authors.len();
    for (i, raw) in editors.iter().enumerate() {
        if let Some(c) = parse_creator(raw, "editor", format!("{}-c{}", item.id, base + i)) {
            item.creators.push(c);
        }
    }
    Ok(item)
}

// ---------------------------------------------------------------- BibTeX

/// Undo [`crate::export::bibtex_escape`] plus the common LaTeX-isms other
/// exporters emit (protective braces, `\&`, `--` stays as-is).
fn bibtex_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let rest: String = chars.clone().collect();
                let mut consumed = None;
                for (cmd, replacement) in [
                    ("textbackslash{}", "\\"),
                    ("textasciitilde{}", "~"),
                    ("textasciicircum{}", "^"),
                ] {
                    if rest.starts_with(cmd) {
                        consumed = Some((cmd.len(), replacement));
                        break;
                    }
                }
                if let Some((n, replacement)) = consumed {
                    for _ in 0..n {
                        chars.next();
                    }
                    out.push_str(replacement);
                } else if let Some(&next) = chars.peek() {
                    // \& \% \$ \# \_ \{ \} and friends: keep the char.
                    // Accent commands (\'e) keep the letter, drop the mark.
                    chars.next();
                    // Accent marks are dropped; everything else is kept.
                    if !"\"'`^~=.".contains(next) {
                        out.push(next);
                    }
                }
            }
            // Protective braces carry no text of their own.
            '{' | '}' => {}
            _ => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Split an author field on top-level ` and ` (brace depth zero).
fn split_authors(value: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ if depth == 0 && value[i..].to_lowercase().starts_with(" and ") => {
                parts.push(value[start..i].to_string());
                i += 5;
                start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(value[start..].to_string());
    parts
        .into_iter()
        .map(|p| bibtex_unescape(p.trim()))
        .filter(|p| !p.is_empty())
        .collect()
}

fn bibtex_item_type(t: &str) -> ItemType {
    match t.to_ascii_lowercase().as_str() {
        "article" => ItemType::JournalArticle,
        "inproceedings" | "conference" => ItemType::ConferencePaper,
        "book" => ItemType::Book,
        "inbook" | "incollection" => ItemType::BookSection,
        "phdthesis" | "mastersthesis" | "thesis" => ItemType::Thesis,
        "techreport" | "report" => ItemType::Report,
        "misc" | "online" | "unpublished" => ItemType::Preprint,
        other => ItemType::Other(other.to_string()),
    }
}

/// Read one BibTeX value starting at `pos`: `{…}` (nested), `"…"`, or a
/// bare token (number / macro name). Returns the raw inner text and the
/// position just past the value.
fn read_bibtex_value(chars: &[char], mut pos: usize) -> Result<(String, usize), BibError> {
    while pos < chars.len() && chars[pos].is_whitespace() {
        pos += 1;
    }
    if pos >= chars.len() {
        return Err(parse_err("unexpected end of BibTeX entry"));
    }
    match chars[pos] {
        '{' => {
            let mut depth = 0i32;
            let start = pos + 1;
            let mut i = pos;
            while i < chars.len() {
                match chars[i] {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Ok((chars[start..i].iter().collect(), i + 1));
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            Err(parse_err("unbalanced braces in BibTeX value"))
        }
        '"' => {
            let mut depth = 0i32;
            let start = pos + 1;
            let mut i = pos + 1;
            while i < chars.len() {
                match chars[i] {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    '"' if depth == 0 => {
                        return Ok((chars[start..i].iter().collect(), i + 1));
                    }
                    _ => {}
                }
                i += 1;
            }
            Err(parse_err("unterminated quoted BibTeX value"))
        }
        _ => {
            let start = pos;
            while pos < chars.len() && !matches!(chars[pos], ',' | '}' | '#') {
                pos += 1;
            }
            let token: String = chars[start..pos].iter().collect();
            let token = token.trim().to_string();
            if token.is_empty() {
                return Err(parse_err("missing BibTeX field value"));
            }
            Ok((token, pos))
        }
    }
}

/// Parse a BibTeX document into items.
///
/// `@comment`, `@preamble` and `@string` blocks are skipped (macros are
/// not expanded; a field referencing one keeps the macro name as text).
/// An entry without a title, or unbalanced braces anywhere, is an error.
pub fn import_bibtex(input: &str, now_millis: i64) -> Result<Vec<Item>, BibError> {
    let chars: Vec<char> = input.chars().collect();
    let mut items = Vec::new();
    let mut pos = 0;
    while pos < chars.len() {
        if chars[pos] != '@' {
            pos += 1;
            continue;
        }
        // Entry type.
        let mut i = pos + 1;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let type_start = i;
        while i < chars.len() && chars[i].is_ascii_alphabetic() {
            i += 1;
        }
        if i == type_start {
            return Err(parse_err(format!(
                "expected entry type after '@' at offset {pos}"
            )));
        }
        let entry_type: String = chars[type_start..i].iter().collect();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || !matches!(chars[i], '{' | '(') {
            return Err(parse_err(format!(
                "expected '{{' after @{entry_type} at offset {pos}"
            )));
        }
        let close = if chars[i] == '{' { '}' } else { ')' };
        i += 1;
        if matches!(
            entry_type.to_ascii_lowercase().as_str(),
            "comment" | "preamble" | "string"
        ) {
            // Skip the balanced block.
            let open = if close == '}' { '{' } else { '(' };
            let mut depth = 1i32;
            while i < chars.len() && depth > 0 {
                if chars[i] == open {
                    depth += 1;
                } else if chars[i] == close {
                    depth -= 1;
                }
                i += 1;
            }
            if depth != 0 {
                return Err(parse_err(format!("unbalanced @{entry_type} block")));
            }
            pos = i;
            continue;
        }
        // Citation key, up to the first comma.
        while i < chars.len() && chars[i] != ',' && chars[i] != close {
            i += 1;
        }
        if i >= chars.len() {
            return Err(parse_err(format!("unterminated @{entry_type} entry")));
        }
        let mut fields: Vec<(String, String)> = Vec::new();
        if chars[i] == ',' {
            i += 1;
            loop {
                while i < chars.len() && (chars[i].is_whitespace() || chars[i] == ',') {
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(parse_err(format!("unterminated @{entry_type} entry")));
                }
                if chars[i] == close {
                    i += 1;
                    break;
                }
                let name_start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '_' | '-'))
                {
                    i += 1;
                }
                if i == name_start {
                    return Err(parse_err(format!(
                        "expected field name in @{entry_type} at offset {i}"
                    )));
                }
                let name: String = chars[name_start..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_lowercase();
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
                if i >= chars.len() || chars[i] != '=' {
                    return Err(parse_err(format!("expected '=' after field '{name}'")));
                }
                i += 1;
                // Values may be concatenated with '#': keep every part.
                let mut value = String::new();
                loop {
                    let (part, next) = read_bibtex_value(&chars, i)?;
                    value.push_str(&part);
                    i = next;
                    let mut j = i;
                    while j < chars.len() && chars[j].is_whitespace() {
                        j += 1;
                    }
                    if j < chars.len() && chars[j] == '#' {
                        i = j + 1;
                    } else {
                        break;
                    }
                }
                fields.push((name, value));
            }
        } else {
            i += 1; // entry with a key and no fields
        }
        pos = i;

        let get = |name: &str| {
            fields
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| bibtex_unescape(v))
        };
        let title = get("title").unwrap_or_default();
        if title.is_empty() {
            return Err(parse_err(format!("@{entry_type} entry has no title")));
        }
        let authors = fields
            .iter()
            .find(|(n, _)| n == "author")
            .map(|(_, v)| split_authors(v))
            .unwrap_or_default();
        let editors = fields
            .iter()
            .find(|(n, _)| n == "editor")
            .map(|(_, v)| split_authors(v))
            .unwrap_or_default();
        let tags = get("keywords")
            .map(|k| {
                k.split([',', ';'])
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        items.push(build_item(
            bibtex_item_type(&entry_type),
            &title,
            &authors,
            &editors,
            get("year").as_deref().and_then(extract_year),
            get("date"),
            get("doi"),
            get("url"),
            get("abstract"),
            tags,
            Rich {
                container_title: get("journal")
                    .or_else(|| get("booktitle"))
                    .or_else(|| get("journaltitle"))
                    .or_else(|| get("series")),
                volume: get("volume"),
                issue: get("number").or_else(|| get("issue")),
                pages: get("pages"),
                publisher: get("publisher"),
                isbn: get("isbn"),
                issn: get("issn"),
                edition: get("edition"),
                arxiv_id: get("eprint").filter(|_| {
                    get("archiveprefix").is_none_or(|a| a.eq_ignore_ascii_case("arxiv"))
                }),
                pmid: get("pmid"),
            },
            now_millis,
        )?);
    }
    if items.is_empty() && !input.trim().is_empty() {
        return Err(parse_err("no BibTeX entries found"));
    }
    Ok(items)
}

// ------------------------------------------------------------------- RIS

fn ris_item_type(t: &str) -> ItemType {
    match t.trim().to_ascii_uppercase().as_str() {
        "JOUR" | "EJOUR" | "MGZN" => ItemType::JournalArticle,
        "CONF" | "CPAPER" => ItemType::ConferencePaper,
        "BOOK" | "EDBOOK" => ItemType::Book,
        "CHAP" => ItemType::BookSection,
        "THES" => ItemType::Thesis,
        "RPRT" => ItemType::Report,
        "ELEC" | "WEB" => ItemType::WebPage,
        "GEN" | "UNPB" => ItemType::Preprint,
        other => ItemType::Other(other.to_ascii_lowercase()),
    }
}

/// One RIS record being accumulated.
#[derive(Default)]
struct RisRecord {
    ty: Option<String>,
    title: Option<String>,
    authors: Vec<String>,
    editors: Vec<String>,
    year: Option<i32>,
    date: Option<String>,
    doi: Option<String>,
    url: Option<String>,
    abstract_text: Option<String>,
    tags: Vec<String>,
    rich: Rich,
    start_page: Option<String>,
    end_page: Option<String>,
}

impl RisRecord {
    fn finish(self, now_millis: i64) -> Result<Item, BibError> {
        let ty = self.ty.ok_or_else(|| parse_err("RIS record has no TY"))?;
        let title = self.title.unwrap_or_default();
        if title.trim().is_empty() {
            return Err(parse_err("RIS record has no title (TI)"));
        }
        build_item(
            ris_item_type(&ty),
            &title,
            &self.authors,
            &self.editors,
            self.year,
            self.date,
            self.doi,
            self.url,
            self.abstract_text,
            self.tags,
            Rich {
                pages: match (self.start_page, self.end_page) {
                    (Some(sp), Some(ep)) => Some(format!("{sp}-{ep}")),
                    (Some(sp), None) => Some(sp),
                    (None, Some(ep)) => Some(ep),
                    (None, None) => self.rich.pages,
                },
                ..self.rich
            },
            now_millis,
        )
    }
}

/// Parse an RIS document into items.
///
/// Records run `TY  - …` to `ER  - `; a final record missing `ER` is
/// still accepted, but a field line outside any record, a record with
/// no title, or input with no records at all is an error. Lines that do
/// not look like `XX  - value` continue the previous field (wrapped
/// abstracts). `T1`/`A1`/`Y1`/`N2` are read as title/author/date/abstract
/// aliases.
pub fn import_ris(input: &str, now_millis: i64) -> Result<Vec<Item>, BibError> {
    let mut items = Vec::new();
    let mut current: Option<RisRecord> = None;
    // Which field a continuation line extends: (tag) of the last line.
    let mut last_tag: Option<String> = None;

    let apply = |rec: &mut RisRecord, tag: &str, value: &str| match tag {
        "TI" | "T1" => rec.title = Some(value.to_string()),
        "AU" | "A1" => rec.authors.push(value.to_string()),
        "ED" | "A2" => rec.editors.push(value.to_string()),
        "PY" => rec.year = extract_year(value),
        "Y1" | "DA" => {
            rec.date = Some(value.to_string());
            if rec.year.is_none() {
                rec.year = extract_year(value);
            }
        }
        "DO" => rec.doi = Some(value.to_string()),
        "UR" => rec.url = Some(value.to_string()),
        "AB" | "N2" => rec.abstract_text = Some(value.to_string()),
        "KW" => rec.tags.push(value.to_string()),
        "JO" | "JF" | "T2" | "JA" => rec.rich.container_title = Some(value.to_string()),
        "VL" => rec.rich.volume = Some(value.to_string()),
        "IS" => rec.rich.issue = Some(value.to_string()),
        "SP" => rec.start_page = Some(value.to_string()),
        "EP" => rec.end_page = Some(value.to_string()),
        "PB" => rec.rich.publisher = Some(value.to_string()),
        "ET" => rec.rich.edition = Some(value.to_string()),
        "SN" => {
            // RIS uses SN for both ISBN and ISSN; length tells them apart
            // (ISBN-10/13 vs 8-character ISSN).
            let digits = value.chars().filter(|c| c.is_ascii_alphanumeric()).count();
            if digits >= 10 {
                rec.rich.isbn = Some(value.to_string());
            } else {
                rec.rich.issn = Some(value.to_string());
            }
        }
        "AN" if value.chars().all(|c| c.is_ascii_digit()) && !value.is_empty() => {
            rec.rich.pmid = Some(value.to_string());
        }
        _ => {}
    };

    for (lineno, raw_line) in input.lines().enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        // A field line is `XX  - value` (two tag chars, two spaces,
        // hyphen, space). Some exporters use a single space; accept both.
        let tag_value = {
            let b = line.as_bytes();
            if b.len() >= 5
                && b[0].is_ascii_alphanumeric()
                && b[1].is_ascii_alphanumeric()
                && &line[2..5] == "  -"
            {
                Some((&line[..2], line[5..].trim_start()))
            } else if b.len() >= 4
                && b[0].is_ascii_alphanumeric()
                && b[1].is_ascii_alphanumeric()
                && &line[2..4] == " -"
            {
                Some((&line[..2], line[4..].trim_start()))
            } else {
                None
            }
        };
        match tag_value {
            Some(("TY", value)) => {
                if let Some(rec) = current.take() {
                    // Previous record never closed with ER: keep it only
                    // if it was complete, else surface the error.
                    items.push(rec.finish(now_millis)?);
                }
                current = Some(RisRecord {
                    ty: Some(value.trim().to_string()),
                    ..Default::default()
                });
                last_tag = Some("TY".into());
            }
            Some(("ER", _)) => {
                let rec = current
                    .take()
                    .ok_or_else(|| parse_err(format!("ER without TY at line {}", lineno + 1)))?;
                items.push(rec.finish(now_millis)?);
                last_tag = None;
            }
            Some((tag, value)) => {
                let rec = current.as_mut().ok_or_else(|| {
                    parse_err(format!(
                        "RIS field {tag} before any TY at line {}",
                        lineno + 1
                    ))
                })?;
                apply(rec, tag, value.trim());
                last_tag = Some(tag.to_string());
            }
            None => {
                // Continuation of the previous field's value.
                let (Some(rec), Some(tag)) = (current.as_mut(), last_tag.clone()) else {
                    return Err(parse_err(format!(
                        "not an RIS field line at line {}: {}",
                        lineno + 1,
                        line.trim()
                    )));
                };
                let extra = line.trim();
                match tag.as_str() {
                    "TI" | "T1" => {
                        if let Some(t) = &mut rec.title {
                            t.push(' ');
                            t.push_str(extra);
                        }
                    }
                    "AB" | "N2" => {
                        if let Some(a) = &mut rec.abstract_text {
                            a.push(' ');
                            a.push_str(extra);
                        }
                    }
                    _ => {
                        return Err(parse_err(format!(
                            "not an RIS field line at line {}: {}",
                            lineno + 1,
                            line.trim()
                        )));
                    }
                }
            }
        }
    }
    if let Some(rec) = current.take() {
        items.push(rec.finish(now_millis)?);
    }
    if items.is_empty() && !input.trim().is_empty() {
        return Err(parse_err("no RIS records found"));
    }
    Ok(items)
}

// ------------------------------------------------- shared import outcome

/// Result of a CSL-JSON or CSV import: the items that parsed, one
/// message per malformed record that was skipped (a bad row never
/// sinks the whole file), and how many records were dropped as
/// duplicates of an earlier record in the same file.
#[derive(Debug, Default)]
pub struct ImportOutcome {
    pub items: Vec<Item>,
    pub errors: Vec<String>,
    pub duplicates_skipped: usize,
}

fn normalise_doi(doi: &str) -> String {
    let mut out = doi.trim().to_ascii_lowercase();
    for prefix in [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "doi:",
    ] {
        if let Some(rest) = out.strip_prefix(prefix) {
            out = rest.to_string();
            break;
        }
    }
    out.trim().to_string()
}

fn normalise_isbn(isbn: &str) -> String {
    isbn.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn normalise_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut pending_space = false;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.extend(ch.to_lowercase());
        } else {
            pending_space = true;
        }
    }
    out
}

/// Drop later records that duplicate an earlier one in the same file,
/// matched by DOI, then ISBN, then normalised title — the same keys
/// (and the same skip-the-copy behaviour) the library-wide duplicate
/// check uses, so importing a file twice, or a file that lists a
/// paper twice, never creates a second copy.
fn dedupe_within_file(items: Vec<Item>) -> (Vec<Item>, usize) {
    let mut seen_doi = std::collections::HashSet::new();
    let mut seen_isbn = std::collections::HashSet::new();
    let mut seen_title = std::collections::HashSet::new();
    let mut kept = Vec::with_capacity(items.len());
    let mut skipped = 0;
    for item in items {
        let doi = item.doi.as_deref().map(normalise_doi).unwrap_or_default();
        let isbn = item.isbn.as_deref().map(normalise_isbn).unwrap_or_default();
        let title = normalise_title(&item.title);
        let duplicate = (!doi.is_empty() && seen_doi.contains(&doi))
            || (!isbn.is_empty() && seen_isbn.contains(&isbn))
            || (!title.is_empty() && seen_title.contains(&title));
        if duplicate {
            skipped += 1;
            continue;
        }
        if !doi.is_empty() {
            seen_doi.insert(doi);
        }
        if !isbn.is_empty() {
            seen_isbn.insert(isbn);
        }
        if !title.is_empty() {
            seen_title.insert(title);
        }
        kept.push(item);
    }
    (kept, skipped)
}

fn split_tags(raw: &str) -> Vec<String> {
    // Our own exports join tags with "; " (CSV) or ", " (CSL keyword).
    // Prefer ';' / '|' when present so a tag may itself contain a comma.
    let separators: &[char] = if raw.contains([';', '|']) {
        &[';', '|']
    } else {
        &[',']
    };
    let mut tags: Vec<String> = Vec::new();
    for tag in raw.split(separators) {
        let tag = tag.trim().to_string();
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags
}

// -------------------------------------------------------------- CSL-JSON

fn csl_item_type(t: &str) -> ItemType {
    match t.trim().to_ascii_lowercase().as_str() {
        "article-journal" | "article-magazine" | "article-newspaper" => ItemType::JournalArticle,
        "paper-conference" => ItemType::ConferencePaper,
        "book" => ItemType::Book,
        "chapter" => ItemType::BookSection,
        "thesis" => ItemType::Thesis,
        "report" => ItemType::Report,
        "webpage" | "post" | "post-weblog" => ItemType::WebPage,
        // Our own export writes preprints as plain "article".
        "article" => ItemType::Preprint,
        other => ItemType::Other(other.to_string()),
    }
}

/// A CSL field that may be a string or a number (`"volume": 12`).
fn csl_text(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<String> {
    match obj.get(key) {
        Some(serde_json::Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn csl_creators(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    role: &str,
    item_id: &str,
    start: usize,
) -> Vec<Creator> {
    let Some(people) = obj.get(key).and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for person in people {
        let Some(person) = person.as_object() else {
            continue;
        };
        let family = csl_text(person, "family").unwrap_or_default();
        let given = csl_text(person, "given").unwrap_or_default();
        let creator = if !family.is_empty() || !given.is_empty() {
            Some(Creator {
                id: format!("{item_id}-c{}", start + out.len()),
                given_name: given,
                family_name: family,
                role: role.to_string(),
            })
        } else if let Some(literal) =
            csl_text(person, "literal").or_else(|| csl_text(person, "name"))
        {
            parse_creator(&literal, role, format!("{item_id}-c{}", start + out.len()))
        } else {
            None
        };
        if let Some(creator) = creator {
            out.push(creator);
        }
    }
    out
}

/// `(year, date)` from a CSL `issued` value: `date-parts` first
/// (`[[2024, 3, 15]]` -> `2024-03-15`; a bare year keeps no date
/// string, matching our export), then a `literal`/`raw` string.
fn csl_issued(obj: &serde_json::Map<String, serde_json::Value>) -> (Option<i32>, Option<String>) {
    if let Some(issued) = obj.get("issued").and_then(serde_json::Value::as_object) {
        if let Some(first) = issued
            .get("date-parts")
            .and_then(serde_json::Value::as_array)
            .and_then(|ranges| ranges.first())
            .and_then(serde_json::Value::as_array)
        {
            let parts: Vec<i64> = first
                .iter()
                .filter_map(|p| {
                    p.as_i64()
                        .or_else(|| p.as_str().and_then(|s| s.trim().parse().ok()))
                })
                .collect();
            if let Some(&year) = parts.first() {
                let date = match parts.as_slice() {
                    [y, m, d, ..] if (1..=12).contains(m) && (1..=31).contains(d) => {
                        Some(format!("{y:04}-{m:02}-{d:02}"))
                    }
                    [y, m] if (1..=12).contains(m) => Some(format!("{y:04}-{m:02}")),
                    _ => None,
                };
                return (i32::try_from(year).ok(), date);
            }
        }
        for key in ["literal", "raw"] {
            if let Some(raw) = csl_text(issued, key) {
                let year = extract_year(&raw);
                // Keep an ISO-looking literal as the date; prose like
                // "March 2024" contributes only its year.
                let date = raw
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit())
                    .then_some(raw);
                return (year, date);
            }
        }
    }
    // Some producers emit a bare top-level year instead.
    let year = csl_text(obj, "year").as_deref().and_then(extract_year);
    (year, None)
}

/// Parse a CSL-JSON document (an array of CSL items, as our own
/// exporter and other reference managers write) into items.
///
/// A document that is not a JSON array is an error; a record with no
/// title is reported in [`ImportOutcome::errors`] and skipped, and
/// duplicates within the file are skipped by DOI/ISBN/title.
pub fn import_csl_json(input: &str, now_millis: i64) -> Result<ImportOutcome, BibError> {
    if input.trim().is_empty() {
        return Ok(ImportOutcome::default());
    }
    let value: serde_json::Value =
        serde_json::from_str(input).map_err(|e| parse_err(format!("CSL-JSON: {e}")))?;
    let records = value
        .as_array()
        .ok_or_else(|| parse_err("CSL-JSON: expected an array of items"))?;
    let mut outcome = ImportOutcome::default();
    let mut items = Vec::new();
    for (index, record) in records.iter().enumerate() {
        let Some(obj) = record.as_object() else {
            outcome
                .errors
                .push(format!("record {}: not a CSL item object", index + 1));
            continue;
        };
        let title = csl_text(obj, "title").unwrap_or_default();
        if title.is_empty() {
            outcome
                .errors
                .push(format!("record {}: no title", index + 1));
            continue;
        }
        let (year, date) = csl_issued(obj);
        let tags = match obj.get("keyword") {
            Some(serde_json::Value::String(s)) => split_tags(s),
            Some(serde_json::Value::Array(list)) => list
                .iter()
                .filter_map(serde_json::Value::as_str)
                .flat_map(split_tags)
                .collect(),
            _ => Vec::new(),
        };
        // Our export carries arXiv as archive + archive_location.
        let arxiv_id = csl_text(obj, "archive_location").filter(|_| {
            csl_text(obj, "archive").is_none_or(|a| a.to_ascii_lowercase().contains("arxiv"))
        });
        let mut item = build_item(
            csl_item_type(&csl_text(obj, "type").unwrap_or_default()),
            &title,
            &[],
            &[],
            year,
            date,
            csl_text(obj, "DOI").or_else(|| csl_text(obj, "doi")),
            csl_text(obj, "URL").or_else(|| csl_text(obj, "url")),
            csl_text(obj, "abstract"),
            tags,
            Rich {
                container_title: csl_text(obj, "container-title")
                    .or_else(|| csl_text(obj, "collection-title")),
                volume: csl_text(obj, "volume"),
                issue: csl_text(obj, "issue"),
                pages: csl_text(obj, "page").or_else(|| csl_text(obj, "pages")),
                publisher: csl_text(obj, "publisher"),
                isbn: csl_text(obj, "ISBN").or_else(|| csl_text(obj, "isbn")),
                issn: csl_text(obj, "ISSN").or_else(|| csl_text(obj, "issn")),
                edition: csl_text(obj, "edition"),
                arxiv_id,
                pmid: csl_text(obj, "PMID").or_else(|| csl_text(obj, "pmid")),
            },
            now_millis,
        )?;
        item.creators = csl_creators(obj, "author", "author", &item.id.clone(), 0);
        let editors = csl_creators(
            obj,
            "editor",
            "editor",
            &item.id.clone(),
            item.creators.len(),
        );
        item.creators.extend(editors);
        items.push(item);
    }
    let (items, duplicates_skipped) = dedupe_within_file(items);
    outcome.items = items;
    outcome.duplicates_skipped = duplicates_skipped;
    Ok(outcome)
}

// ------------------------------------------------------------------- CSV

/// Split a CSV document into records of fields (RFC 4180: quoted
/// fields may hold commas, doubled quotes and newlines; CRLF or LF
/// endings; a UTF-8 BOM is tolerated). An unterminated quoted field
/// is an error naming the record it started in — everything before
/// it still parses, so the caller can import the good rows.
fn parse_csv_records(input: &str) -> (Vec<Vec<String>>, Option<String>) {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let chars: Vec<char> = input.chars().collect();
    let mut records = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut quoted_field = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_quotes {
            if c == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    field.push('"');
                    i += 2;
                } else {
                    in_quotes = false;
                    i += 1;
                }
            } else {
                field.push(c);
                i += 1;
            }
            continue;
        }
        match c {
            '"' if field.is_empty() && !quoted_field => {
                in_quotes = true;
                quoted_field = true;
                i += 1;
            }
            ',' => {
                record.push(std::mem::take(&mut field));
                quoted_field = false;
                i += 1;
            }
            '\r' | '\n' => {
                if c == '\r' && chars.get(i + 1) == Some(&'\n') {
                    i += 1;
                }
                i += 1;
                record.push(std::mem::take(&mut field));
                quoted_field = false;
                records.push(std::mem::take(&mut record));
            }
            _ => {
                field.push(c);
                i += 1;
            }
        }
    }
    if in_quotes {
        let record_no = records.len() + 1;
        return (
            records,
            Some(format!("record {record_no}: unterminated quoted field")),
        );
    }
    if !field.is_empty() || !record.is_empty() || quoted_field {
        record.push(field);
        records.push(record);
    }
    (records, None)
}

/// Header name -> canonical field. Our own export headers map to
/// themselves; common variants from other tools map onto them.
fn csv_canonical_header(raw: &str) -> Option<&'static str> {
    let name: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    let name = name.trim_matches('_');
    Some(match name {
        "type" | "item_type" | "publication_type" | "reference_type" => "type",
        "title" | "item_title" => "title",
        "authors" | "author" | "creators" | "creator" | "author_names" => "authors",
        "editors" | "editor" => "editors",
        "year" | "publication_year" | "published_year" => "year",
        "date" | "publication_date" | "published" | "issued" => "date",
        "container_title" | "journal" | "journal_title" | "publication" | "publication_title"
        | "book_title" | "proceedings" | "proceedings_title" | "series" => "container_title",
        "volume" => "volume",
        "issue" | "number" => "issue",
        "pages" | "page" | "page_range" => "pages",
        "first_page" | "start_page" => "first_page",
        "last_page" | "end_page" => "last_page",
        "publisher" => "publisher",
        "isbn" => "isbn",
        "issn" => "issn",
        "edition" => "edition",
        "doi" => "doi",
        "arxiv_id" | "arxiv" | "eprint" => "arxiv_id",
        "pmid" | "pubmed_id" => "pmid",
        "url" | "link" => "url",
        "abstract" | "abstract_text" | "abstract_note" | "summary" => "abstract",
        "tags" | "tag" | "keywords" | "keyword" => "tags",
        "collections" | "collection" | "collection_ids" => "collections",
        // "id" (our export's item ULID) and anything unknown are
        // ignored: imported items always get fresh ids.
        _ => return None,
    })
}

fn csv_item_type(t: &str) -> ItemType {
    let key = t.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    match key.as_str() {
        // Our own export writes ItemType::as_str().
        "journal_article" | "article_journal" | "article" => ItemType::JournalArticle,
        "conference_paper" | "paper_conference" | "inproceedings" | "conference" => {
            ItemType::ConferencePaper
        }
        "book" => ItemType::Book,
        "book_section" | "chapter" | "inbook" | "incollection" => ItemType::BookSection,
        "thesis" | "phdthesis" | "mastersthesis" => ItemType::Thesis,
        "report" | "techreport" => ItemType::Report,
        "web_page" | "webpage" | "website" => ItemType::WebPage,
        "preprint" => ItemType::Preprint,
        "attachment" => ItemType::Attachment,
        "note" => ItemType::Note,
        "" => ItemType::Other("document".to_string()),
        other => ItemType::Other(other.strip_prefix("other:").unwrap_or(other).to_string()),
    }
}

/// Creator list from one CSV cell: our export joins `Family, Given`
/// with `; `; other tools use `|` or BibTeX-style ` and `.
fn split_creators(raw: &str) -> Vec<String> {
    let parts: Vec<&str> = if raw.contains(';') {
        raw.split(';').collect()
    } else if raw.contains('|') {
        raw.split('|').collect()
    } else if raw.to_ascii_lowercase().contains(" and ") {
        // Split case-insensitively on " and " without allocating a
        // lowercased copy of the whole cell per split point.
        let lower = raw.to_ascii_lowercase();
        let mut out = Vec::new();
        let mut start = 0;
        while let Some(at) = lower[start..].find(" and ") {
            out.push(&raw[start..start + at]);
            start += at + 5;
        }
        out.push(&raw[start..]);
        out
    } else {
        vec![raw]
    };
    parts
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// Parse a CSV document into items. The header row must name a
/// `title` column (aliases above); our own export round-trips.
/// Malformed rows (wrong field count, no title) are reported in
/// [`ImportOutcome::errors`] with their record number and skipped —
/// never fatal. Duplicates within the file are skipped by
/// DOI/ISBN/title. The `collections` column is carried as collection
/// ids; the caller drops ids its library does not know.
pub fn import_csv(input: &str, now_millis: i64) -> Result<ImportOutcome, BibError> {
    if input.trim().is_empty() {
        return Ok(ImportOutcome::default());
    }
    let (records, tail_error) = parse_csv_records(input);
    let mut outcome = ImportOutcome::default();
    if let Some(error) = tail_error {
        outcome.errors.push(error);
    }
    let Some((header, rows)) = records.split_first() else {
        return Ok(outcome);
    };
    let columns: Vec<Option<&'static str>> =
        header.iter().map(|h| csv_canonical_header(h)).collect();
    if !columns.contains(&Some("title")) {
        return Err(parse_err("CSV: no title column in the header row"));
    }
    let mut items = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let record_no = index + 2; // header is record 1
        if row.iter().all(|f| f.trim().is_empty()) {
            continue;
        }
        if row.len() != header.len() {
            outcome.errors.push(format!(
                "record {record_no}: {} fields, expected {}",
                row.len(),
                header.len()
            ));
            continue;
        }
        let get = |name: &str| -> Option<String> {
            columns
                .iter()
                .position(|c| *c == Some(name))
                .map(|at| row[at].trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let title = get("title").unwrap_or_default();
        if title.is_empty() {
            outcome.errors.push(format!("record {record_no}: no title"));
            continue;
        }
        let pages = get("pages").or_else(|| match (get("first_page"), get("last_page")) {
            (Some(first), Some(last)) => Some(format!("{first}-{last}")),
            (Some(first), None) => Some(first),
            (None, Some(last)) => Some(last),
            (None, None) => None,
        });
        let mut item = build_item(
            csv_item_type(&get("type").unwrap_or_default()),
            &title,
            &split_creators(&get("authors").unwrap_or_default()),
            &split_creators(&get("editors").unwrap_or_default()),
            get("year").as_deref().and_then(extract_year),
            get("date"),
            get("doi"),
            get("url"),
            get("abstract"),
            get("tags").map(|t| split_tags(&t)).unwrap_or_default(),
            Rich {
                container_title: get("container_title"),
                volume: get("volume"),
                issue: get("issue"),
                pages,
                publisher: get("publisher"),
                isbn: get("isbn"),
                issn: get("issn"),
                edition: get("edition"),
                arxiv_id: get("arxiv_id"),
                pmid: get("pmid"),
            },
            now_millis,
        )?;
        if let Some(collections) = get("collections") {
            item.collections = collections
                .split([';', '|'])
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .collect();
        }
        items.push(item);
    }
    let (items, duplicates_skipped) = dedupe_within_file(items);
    outcome.items = items;
    outcome.duplicates_skipped = duplicates_skipped;
    Ok(outcome)
}
