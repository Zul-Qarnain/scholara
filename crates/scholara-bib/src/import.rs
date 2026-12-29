//! Importers for BibTeX and RIS.
//!
//! Both parsers are hand-written, tolerant of the shapes real exporters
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
