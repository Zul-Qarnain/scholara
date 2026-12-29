//! Exporters for the interchange formats: BibTeX, RIS, CSL-JSON and CSV.
//!
//! Every exporter writes only fields the [`Item`] model actually holds
//! (title, date/year, DOI, URL, abstract, creators, tags, collection ids).
//! There is no venue, volume, pages or publisher in the model, so none is
//! invented here.

use scholara_models::{Creator, Item, ItemType};

use crate::{BibError, cite_key};

/// Escape a value for a BibTeX field body.
pub(crate) fn bibtex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str(r"\textbackslash{}"),
            '&' => out.push_str(r"\&"),
            '%' => out.push_str(r"\%"),
            '$' => out.push_str(r"\$"),
            '#' => out.push_str(r"\#"),
            '_' => out.push_str(r"\_"),
            '{' => out.push_str(r"\{"),
            '}' => out.push_str(r"\}"),
            '~' => out.push_str(r"\textasciitilde{}"),
            '^' => out.push_str(r"\textasciicircum{}"),
            _ => out.push(c),
        }
    }
    out
}

fn bibtex_type(t: &ItemType) -> &'static str {
    match t {
        ItemType::JournalArticle => "article",
        ItemType::ConferencePaper => "inproceedings",
        ItemType::Book => "book",
        ItemType::BookSection => "inbook",
        ItemType::Thesis => "phdthesis",
        ItemType::Report => "techreport",
        ItemType::WebPage
        | ItemType::Preprint
        | ItemType::Attachment
        | ItemType::Note
        | ItemType::Other(_) => "misc",
    }
}

/// "Family, Given" (or just "Family" when no given name is known).
fn creator_name(c: &Creator) -> String {
    if c.given_name.trim().is_empty() {
        c.family_name.clone()
    } else if c.family_name.trim().is_empty() {
        c.given_name.clone()
    } else {
        format!("{}, {}", c.family_name, c.given_name)
    }
}

fn creators_with_role<'a>(item: &'a Item, role: &str) -> Vec<&'a Creator> {
    item.creators.iter().filter(|c| c.role == role).collect()
}

/// Everyone who is not an editor is exported as an author: the model only
/// distinguishes roles as free-form strings, and dropping a creator would
/// lose more than labelling them an author.
fn authors(item: &Item) -> Vec<&Creator> {
    item.creators
        .iter()
        .filter(|c| c.role != "editor")
        .collect()
}

/// Export items as a classic BibTeX document.
pub fn export_bibtex(items: &[Item]) -> Result<String, BibError> {
    let mut out = String::new();
    for item in items {
        out.push_str(&format!(
            "@{}{{{},\n",
            bibtex_type(&item.item_type),
            cite_key(item)
        ));
        let mut field = |name: &str, value: &str| {
            out.push_str(&format!("  {name} = {{{}}},\n", bibtex_escape(value)));
        };
        field("title", &item.title);
        let auth = authors(item);
        if !auth.is_empty() {
            let joined = auth
                .iter()
                .map(|c| creator_name(c))
                .collect::<Vec<_>>()
                .join(" and ");
            field("author", &joined);
        }
        let editors = creators_with_role(item, "editor");
        if !editors.is_empty() {
            let joined = editors
                .iter()
                .map(|c| creator_name(c))
                .collect::<Vec<_>>()
                .join(" and ");
            field("editor", &joined);
        }
        if let Some(year) = item.year {
            field("year", &year.to_string());
        }
        if let Some(date) = &item.date {
            field("date", date);
        }
        if let Some(doi) = &item.doi {
            field("doi", doi);
        }
        if let Some(url) = &item.url {
            field("url", url);
        }
        if let Some(abs) = &item.abstract_text {
            field("abstract", abs);
        }
        if !item.tags.is_empty() {
            field("keywords", &item.tags.join(", "));
        }
        out.push_str("}\n\n");
    }
    Ok(out)
}

fn ris_type(t: &ItemType) -> &'static str {
    match t {
        ItemType::JournalArticle => "JOUR",
        ItemType::ConferencePaper => "CONF",
        ItemType::Book => "BOOK",
        ItemType::BookSection => "CHAP",
        ItemType::Thesis => "THES",
        ItemType::Report => "RPRT",
        ItemType::WebPage => "ELEC",
        ItemType::Preprint | ItemType::Attachment | ItemType::Note | ItemType::Other(_) => "GEN",
    }
}

/// RIS is one tag per line, so embedded newlines collapse to spaces.
fn ris_value(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Export items in RIS format (`TY  - JOUR` … `ER  - ` records).
pub fn export_ris(items: &[Item]) -> Result<String, BibError> {
    let mut out = String::new();
    for item in items {
        out.push_str(&format!("TY  - {}\n", ris_type(&item.item_type)));
        out.push_str(&format!("TI  - {}\n", ris_value(&item.title)));
        for c in authors(item) {
            out.push_str(&format!("AU  - {}\n", ris_value(&creator_name(c))));
        }
        for c in creators_with_role(item, "editor") {
            out.push_str(&format!("ED  - {}\n", ris_value(&creator_name(c))));
        }
        if let Some(year) = item.year {
            out.push_str(&format!("PY  - {year}\n"));
        }
        if let Some(date) = &item.date {
            out.push_str(&format!("Y1  - {}\n", ris_value(date)));
        }
        if let Some(doi) = &item.doi {
            out.push_str(&format!("DO  - {}\n", ris_value(doi)));
        }
        if let Some(url) = &item.url {
            out.push_str(&format!("UR  - {}\n", ris_value(url)));
        }
        if let Some(abs) = &item.abstract_text {
            out.push_str(&format!("AB  - {}\n", ris_value(abs)));
        }
        for tag in &item.tags {
            out.push_str(&format!("KW  - {}\n", ris_value(tag)));
        }
        out.push_str("ER  - \n\n");
    }
    Ok(out)
}

fn csl_type(t: &ItemType) -> &'static str {
    match t {
        ItemType::JournalArticle => "article-journal",
        ItemType::ConferencePaper => "paper-conference",
        ItemType::Book => "book",
        ItemType::BookSection => "chapter",
        ItemType::Thesis => "thesis",
        ItemType::Report => "report",
        ItemType::WebPage => "webpage",
        ItemType::Preprint => "article",
        ItemType::Attachment | ItemType::Note | ItemType::Other(_) => "document",
    }
}

/// A CSL name object. The model already stores family/given separately;
/// when only one part is known the other is omitted rather than guessed,
/// except that a lone given name still needs a `family` to be a valid
/// CSL name, so it is used as the family name.
fn csl_name(c: &Creator) -> serde_json::Value {
    let family = if c.family_name.trim().is_empty() {
        c.given_name.trim()
    } else {
        c.family_name.trim()
    };
    let mut obj = serde_json::Map::new();
    obj.insert("family".into(), family.into());
    if !c.family_name.trim().is_empty() && !c.given_name.trim().is_empty() {
        obj.insert("given".into(), c.given_name.trim().into());
    }
    serde_json::Value::Object(obj)
}

/// `issued` date-parts from the free-form date ("2024-03-15") when it
/// parses, else from the numeric year alone.
fn csl_issued(item: &Item) -> Option<serde_json::Value> {
    if let Some(date) = &item.date {
        let parts: Vec<i64> = date
            .split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse().ok())
            .take(3)
            .collect();
        if parts.first().is_some_and(|y| (1000..=9999).contains(y)) {
            return Some(serde_json::json!({ "date-parts": [parts] }));
        }
    }
    item.year
        .map(|y| serde_json::json!({ "date-parts": [[y]] }))
}

/// Export items as a CSL-JSON array (pretty-printed).
pub fn export_csl_json(items: &[Item]) -> Result<String, BibError> {
    let records: Vec<serde_json::Value> = items
        .iter()
        .map(|item| {
            let mut obj = serde_json::Map::new();
            obj.insert("id".into(), cite_key(item).into());
            obj.insert("type".into(), csl_type(&item.item_type).into());
            obj.insert("title".into(), item.title.clone().into());
            let auth = authors(item);
            if !auth.is_empty() {
                obj.insert(
                    "author".into(),
                    serde_json::Value::Array(auth.iter().map(|c| csl_name(c)).collect()),
                );
            }
            let editors = creators_with_role(item, "editor");
            if !editors.is_empty() {
                obj.insert(
                    "editor".into(),
                    serde_json::Value::Array(editors.iter().map(|c| csl_name(c)).collect()),
                );
            }
            if let Some(issued) = csl_issued(item) {
                obj.insert("issued".into(), issued);
            }
            if let Some(doi) = &item.doi {
                obj.insert("DOI".into(), doi.clone().into());
            }
            if let Some(url) = &item.url {
                obj.insert("URL".into(), url.clone().into());
            }
            if let Some(abs) = &item.abstract_text {
                obj.insert("abstract".into(), abs.clone().into());
            }
            if !item.tags.is_empty() {
                obj.insert("keyword".into(), item.tags.join(", ").into());
            }
            serde_json::Value::Object(obj)
        })
        .collect();
    serde_json::to_string_pretty(&records).map_err(|e| BibError::Unsupported(e.to_string()))
}

/// RFC 4180 field: quote when the value holds a comma, quote or newline,
/// doubling any inner quotes.
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Export items as CSV (RFC 4180, CRLF line endings, header row).
///
/// Authors are `Family, Given` joined with `; `, tags and collection ids
/// likewise `; `-joined, so a row stays one record.
pub fn export_csv(items: &[Item]) -> Result<String, BibError> {
    let mut out =
        String::from("id,type,title,authors,year,date,doi,url,abstract,tags,collections\r\n");
    for item in items {
        let row = [
            item.id.clone(),
            item.item_type.as_str(),
            item.title.clone(),
            item.creators
                .iter()
                .map(creator_name)
                .collect::<Vec<_>>()
                .join("; "),
            item.year.map(|y| y.to_string()).unwrap_or_default(),
            item.date.clone().unwrap_or_default(),
            item.doi.clone().unwrap_or_default(),
            item.url.clone().unwrap_or_default(),
            item.abstract_text.clone().unwrap_or_default(),
            item.tags.join("; "),
            item.collections.join("; "),
        ];
        let line = row
            .iter()
            .map(|f| csv_field(f))
            .collect::<Vec<_>>()
            .join(",");
        out.push_str(&line);
        out.push_str("\r\n");
    }
    Ok(out)
}
