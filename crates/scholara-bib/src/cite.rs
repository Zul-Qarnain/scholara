//! Formatted citations in five common styles: APA 7, MLA 9, Chicago
//! author-date, IEEE and Vancouver.
//!
//! These formatters are hand-written from the public rules of each
//! style — no CSL style corpus is vendored and no other reference
//! manager's code is copied (clean-room, Apache-2.0). They cover the
//! item shapes the model holds (journal article, book, book section,
//! conference paper, preprint, web page and a graceful generic form
//! for the rest) and degrade without dangling punctuation when fields
//! are missing. Titles are printed as stored: sentence/title casing is
//! not guessed, because proper nouns cannot be told apart from
//! ordinary words without a dictionary.

use std::fmt;
use std::str::FromStr;

use scholara_models::{Creator, Item, ItemType};

use crate::BibError;

/// A citation style Scholara can render.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Style {
    /// APA 7th edition (author-date, `&` in parentheses).
    Apa,
    /// MLA 9th edition (author-page; page omitted when not cited).
    Mla,
    /// Chicago Manual of Style, author-date system.
    ChicagoAuthorDate,
    /// IEEE (numbered, bracketed).
    Ieee,
    /// Vancouver / NLM (numbered, parenthesised in text).
    Vancouver,
}

impl Style {
    /// Every style, in picker order.
    pub const ALL: [Style; 5] = [
        Style::Apa,
        Style::Mla,
        Style::ChicagoAuthorDate,
        Style::Ieee,
        Style::Vancouver,
    ];

    /// Canonical machine name (`apa`, `mla`, `chicago-author-date`,
    /// `ieee`, `vancouver`).
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Style::Apa => "apa",
            Style::Mla => "mla",
            Style::ChicagoAuthorDate => "chicago-author-date",
            Style::Ieee => "ieee",
            Style::Vancouver => "vancouver",
        }
    }

    /// Human label for pickers and help text.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Style::Apa => "APA 7",
            Style::Mla => "MLA 9",
            Style::ChicagoAuthorDate => "Chicago (author-date)",
            Style::Ieee => "IEEE",
            Style::Vancouver => "Vancouver",
        }
    }

    /// True for the numbered styles (IEEE, Vancouver), whose
    /// bibliography keeps the order items were cited in.
    #[must_use]
    pub fn is_numbered(&self) -> bool {
        matches!(self, Style::Ieee | Style::Vancouver)
    }
}

impl fmt::Display for Style {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Style {
    type Err = BibError;

    /// Parse a style name or alias, case-insensitively:
    /// `apa`/`apa7`, `mla`/`mla9`, `chicago`/`chicago-author-date`/
    /// `author-date`, `ieee`, `vancouver`/`nlm`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let key = s.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match key.as_str() {
            "apa" | "apa7" | "apa-7" | "apa-7th" => Ok(Style::Apa),
            "mla" | "mla9" | "mla-9" | "mla-9th" => Ok(Style::Mla),
            "chicago" | "chicago-author-date" | "chicago-ad" | "author-date" => {
                Ok(Style::ChicagoAuthorDate)
            }
            "ieee" => Ok(Style::Ieee),
            "vancouver" | "nlm" => Ok(Style::Vancouver),
            _ => Err(BibError::Unsupported(format!(
                "unknown citation style {s:?}: use apa, mla, chicago-author-date, ieee or vancouver"
            ))),
        }
    }
}

// ---------------------------------------------------------------------
// Small field helpers
// ---------------------------------------------------------------------

/// A trimmed, non-empty field.
fn clean(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// Publication year: the numeric field, else the leading year of the
/// free-form date.
fn year(item: &Item) -> Option<i32> {
    item.year.or_else(|| {
        let date = clean(&item.date)?;
        date.get(..4)?.parse().ok()
    })
}

/// The creators to credit: authors, else editors, else everyone.
/// The flag says the credited people are editors.
fn credited(item: &Item) -> (Vec<&Creator>, bool) {
    let by_role = |role: &str| {
        item.creators
            .iter()
            .filter(|c| c.role.eq_ignore_ascii_case(role))
            .collect::<Vec<_>>()
    };
    let authors = by_role("author");
    if !authors.is_empty() {
        return (authors, false);
    }
    let editors = by_role("editor");
    if !editors.is_empty() {
        return (editors, true);
    }
    (item.creators.iter().collect(), false)
}

/// Family name, falling back to the given name (single-name creators).
fn family(creator: &Creator) -> &str {
    let family = creator.family_name.trim();
    if family.is_empty() {
        creator.given_name.trim()
    } else {
        family
    }
}

/// "Jane Mary" -> "J. M.", "Jean-Luc" -> "J.-L.", "J." -> "J.".
fn initials(given: &str) -> String {
    given
        .split_whitespace()
        .map(|word| {
            word.split('-')
                .filter_map(|part| part.chars().next())
                .map(|c| format!("{}.", c.to_uppercase()))
                .collect::<Vec<_>>()
                .join("-")
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// "Jane Mary" -> "JM" (Vancouver).
fn initials_compact(given: &str) -> String {
    given
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter_map(|part| part.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

/// Escape text for HTML output; plain output is untouched.
fn esc(text: &str, html: bool) -> String {
    if !html {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// Italicised (HTML) or plain text.
fn it(text: &str, html: bool) -> String {
    if html {
        format!("<i>{}</i>", esc(text, true))
    } else {
        text.to_owned()
    }
}

/// A quoted title with its closing punctuation inside the quote,
/// unless the title already ends in terminal punctuation.
fn quoted(title: &str, punct: char, html: bool) -> String {
    let title = title.trim();
    if title.ends_with(['.', '?', '!']) {
        format!("“{}”", esc(title, html))
    } else {
        format!("“{}{}”", esc(title, html), punct)
    }
}

/// A URL, linked in HTML output.
fn link(url: &str, html: bool) -> String {
    if html {
        format!("<a href=\"{}\">{}</a>", esc(url, true), esc(url, true))
    } else {
        url.to_owned()
    }
}

/// Bare DOI (`10.1000/xyz`) from whatever form was stored.
fn doi_bare(item: &Item) -> Option<String> {
    let doi = clean(&item.doi)?;
    let bare = doi
        .strip_prefix("https://doi.org/")
        .or_else(|| doi.strip_prefix("http://doi.org/"))
        .or_else(|| doi.strip_prefix("doi:"))
        .unwrap_or(doi)
        .trim();
    (!bare.is_empty()).then(|| bare.to_owned())
}

/// The best locator for the item: DOI link, else arXiv, else URL.
fn locator(item: &Item) -> Option<String> {
    if let Some(doi) = doi_bare(item) {
        return Some(format!("https://doi.org/{doi}"));
    }
    if let Some(arxiv) = clean(&item.arxiv_id) {
        return Some(format!("https://arxiv.org/abs/{arxiv}"));
    }
    clean(&item.url).map(str::to_owned)
}

/// Page range with the style's dash (en dash, or Vancouver's hyphen).
fn pages(item: &Item, en_dash: bool) -> Option<String> {
    let pages = clean(&item.pages)?;
    if en_dash {
        Some(pages.replace('-', "–"))
    } else {
        Some(pages.replace('–', "-"))
    }
}

/// "2", "2nd", "2nd edition" -> "2nd ed.".
fn edition(item: &Item) -> Option<String> {
    let raw = clean(&item.edition)?;
    let mut text = raw.trim_end_matches('.').trim();
    for suffix in [" edition", " ed"] {
        if let Some(stripped) = text.to_ascii_lowercase().strip_suffix(suffix) {
            text = text[..stripped.len()].trim();
            break;
        }
    }
    if text.is_empty() {
        return None;
    }
    if let Ok(n) = text.parse::<u32>() {
        let suffix = match (n % 10, n % 100) {
            (1, x) if x != 11 => "st",
            (2, x) if x != 12 => "nd",
            (3, x) if x != 13 => "rd",
            _ => "th",
        };
        return Some(format!("{n}{suffix} ed."));
    }
    Some(format!("{text} ed."))
}

/// Join name strings: `a`, `a and b`, `a, b, and c`. With
/// `comma_before_conj`, two names also take the comma (`Doe, J., &
/// Smith, J.` — APA/MLA/Chicago bibliography form).
fn join_names(names: &[String], conj: &str, comma_before_conj: bool) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first, second] => {
            if comma_before_conj {
                format!("{first}, {conj} {second}")
            } else {
                format!("{first} {conj} {second}")
            }
        }
        _ => {
            let (last, rest) = names.split_last().expect("non-empty");
            format!("{}, {conj} {last}", rest.join(", "))
        }
    }
}

/// Join sentence parts with ". " and a final period, skipping empty
/// parts and never doubling terminal punctuation.
fn sentences(parts: &[String]) -> String {
    let mut out = String::new();
    for part in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(part);
        let closed_quote =
            part.ends_with('”') && part[..part.len() - '”'.len_utf8()].ends_with(['.', '?', '!']);
        if !closed_quote && !part.ends_with(['.', '?', '!']) {
            out.push('.');
        }
    }
    out
}

/// Shortened title for authorless in-text citations (first words).
fn short_title(item: &Item) -> String {
    item.title
        .split_whitespace()
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(['.', ',', ':', ';'])
        .to_owned()
}

// ---------------------------------------------------------------------
// Author lists, bibliography form
// ---------------------------------------------------------------------

/// APA: `Doe, J., & Smith, J. Q.` — up to 20 authors; beyond that the
/// first 19, an ellipsis, and the last.
fn apa_authors(item: &Item, html: bool) -> Option<String> {
    let (people, editors) = credited(item);
    if people.is_empty() {
        return None;
    }
    let name = |c: &Creator| {
        let init = initials(&c.given_name);
        if init.is_empty() || family(c) == c.given_name.trim() {
            esc(family(c), html)
        } else {
            format!("{}, {}", esc(family(c), html), init)
        }
    };
    let amp = if html { "&amp;" } else { "&" };
    let joined = if people.len() > 20 {
        let head: Vec<String> = people[..19].iter().map(|c| name(c)).collect();
        format!("{}, … {}", head.join(", "), name(people[people.len() - 1]))
    } else {
        let names: Vec<String> = people.iter().map(|c| name(c)).collect();
        join_names(&names, amp, true)
    };
    Some(if editors {
        let tag = if people.len() > 1 { "(Eds.)" } else { "(Ed.)" };
        format!("{joined} {tag}")
    } else {
        joined
    })
}

/// MLA: `Doe, Jane, and John Q. Smith.` — three or more: first + et al.
fn mla_authors(item: &Item, html: bool) -> Option<String> {
    let (people, editors) = credited(item);
    let first = people.first()?;
    let given = first.given_name.trim();
    let inverted = if given.is_empty() || family(first) == given {
        esc(family(first), html)
    } else {
        format!("{}, {}", esc(family(first), html), esc(given, html))
    };
    let joined = match people.len() {
        1 => inverted,
        2 => {
            let second = people[1];
            let full = format!("{} {}", second.given_name.trim(), family(second));
            format!("{inverted}, and {}", esc(full.trim(), html))
        }
        _ => format!("{inverted}, et al."),
    };
    Some(if editors {
        format!(
            "{joined}, editor{}",
            if people.len() > 1 { "s" } else { "" }
        )
    } else {
        joined
    })
}

/// Chicago: `Doe, Jane, and John Q. Smith.` — up to ten authors;
/// beyond that the first seven + et al.
fn chicago_authors(item: &Item, html: bool) -> Option<String> {
    let (people, editors) = credited(item);
    if people.is_empty() {
        return None;
    }
    let inverted = |c: &Creator| {
        let given = c.given_name.trim();
        if given.is_empty() || family(c) == given {
            esc(family(c), html)
        } else {
            format!("{}, {}", esc(family(c), html), esc(given, html))
        }
    };
    let upright = |c: &Creator| {
        let full = format!("{} {}", c.given_name.trim(), family(c));
        esc(full.trim(), html)
    };
    let joined = if people.len() > 10 {
        let head: Vec<String> = std::iter::once(inverted(people[0]))
            .chain(people[1..7].iter().map(|c| upright(c)))
            .collect();
        format!("{}, et al.", head.join(", "))
    } else {
        let names: Vec<String> = std::iter::once(inverted(people[0]))
            .chain(people[1..].iter().map(|c| upright(c)))
            .collect();
        join_names(&names, "and", true)
    };
    Some(if editors {
        format!("{joined}, ed{}", if people.len() > 1 { "s." } else { "." })
    } else {
        joined
    })
}

/// IEEE: `J. Doe and J. Q. Smith` — more than six: first + et al.
fn ieee_authors(item: &Item, html: bool) -> Option<String> {
    let (people, _) = credited(item);
    if people.is_empty() {
        return None;
    }
    let name = |c: &Creator| {
        let init = initials(&c.given_name);
        if init.is_empty() || family(c) == c.given_name.trim() {
            esc(family(c), html)
        } else {
            format!("{init} {}", esc(family(c), html))
        }
    };
    if people.len() > 6 {
        return Some(format!("{} et al.", name(people[0])));
    }
    let names: Vec<String> = people.iter().map(|c| name(c)).collect();
    Some(join_names(&names, "and", false))
}

/// Vancouver: `Doe J, Smith JQ` — more than six: first six + et al.
fn vancouver_authors(item: &Item, html: bool) -> Option<String> {
    let (people, _) = credited(item);
    if people.is_empty() {
        return None;
    }
    let name = |c: &Creator| {
        let init = initials_compact(&c.given_name);
        if init.is_empty() || family(c) == c.given_name.trim() {
            esc(family(c), html)
        } else {
            format!("{} {init}", esc(family(c), html))
        }
    };
    if people.len() > 6 {
        let head: Vec<String> = people[..6].iter().map(|c| name(c)).collect();
        return Some(format!("{}, et al.", head.join(", ")));
    }
    let names: Vec<String> = people.iter().map(|c| name(c)).collect();
    Some(names.join(", "))
}

// ---------------------------------------------------------------------
// In-text citations
// ---------------------------------------------------------------------

/// Family names for in-text use, with the style's et-al. threshold.
fn in_text_names(item: &Item, style: Style, html: bool) -> Option<String> {
    let (people, _) = credited(item);
    if people.is_empty() {
        return None;
    }
    let fam = |c: &Creator| esc(family(c), html);
    let names = match style {
        // APA: 3+ authors is et al. from the first citation.
        Style::Apa => match people.len() {
            1 => fam(people[0]),
            2 => format!(
                "{} {} {}",
                fam(people[0]),
                if html { "&amp;" } else { "&" },
                fam(people[1])
            ),
            _ => format!("{} et al.", fam(people[0])),
        },
        // MLA: 3+ is et al.
        Style::Mla => match people.len() {
            1 => fam(people[0]),
            2 => format!("{} and {}", fam(people[0]), fam(people[1])),
            _ => format!("{} et al.", fam(people[0])),
        },
        // Chicago: up to three named, 4+ is et al.
        Style::ChicagoAuthorDate => match people.len() {
            1 => fam(people[0]),
            2 => format!("{} and {}", fam(people[0]), fam(people[1])),
            3 => format!(
                "{}, {}, and {}",
                fam(people[0]),
                fam(people[1]),
                fam(people[2])
            ),
            _ => format!("{} et al.", fam(people[0])),
        },
        Style::Ieee | Style::Vancouver => return None,
    };
    Some(names)
}

fn citation(item: &Item, style: Style, number: usize, html: bool) -> String {
    match style {
        Style::Ieee => format!("[{number}]"),
        Style::Vancouver => format!("({number})"),
        Style::Apa => {
            let year = year(item).map_or_else(|| "n.d.".to_owned(), |y| y.to_string());
            match in_text_names(item, style, html) {
                Some(names) => format!("({names}, {year})"),
                None => format!("(“{},” {year})", esc(&short_title(item), html)),
            }
        }
        Style::Mla => match in_text_names(item, style, html) {
            Some(names) => format!("({names})"),
            None => format!("(“{}.”)", esc(&short_title(item), html)),
        },
        Style::ChicagoAuthorDate => {
            let year = year(item).map_or_else(|| "n.d.".to_owned(), |y| y.to_string());
            match in_text_names(item, style, html) {
                Some(names) => format!("({names} {year})"),
                None => format!("(“{}” {year})", esc(&short_title(item), html)),
            }
        }
    }
}

/// In-text citation, plain text. Numbered styles cite as `[1]` /
/// `(1)`; use [`format_citation_numbered`] when citing several items.
#[must_use]
pub fn format_citation(item: &Item, style: Style) -> String {
    citation(item, style, 1, false)
}

/// In-text citation with an explicit number for IEEE/Vancouver.
#[must_use]
pub fn format_citation_numbered(item: &Item, style: Style, number: usize) -> String {
    citation(item, style, number, false)
}

/// In-text citation, HTML (escaped; `&` becomes `&amp;`).
#[must_use]
pub fn format_citation_html(item: &Item, style: Style) -> String {
    citation(item, style, 1, true)
}

/// In-text citation, HTML, with an explicit number.
#[must_use]
pub fn format_citation_numbered_html(item: &Item, style: Style, number: usize) -> String {
    citation(item, style, number, true)
}

// ---------------------------------------------------------------------
// Bibliography entries
// ---------------------------------------------------------------------

/// What shape an entry takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Journal,
    Book,
    /// Book section or conference paper (container + pages).
    Chapter,
    /// Preprint, web page, thesis, report, anything else.
    Other,
}

fn shape(item: &Item) -> Shape {
    match item.item_type {
        ItemType::JournalArticle => Shape::Journal,
        ItemType::Book => Shape::Book,
        ItemType::BookSection | ItemType::ConferencePaper => Shape::Chapter,
        _ => Shape::Other,
    }
}

/// `12(3)`, `12`, `(3)` or nothing.
fn volume_issue(item: &Item) -> Option<String> {
    match (clean(&item.volume), clean(&item.issue)) {
        (Some(v), Some(i)) => Some(format!("{v}({i})")),
        (Some(v), None) => Some(v.to_owned()),
        (None, Some(i)) => Some(format!("({i})")),
        (None, None) => None,
    }
}

fn apa_entry(item: &Item, html: bool) -> String {
    let authors = apa_authors(item, html);
    let year = year(item).map_or_else(|| "n.d.".to_owned(), |y| y.to_string());
    let title = esc(item.title.trim(), html);
    let mut parts: Vec<String> = Vec::new();
    // Authorless works move the title into the author position.
    match (&authors, shape(item)) {
        (Some(a), _) => {
            parts.push(format!("{a} ({year})"));
            parts.push(match shape(item) {
                Shape::Book => match edition(item) {
                    Some(ed) => format!("{} ({ed})", it(item.title.trim(), html)),
                    None => it(item.title.trim(), html),
                },
                _ => title.clone(),
            });
        }
        (None, Shape::Book) => {
            parts.push(format!("{} ({year})", it(item.title.trim(), html)));
        }
        (None, _) => {
            parts.push(format!("{title} ({year})"));
        }
    }
    match shape(item) {
        Shape::Journal => {
            if let Some(container) = clean(&item.container_title) {
                let mut source = it(container, html);
                if let Some(volume) = clean(&item.volume) {
                    source.push_str(&format!(", {}", it(volume, html)));
                    if let Some(issue) = clean(&item.issue) {
                        source.push_str(&format!("({})", esc(issue, html)));
                    }
                } else if let Some(issue) = clean(&item.issue) {
                    source.push_str(&format!(", ({})", esc(issue, html)));
                }
                if let Some(pages) = pages(item, true) {
                    source.push_str(&format!(", {pages}"));
                }
                parts.push(source);
            } else if let Some(pages) = pages(item, true) {
                parts.push(pages);
            }
        }
        Shape::Book => {
            if let Some(publisher) = clean(&item.publisher) {
                parts.push(esc(publisher, html));
            }
        }
        Shape::Chapter => {
            if let Some(container) = clean(&item.container_title) {
                let mut source = format!("In {}", it(container, html));
                if let Some(pages) = pages(item, true) {
                    source.push_str(&format!(" (pp. {pages})"));
                }
                parts.push(source);
            } else if let Some(pages) = pages(item, true) {
                parts.push(format!("pp. {pages}"));
            }
            if let Some(publisher) = clean(&item.publisher) {
                parts.push(esc(publisher, html));
            }
        }
        Shape::Other => {
            if let Some(container) = clean(&item.container_title) {
                parts.push(it(container, html));
            } else if let Some(publisher) = clean(&item.publisher) {
                parts.push(esc(publisher, html));
            }
        }
    }
    let mut entry = sentences(&parts);
    if let Some(url) = locator(item) {
        entry.push(' ');
        entry.push_str(&link(&url, html));
    }
    entry
}

fn mla_entry(item: &Item, html: bool) -> String {
    let authors = mla_authors(item, html);
    let year = year(item).map(|y| y.to_string());
    let mut parts: Vec<String> = Vec::new();
    if let Some(a) = &authors {
        parts.push(a.clone());
    }
    match shape(item) {
        Shape::Book => {
            parts.push(it(item.title.trim(), html));
            let mut tail: Vec<String> = Vec::new();
            if let Some(ed) = edition(item) {
                tail.push(ed);
            }
            if let Some(publisher) = clean(&item.publisher) {
                tail.push(esc(publisher, html));
            }
            if let Some(y) = &year {
                tail.push(y.clone());
            }
            if !tail.is_empty() {
                parts.push(tail.join(", "));
            }
        }
        _ => {
            parts.push(quoted(&item.title, '.', html));
            let mut tail: Vec<String> = Vec::new();
            if let Some(container) = clean(&item.container_title) {
                tail.push(it(container, html));
            }
            if shape(item) == Shape::Journal {
                if let Some(volume) = clean(&item.volume) {
                    tail.push(format!("vol. {}", esc(volume, html)));
                }
                if let Some(issue) = clean(&item.issue) {
                    tail.push(format!("no. {}", esc(issue, html)));
                }
            }
            if shape(item) == Shape::Chapter
                && let Some(publisher) = clean(&item.publisher)
            {
                tail.push(esc(publisher, html));
            }
            if let Some(y) = &year {
                tail.push(y.clone());
            }
            if let Some(pages) = pages(item, true) {
                tail.push(format!("pp. {pages}"));
            }
            if !tail.is_empty() {
                parts.push(tail.join(", "));
            }
        }
    }
    let mut entry = sentences(&parts);
    if let Some(url) = locator(item) {
        entry.push(' ');
        entry.push_str(&link(&url, html));
        entry.push('.');
    }
    entry
}

fn chicago_entry(item: &Item, html: bool) -> String {
    let authors = chicago_authors(item, html);
    let year = year(item).map_or_else(|| "n.d.".to_owned(), |y| y.to_string());
    let mut parts: Vec<String> = Vec::new();
    match &authors {
        Some(a) => {
            parts.push(a.clone());
            parts.push(year);
        }
        None => parts.push(year),
    }
    match shape(item) {
        Shape::Book => {
            parts.push(it(item.title.trim(), html));
            if let Some(ed) = edition(item) {
                parts.push(ed);
            }
            if let Some(publisher) = clean(&item.publisher) {
                parts.push(esc(publisher, html));
            }
        }
        Shape::Journal => {
            parts.push(quoted(&item.title, '.', html));
            if let Some(container) = clean(&item.container_title) {
                let mut source = it(container, html);
                if let Some(vi) = volume_issue(item) {
                    // Chicago: volume (issue): pages.
                    let vi = vi.replace('(', " (");
                    source.push_str(&format!(" {}", esc(&vi, html)));
                }
                if let Some(pages) = pages(item, true) {
                    source.push_str(&format!(": {pages}"));
                }
                parts.push(source);
            } else if let Some(pages) = pages(item, true) {
                parts.push(pages);
            }
        }
        Shape::Chapter => {
            parts.push(quoted(&item.title, '.', html));
            if let Some(container) = clean(&item.container_title) {
                let mut source = format!("In {}", it(container, html));
                if let Some(pages) = pages(item, true) {
                    source.push_str(&format!(", {pages}"));
                }
                parts.push(source);
            }
            if let Some(publisher) = clean(&item.publisher) {
                parts.push(esc(publisher, html));
            }
        }
        Shape::Other => {
            parts.push(quoted(&item.title, '.', html));
            if let Some(container) = clean(&item.container_title) {
                parts.push(it(container, html));
            } else if let Some(publisher) = clean(&item.publisher) {
                parts.push(esc(publisher, html));
            }
        }
    }
    let mut entry = sentences(&parts);
    if let Some(url) = locator(item) {
        entry.push(' ');
        entry.push_str(&link(&url, html));
    }
    entry
}

fn ieee_entry(item: &Item, number: usize, html: bool) -> String {
    let authors = ieee_authors(item, html);
    let year = year(item).map(|y| y.to_string());
    let mut segments: Vec<String> = Vec::new();
    if let Some(a) = &authors {
        segments.push(a.clone());
    }
    match shape(item) {
        Shape::Book => {
            let mut title = it(item.title.trim(), html);
            if let Some(ed) = edition(item) {
                title.push_str(&format!(", {ed}"));
            }
            segments.push(title);
            let mut tail: Vec<String> = Vec::new();
            if let Some(publisher) = clean(&item.publisher) {
                tail.push(esc(publisher, html));
            }
            if let Some(y) = &year {
                tail.push(y.clone());
            }
            if !tail.is_empty() {
                segments.push(tail.join(", "));
            }
        }
        _ => {
            // The comma inside the quote only earns its place when
            // something follows the title.
            let more = clean(&item.container_title).is_some()
                || clean(&item.publisher).is_some()
                || clean(&item.pages).is_some()
                || year.is_some();
            segments.push(quoted(&item.title, if more { ',' } else { '.' }, html));
            if let Some(container) = clean(&item.container_title) {
                let prefix = if shape(item) == Shape::Chapter {
                    "in "
                } else {
                    ""
                };
                segments.push(format!("{prefix}{}", it(container, html)));
            }
            if shape(item) == Shape::Journal {
                if let Some(volume) = clean(&item.volume) {
                    segments.push(format!("vol. {}", esc(volume, html)));
                }
                if let Some(issue) = clean(&item.issue) {
                    segments.push(format!("no. {}", esc(issue, html)));
                }
            }
            if shape(item) == Shape::Chapter
                && let Some(publisher) = clean(&item.publisher)
            {
                segments.push(esc(publisher, html));
            }
            // Journals put pages before the year; proceedings the
            // other way round.
            if shape(item) == Shape::Chapter
                && let Some(y) = &year
            {
                segments.push(y.clone());
            }
            if let Some(pages) = pages(item, true) {
                segments.push(format!("pp. {pages}"));
            }
            if shape(item) != Shape::Chapter
                && let Some(y) = &year
            {
                segments.push(y.clone());
            }
        }
    }
    let mut joined = String::new();
    for segment in &segments {
        if joined.is_empty() {
            joined.push_str(segment);
        } else if joined.ends_with('”') || joined.ends_with("ed.") {
            joined.push(' ');
            joined.push_str(segment);
        } else {
            joined.push_str(", ");
            joined.push_str(segment);
        }
    }
    let mut entry = format!("[{number}] {joined}");
    if let Some(doi) = doi_bare(item) {
        entry.push_str(&format!(", doi: {}", esc(&doi, html)));
    } else if let Some(url) = locator(item) {
        let sep = if entry.ends_with(['.', '”']) {
            " "
        } else {
            ". "
        };
        entry.push_str(&format!("{sep}[Online]. Available: {}", link(&url, html)));
    }
    if !entry.ends_with('.') {
        entry.push('.');
    }
    entry
}

fn vancouver_entry(item: &Item, number: usize, html: bool) -> String {
    let authors = vancouver_authors(item, html);
    let year = year(item).map(|y| y.to_string());
    let mut parts: Vec<String> = Vec::new();
    if let Some(a) = &authors {
        parts.push(a.clone());
    }
    parts.push(esc(item.title.trim(), html));
    match shape(item) {
        Shape::Journal => {
            if let Some(container) = clean(&item.container_title) {
                parts.push(esc(container, html));
            }
            // 2024;12(3):123-145 — one compact segment.
            let mut tail = String::new();
            if let Some(y) = &year {
                tail.push_str(y);
            }
            if let Some(vi) = volume_issue(item) {
                if !tail.is_empty() {
                    tail.push(';');
                }
                tail.push_str(&esc(&vi, html));
            }
            if let Some(pages) = pages(item, false) {
                if !tail.is_empty() {
                    tail.push(':');
                }
                tail.push_str(&pages);
            }
            if !tail.is_empty() {
                parts.push(tail);
            }
        }
        Shape::Book => {
            if let Some(ed) = edition(item) {
                parts.push(ed);
            }
            let mut tail: Vec<String> = Vec::new();
            if let Some(publisher) = clean(&item.publisher) {
                tail.push(esc(publisher, html));
            }
            if let Some(y) = &year {
                tail.push(y.clone());
            }
            if !tail.is_empty() {
                parts.push(tail.join("; "));
            }
        }
        Shape::Chapter => {
            if let Some(container) = clean(&item.container_title) {
                parts.push(format!("In: {}", esc(container, html)));
            }
            let mut tail: Vec<String> = Vec::new();
            if let Some(publisher) = clean(&item.publisher) {
                tail.push(esc(publisher, html));
            }
            if let Some(y) = &year {
                tail.push(y.clone());
            }
            if !tail.is_empty() {
                parts.push(tail.join("; "));
            }
            if let Some(pages) = pages(item, false) {
                parts.push(format!("p. {pages}"));
            }
        }
        Shape::Other => {
            if let Some(container) = clean(&item.container_title) {
                parts.push(esc(container, html));
            } else if let Some(publisher) = clean(&item.publisher) {
                parts.push(esc(publisher, html));
            }
            if let Some(y) = &year {
                parts.push(y.clone());
            }
        }
    }
    let mut entry = format!("{number}. {}", sentences(&parts));
    if let Some(doi) = doi_bare(item) {
        entry.push_str(&format!(" doi: {}.", esc(&doi, html)));
    } else if let Some(url) = locator(item) {
        entry.push_str(&format!(" Available from: {}", link(&url, html)));
    }
    entry
}

fn entry(item: &Item, style: Style, number: usize, html: bool) -> String {
    match style {
        Style::Apa => apa_entry(item, html),
        Style::Mla => mla_entry(item, html),
        Style::ChicagoAuthorDate => chicago_entry(item, html),
        Style::Ieee => ieee_entry(item, number, html),
        Style::Vancouver => vancouver_entry(item, number, html),
    }
}

/// One bibliography / works-cited / reference-list entry, plain text.
/// Numbered styles number it `[1]` / `1.`.
#[must_use]
pub fn format_bibliography_entry(item: &Item, style: Style) -> String {
    entry(item, style, 1, false)
}

/// One bibliography entry, HTML: container and book titles in
/// `<i>…</i>`, DOI/URL linked, everything else escaped.
#[must_use]
pub fn format_bibliography_entry_html(item: &Item, style: Style) -> String {
    entry(item, style, 1, true)
}

/// Alphabetical sort key: first credited family name (or title),
/// then year, then title.
fn sort_key(item: &Item) -> (String, i32, String) {
    let (people, _) = credited(item);
    let head = people
        .first()
        .map(|c| family(c).to_lowercase())
        .unwrap_or_else(|| item.title.trim().to_lowercase());
    (
        head,
        year(item).unwrap_or(i32::MAX),
        item.title.trim().to_lowercase(),
    )
}

fn bibliography(items: &[Item], style: Style, html: bool) -> String {
    let ordered: Vec<&Item> = if style.is_numbered() {
        // Numbered styles keep citation (given) order.
        items.iter().collect()
    } else {
        let mut sorted: Vec<&Item> = items.iter().collect();
        sorted.sort_by_key(|item| sort_key(item));
        sorted
    };
    let entries: Vec<String> = ordered
        .iter()
        .enumerate()
        .map(|(i, item)| entry(item, style, i + 1, html))
        .collect();
    if html {
        entries
            .iter()
            .map(|e| format!("<p>{e}</p>"))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        entries.join("\n\n")
    }
}

/// A whole bibliography, plain text, entries separated by a blank
/// line. APA/MLA/Chicago sort alphabetically; IEEE/Vancouver keep
/// the given order and number from 1.
#[must_use]
pub fn format_bibliography(items: &[Item], style: Style) -> String {
    bibliography(items, style, false)
}

/// A whole bibliography as HTML paragraphs (`<p>…</p>` per entry),
/// same ordering as [`format_bibliography`].
#[must_use]
pub fn format_bibliography_html(items: &[Item], style: Style) -> String {
    bibliography(items, style, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::Creator;

    fn creator(given: &str, family_name: &str) -> Creator {
        Creator {
            id: format!("{given}-{family_name}"),
            given_name: given.into(),
            family_name: family_name.into(),
            role: "author".into(),
        }
    }

    /// Fake journal article used across the style tests.
    fn article() -> Item {
        let mut it = Item::new(
            ItemType::JournalArticle,
            "Widgets and Gadgets in Practice",
            1_700_000_000_000,
        )
        .unwrap();
        it.creators = vec![creator("Jane", "Doe"), creator("John Q.", "Smith")];
        it.year = Some(2024);
        it.container_title = Some("Journal of Examples".into());
        it.volume = Some("12".into());
        it.issue = Some("3".into());
        it.pages = Some("123-145".into());
        it.doi = Some("10.1000/example.1".into());
        it
    }

    /// Fake book used across the style tests.
    fn book() -> Item {
        let mut it = Item::new(ItemType::Book, "The Widget Book", 1_700_000_000_000).unwrap();
        it.creators = vec![creator("Jane", "Doe"), creator("John Q.", "Smith")];
        it.year = Some(2020);
        it.edition = Some("2nd".into());
        it.publisher = Some("Example Press".into());
        it
    }

    #[test]
    fn journal_article_all_styles() {
        let item = article();
        assert_eq!(
            format_bibliography_entry(&item, Style::Apa),
            "Doe, J., & Smith, J. Q. (2024). Widgets and Gadgets in Practice. \
             Journal of Examples, 12(3), 123–145. https://doi.org/10.1000/example.1"
        );
        assert_eq!(
            format_bibliography_entry(&item, Style::Mla),
            "Doe, Jane, and John Q. Smith. “Widgets and Gadgets in Practice.” \
             Journal of Examples, vol. 12, no. 3, 2024, pp. 123–145. \
             https://doi.org/10.1000/example.1."
        );
        assert_eq!(
            format_bibliography_entry(&item, Style::ChicagoAuthorDate),
            "Doe, Jane, and John Q. Smith. 2024. “Widgets and Gadgets in Practice.” \
             Journal of Examples 12 (3): 123–145. https://doi.org/10.1000/example.1"
        );
        assert_eq!(
            format_bibliography_entry(&item, Style::Ieee),
            "[1] J. Doe and J. Q. Smith, “Widgets and Gadgets in Practice,” \
             Journal of Examples, vol. 12, no. 3, pp. 123–145, 2024, \
             doi: 10.1000/example.1."
        );
        assert_eq!(
            format_bibliography_entry(&item, Style::Vancouver),
            "1. Doe J, Smith JQ. Widgets and Gadgets in Practice. \
             Journal of Examples. 2024;12(3):123-145. doi: 10.1000/example.1."
        );
        assert_eq!(format_citation(&item, Style::Apa), "(Doe & Smith, 2024)");
        assert_eq!(format_citation(&item, Style::Mla), "(Doe and Smith)");
        assert_eq!(
            format_citation(&item, Style::ChicagoAuthorDate),
            "(Doe and Smith 2024)"
        );
        assert_eq!(format_citation(&item, Style::Ieee), "[1]");
        assert_eq!(format_citation(&item, Style::Vancouver), "(1)");
        assert_eq!(format_citation_numbered(&item, Style::Ieee, 7), "[7]");
    }

    #[test]
    fn book_all_styles() {
        let item = book();
        assert_eq!(
            format_bibliography_entry(&item, Style::Apa),
            "Doe, J., & Smith, J. Q. (2020). The Widget Book (2nd ed.). Example Press."
        );
        assert_eq!(
            format_bibliography_entry(&item, Style::Mla),
            "Doe, Jane, and John Q. Smith. The Widget Book. 2nd ed., Example Press, 2020."
        );
        assert_eq!(
            format_bibliography_entry(&item, Style::ChicagoAuthorDate),
            "Doe, Jane, and John Q. Smith. 2020. The Widget Book. 2nd ed. Example Press."
        );
        assert_eq!(
            format_bibliography_entry(&item, Style::Ieee),
            "[1] J. Doe and J. Q. Smith, The Widget Book, 2nd ed. Example Press, 2020."
        );
        assert_eq!(
            format_bibliography_entry(&item, Style::Vancouver),
            "1. Doe J, Smith JQ. The Widget Book. 2nd ed. Example Press; 2020."
        );
    }

    #[test]
    fn et_al_thresholds() {
        let mut item = article();
        item.creators = vec![
            creator("Jane", "Doe"),
            creator("John", "Smith"),
            creator("Kim", "Lee"),
        ];
        // APA + MLA go to et al. at three; Chicago names three.
        assert_eq!(format_citation(&item, Style::Apa), "(Doe et al., 2024)");
        assert_eq!(format_citation(&item, Style::Mla), "(Doe et al.)");
        assert_eq!(
            format_citation(&item, Style::ChicagoAuthorDate),
            "(Doe, Smith, and Lee 2024)"
        );
        assert!(format_bibliography_entry(&item, Style::Mla).starts_with("Doe, Jane, et al. "));
        // Chicago goes to et al. at four in text, but lists all in
        // the bibliography.
        item.creators.push(creator("Ana", "Reyes"));
        assert_eq!(
            format_citation(&item, Style::ChicagoAuthorDate),
            "(Doe et al. 2024)"
        );
        assert!(
            format_bibliography_entry(&item, Style::ChicagoAuthorDate)
                .starts_with("Doe, Jane, John Smith, Kim Lee, and Ana Reyes. 2024.")
        );
        // IEEE: more than six collapses to first + et al.
        item.creators = (0..7)
            .map(|i| creator("A", &format!("Author{i}")))
            .collect();
        assert!(
            format_bibliography_entry(&item, Style::Ieee).starts_with("[1] A. Author0 et al., ")
        );
        // Vancouver: first six + et al.
        let vancouver = format_bibliography_entry(&item, Style::Vancouver);
        assert!(vancouver.contains("Author5 A, et al."), "{vancouver}");
        assert!(!vancouver.contains("Author6"), "{vancouver}");
        // APA bibliography: 21 authors -> 19 + ellipsis + last.
        item.creators = (0..21)
            .map(|i| creator("A", &format!("Author{i:02}")))
            .collect();
        let apa = format_bibliography_entry(&item, Style::Apa);
        assert!(apa.contains("Author18, A., … Author20, A."), "{apa}");
        assert!(!apa.contains("Author19"), "{apa}");
    }

    #[test]
    fn html_italics_links_and_escaping() {
        let mut item = article();
        item.title = "Widgets <script> & \"Gadgets\"".into();
        let html = format_bibliography_entry_html(&item, Style::Apa);
        assert_eq!(
            html,
            "Doe, J., &amp; Smith, J. Q. (2024). \
             Widgets &lt;script&gt; &amp; &quot;Gadgets&quot;. \
             <i>Journal of Examples</i>, <i>12</i>(3), 123–145. \
             <a href=\"https://doi.org/10.1000/example.1\">https://doi.org/10.1000/example.1</a>"
        );
        let book_html = format_bibliography_entry_html(&book(), Style::Mla);
        assert!(book_html.contains("<i>The Widget Book</i>"), "{book_html}");
        assert_eq!(
            format_citation_html(&article(), Style::Apa),
            "(Doe &amp; Smith, 2024)"
        );
        let bib_html = format_bibliography_html(&[article(), book()], Style::Apa);
        assert!(
            bib_html.starts_with("<p>Doe, J., &amp; Smith"),
            "{bib_html}"
        );
        assert_eq!(bib_html.matches("<p>").count(), 2);
    }

    #[test]
    fn bibliography_ordering() {
        let mut zebra = book();
        zebra.creators = vec![creator("Zoe", "Zebra")];
        zebra.title = "Zebra Studies".into();
        let alpha = article();
        // Alphabetical styles sort; numbered styles keep given order.
        let apa = format_bibliography(&[zebra.clone(), alpha.clone()], Style::Apa);
        assert!(apa.starts_with("Doe, J."), "{apa}");
        let ieee = format_bibliography(&[zebra, alpha], Style::Ieee);
        assert!(ieee.starts_with("[1] Z. Zebra"), "{ieee}");
        assert!(ieee.contains("\n\n[2] J. Doe"), "{ieee}");
        assert_eq!(format_bibliography(&[], Style::Apa), "");
        assert_eq!(format_bibliography_html(&[], Style::Ieee), "");
    }

    #[test]
    fn missing_fields_no_dangling_punctuation() {
        let mut page = Item::new(ItemType::WebPage, "A Useful Page", 0).unwrap();
        page.url = Some("https://example.org/page".into());
        assert_eq!(
            format_bibliography_entry(&page, Style::Apa),
            "A Useful Page (n.d.). https://example.org/page"
        );
        assert_eq!(
            format_citation(&page, Style::Apa),
            "(“A Useful Page,” n.d.)"
        );
        assert_eq!(
            format_bibliography_entry(&page, Style::Ieee),
            "[1] “A Useful Page.” [Online]. Available: https://example.org/page."
        );
        let mut preprint = Item::new(ItemType::Preprint, "Early Results", 0).unwrap();
        preprint.creators = vec![creator("Jane", "Doe")];
        preprint.year = Some(2025);
        preprint.arxiv_id = Some("2501.00001".into());
        assert_eq!(
            format_bibliography_entry(&preprint, Style::Apa),
            "Doe, J. (2025). Early Results. https://arxiv.org/abs/2501.00001"
        );
        assert_eq!(
            format_bibliography_entry(&preprint, Style::Vancouver),
            "1. Doe J. Early Results. 2025. Available from: https://arxiv.org/abs/2501.00001"
        );
    }

    #[test]
    fn conference_paper_shapes() {
        let mut item = Item::new(ItemType::ConferencePaper, "On Widgets", 0).unwrap();
        item.creators = vec![creator("Jane", "Doe")];
        item.year = Some(2021);
        item.container_title = Some("Proceedings of the Widget Conference".into());
        item.pages = Some("1-10".into());
        item.publisher = Some("Example Press".into());
        assert_eq!(
            format_bibliography_entry(&item, Style::Apa),
            "Doe, J. (2021). On Widgets. In Proceedings of the Widget Conference \
             (pp. 1–10). Example Press."
        );
        assert_eq!(
            format_bibliography_entry(&item, Style::Ieee),
            "[1] J. Doe, “On Widgets,” in Proceedings of the Widget Conference, \
             Example Press, 2021, pp. 1–10."
        );
    }

    #[test]
    fn style_parsing() {
        assert_eq!("apa".parse::<Style>().unwrap(), Style::Apa);
        assert_eq!("APA-7".parse::<Style>().unwrap(), Style::Apa);
        assert_eq!("mla9".parse::<Style>().unwrap(), Style::Mla);
        assert_eq!(
            "chicago".parse::<Style>().unwrap(),
            Style::ChicagoAuthorDate
        );
        assert_eq!(
            "chicago_author_date".parse::<Style>().unwrap(),
            Style::ChicagoAuthorDate
        );
        assert_eq!("IEEE".parse::<Style>().unwrap(), Style::Ieee);
        assert_eq!("nlm".parse::<Style>().unwrap(), Style::Vancouver);
        assert!("harvard".parse::<Style>().is_err());
        for style in Style::ALL {
            assert_eq!(style.as_str().parse::<Style>().unwrap(), style);
        }
    }
}
