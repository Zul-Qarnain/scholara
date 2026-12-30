//! Identify a dropped PDF from the text of its first pages.
//!
//! Pure functions, no IO and no network: given extracted first-pages
//! text (optionally with a line height per line, as PDFium bounding
//! boxes provide), find a DOI, an arXiv id and/or an ISBN, and guess a
//! title candidate from the largest / first plausible lines. The
//! caller (the daemon's `add_pdf`) resolves the identifier through
//! [`crate::resolvers`] and falls back to a stub when nothing here —
//! or nothing upstream — identifies the paper, so the PDF itself is
//! never lost.
//!
//! Clean-room: the heuristics below are written from how publisher
//! first pages are laid out (journal header, title, authors, DOI in
//! the header or footer, arXiv stamp down the side, ISBN on a book's
//! title page), not from any other reference manager's code.

use crate::resolvers::{Identifier, normalize_arxiv_id, normalize_isbn};

/// One extracted line of PDF text with its bounding-box height in
/// points. Height is the font-size proxy the title heuristic uses;
/// pass `0.0` when the extractor did not provide geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfLine {
    /// The line's text, in reading order.
    pub text: String,
    /// Bounding-box height in PDF points (`0.0` when unknown).
    pub height: f32,
}

/// What the first pages of a PDF say about the paper inside it.
///
/// Every field is independently optional: a published article often
/// carries both a DOI and an arXiv id, a book chapter a DOI and an
/// ISBN, and an unidentified scan may still yield a title candidate.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PdfIdentification {
    /// Bare DOI, e.g. `10.1000/xyz` (no `doi.org/` prefix).
    pub doi: Option<String>,
    /// arXiv id without version, e.g. `2401.01234`.
    pub arxiv_id: Option<String>,
    /// Normalised ISBN-13, digits only.
    pub isbn: Option<String>,
    /// Best-guess title from the largest / first plausible lines.
    pub title_candidate: Option<String>,
}

impl PdfIdentification {
    /// The identifier to resolve metadata with, most specific first:
    /// a DOI names the published version, an arXiv id the preprint, an
    /// ISBN the whole book. A DataCite arXiv DOI resolves through
    /// arXiv itself, where the record is richer.
    #[must_use]
    pub fn primary_identifier(&self) -> Option<Identifier> {
        if let Some(doi) = &self.doi {
            if let Some(rest) = doi.to_ascii_lowercase().strip_prefix("10.48550/arxiv.")
                && let Some(arxiv) = normalize_arxiv_id(rest)
            {
                return Some(Identifier::Arxiv(arxiv));
            }
            return Some(Identifier::Doi(doi.clone()));
        }
        if let Some(arxiv) = &self.arxiv_id {
            return Some(Identifier::Arxiv(arxiv.clone()));
        }
        self.isbn.clone().map(Identifier::Isbn)
    }

    /// True when no identifier and no title candidate was found.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.doi.is_none()
            && self.arxiv_id.is_none()
            && self.isbn.is_none()
            && self.title_candidate.is_none()
    }
}

/// Identify a PDF from plain first-pages text (no geometry).
#[must_use]
pub fn identify_pdf_text(text: &str) -> PdfIdentification {
    let repaired = repair_line_breaks(text);
    PdfIdentification {
        doi: extract_doi(&repaired),
        arxiv_id: extract_arxiv_id(&repaired),
        isbn: extract_isbn(&repaired),
        title_candidate: title_candidate(&repaired),
    }
}

/// Identify a PDF from extracted lines with heights. Identifiers are
/// scanned in the joined text exactly as in [`identify_pdf_text`];
/// the title prefers the largest lines (the title is set in the
/// biggest type on a first page) and falls back to the plain-text
/// first-lines heuristic when heights carry no signal.
#[must_use]
pub fn identify_pdf_lines(lines: &[PdfLine]) -> PdfIdentification {
    let text = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let mut found = identify_pdf_text(&text);
    if let Some(title) = large_line_title(lines) {
        found.title_candidate = Some(title);
    }
    found
}

/// Undo the line breaks PDF extraction introduces inside identifiers
/// and hyphenated words, without gluing unrelated lines together:
///
/// * `exam-\nple` (word hyphenation) rejoins without the hyphen;
/// * `10.1000/abc-\ndef` keeps the hyphen — in a DOI it is part of
///   the suffix, and publishers break after it;
/// * `doi.org/10.1000/\nxyz`, `doi:\n10.1000/xyz` and a DOI whose
///   suffix continues as a single token on the next line rejoin with
///   no space at all.
fn repair_line_breaks(text: &str) -> String {
    let normalised = text
        .replace('\u{00ad}', "")
        .replace(
            ['\u{2010}', '\u{2011}', '\u{2012}', '\u{2013}', '\u{2212}'],
            "-",
        )
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let lines: Vec<&str> = normalised.lines().collect();
    let mut out = String::with_capacity(normalised.len());
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        out.push_str(line);
        let Some(next) = lines.get(i + 1).map(|l| l.trim()) else {
            break;
        };
        if next.is_empty() || line.is_empty() {
            out.push('\n');
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let doi_context = lower.contains("doi") || lower.contains("10.");
        let next_starts_word = next.chars().next().is_some_and(char::is_alphanumeric)
            || (doi_context && next.starts_with('.'));
        let join = next_starts_word
            && (line.ends_with('-')
                || (doi_context && (line.ends_with('/') || line.ends_with('.')))
                || lower.ends_with("doi:")
                || lower.ends_with("arxiv:")
                || doi_continues_on_next_line(line, next));
        if join {
            // Word hyphenation drops the inserted hyphen; a DOI keeps
            // its own. Everything else joins with no separator.
            if line.ends_with('-') && !doi_context {
                out.pop();
            }
        } else {
            out.push('\n');
        }
    }
    out
}

/// A DOI at the end of `line` whose suffix plainly continues as the
/// single token on `next` (`10.1000/abc` / `def-123`). Deliberately
/// narrow: a lone page number or year on the next line must not be
/// glued onto a footer DOI.
fn doi_continues_on_next_line(line: &str, next: &str) -> bool {
    let Some(at) = line.rfind("10.") else {
        return false;
    };
    let tail = &line[at..];
    if tail.contains(char::is_whitespace) || !tail.contains('/') {
        return false;
    }
    !next.contains(char::is_whitespace)
        && next.len() >= 3
        && next
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'))
        && next.contains(['.', '-', '_'])
        && next
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c == '.')
}

/// Trim sentence punctuation clinging to an identifier in prose. A
/// trailing `)` drops only when unbalanced, so DOIs that genuinely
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

/// Parse a DOI starting at the `10.` in `s`, tolerating the spaces
/// and `%2F` encoding PDF text extraction and doi.org links produce
/// (`10.1000 / xyz`, `10.1000%2Fxyz`).
fn doi_at_loose(s: &str) -> Option<String> {
    let rest = s.strip_prefix("10.")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(4..=9).contains(&digits) {
        return None;
    }
    let mut tail = rest[digits..].trim_start();
    if let Some(encoded) = tail
        .strip_prefix("%2F")
        .or_else(|| tail.strip_prefix("%2f"))
    {
        tail = encoded;
    } else {
        tail = tail.strip_prefix('/')?;
    }
    let suffix = tail.trim_start();
    let end = suffix
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
        .unwrap_or(suffix.len());
    let suffix = trim_trailing(&suffix[..end]);
    (!suffix.is_empty()).then(|| format!("10.{}/{}", &rest[..digits], suffix))
}

/// Find the paper's DOI in first-pages text. A DOI announced by a
/// `doi:` / `doi.org` marker wins over a bare one (headers cite other
/// works bare); within each class the earliest wins.
#[must_use]
pub fn extract_doi(text: &str) -> Option<String> {
    let repaired = repair_line_breaks(text);
    let lower = repaired.to_ascii_lowercase();
    let mut first_bare: Option<String> = None;
    let mut from = 0;
    while let Some(rel) = repaired[from..].find("10.") {
        let at = from + rel;
        let glued = at > 0
            && (repaired.as_bytes()[at - 1].is_ascii_digit()
                || repaired.as_bytes()[at - 1] == b'.');
        if !glued && let Some(doi) = doi_at_loose(&repaired[at..]) {
            let before = &lower[at.saturating_sub(32)..at];
            if before.contains("doi") {
                return Some(doi);
            }
            if first_bare.is_none() {
                first_bare = Some(doi);
            }
        }
        from = at + 3;
    }
    first_bare
}

/// Find an arXiv id announced the ways first pages announce it: the
/// side stamp (`arXiv:2401.01234v2 [cs.CL] 15 Jan 2024`), an
/// `arxiv.org/abs/…` or `/pdf/…` link, or a DataCite arXiv DOI. A
/// bare new-style id in prose is not matched — it is
/// indistinguishable from a number.
#[must_use]
pub fn extract_arxiv_id(text: &str) -> Option<String> {
    let repaired = repair_line_breaks(text);
    if let Some(doi) = extract_doi(&repaired)
        && let Some(rest) = doi.to_ascii_lowercase().strip_prefix("10.48550/arxiv.")
        && let Some(id) = normalize_arxiv_id(rest)
    {
        return Some(id);
    }
    let lower = repaired.to_ascii_lowercase();
    for marker in ["arxiv.org/abs/", "arxiv.org/pdf/", "arxiv:"] {
        let mut from = 0;
        while let Some(rel) = lower[from..].find(marker) {
            let at = from + rel + marker.len();
            let rest = repaired[at..].trim_start();
            let token = rest
                .split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
                .next()
                .unwrap_or("");
            if let Some(id) = normalize_arxiv_id(trim_trailing(token)) {
                return Some(id);
            }
            from = at;
        }
    }
    None
}

/// Find an ISBN in first-pages text: an `ISBN …` label (title pages,
/// copyright pages) first, then a bare checksum-valid ISBN-13.
/// Checksum validation in [`normalize_isbn`] keeps random digit
/// strings from being mistaken for a book.
#[must_use]
pub fn extract_isbn(text: &str) -> Option<String> {
    let repaired = repair_line_breaks(text);
    let lower = repaired.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("isbn") {
        let mut at = from + rel + 4;
        // Skip the `-13` / `-10` / ` 13:` flavour suffix on the label.
        let after = &repaired[at..];
        for flavour in ["-13", "-10", " 13", " 10"] {
            if after.starts_with(flavour) {
                at += flavour.len();
                break;
            }
        }
        if let Some(isbn) = isbn_after_label(&repaired[at..]) {
            return Some(isbn);
        }
        from = at;
    }
    // Bare ISBN-13: a 978/979 token (hyphens allowed) whose checksum
    // validates.
    for token in repaired.split_whitespace() {
        let token = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        if (token.starts_with("978") || token.starts_with("979"))
            && let Some(isbn) = normalize_isbn(token)
        {
            return Some(isbn);
        }
    }
    None
}

/// Read the ISBN following a label: hyphen/space-separated digit
/// groups totalling 10 or 13 digits, stopping at the first token
/// that is not part of the number.
fn isbn_after_label(after: &str) -> Option<String> {
    let mut digits = String::new();
    for token in after.split_whitespace().take(6) {
        let token = token.trim_start_matches([':', '=']);
        let token = trim_trailing(token);
        let isbn_like = !token.is_empty()
            && token
                .chars()
                .all(|c| c.is_ascii_digit() || c == '-' || c == 'X' || c == 'x')
            && token.chars().any(|c| c.is_ascii_digit());
        if !isbn_like {
            break;
        }
        digits.extend(
            token
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == 'X' || *c == 'x'),
        );
        if digits.len() == 10 || digits.len() == 13 {
            return normalize_isbn(&digits);
        }
        if digits.len() > 13 {
            return None;
        }
    }
    None
}

/// Collapse whitespace and trim one extracted line.
fn clean_line(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Lines that are furniture, not title: headers, footers, labels,
/// affiliations, dates.
fn is_junk_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if line.chars().filter(|c| c.is_alphabetic()).count() < 8 {
        return true;
    }
    if line.contains('@') || lower.contains("http") || lower.starts_with("www.") {
        return true;
    }
    const PREFIXES: &[&str] = &[
        "abstract",
        "keywords",
        "key words",
        "introduction",
        "references",
        "acknowledg",
        "copyright",
        "©",
        "doi",
        "arxiv",
        "isbn",
        "issn",
        "volume",
        "vol.",
        "issue",
        "received",
        "accepted",
        "published",
        "available online",
        "correspondence",
        "corresponding author",
        "department of",
        "school of",
        "faculty of",
        "university",
        "institute of",
        "college of",
        "contents",
        "chapter ",
        "proceedings of",
        "journal of",
        "transactions on",
        "annals of",
        "lecture notes",
    ];
    if PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    // A journal running head: venue + year/volume/pages furniture.
    let has_year = lower
        .split(|c: char| !c.is_ascii_digit())
        .any(|w| w.len() == 4 && w.parse::<i32>().is_ok_and(|y| (1900..=2100).contains(&y)));
    if has_year
        && ["vol", "volume", "issue", "pp.", "pages", "©", "copyright"]
            .iter()
            .any(|w| lower.contains(w))
    {
        return true;
    }
    // Mostly digits/punctuation (page furniture, dates, formulae).
    let alpha = line.chars().filter(|c| c.is_alphabetic()).count();
    alpha * 2 < line.chars().count()
}

/// `Jane Doe, John Smith and Ana Lee` — capitalised names separated
/// by commas. A title-case title with commas is the known false
/// positive; requiring every word capitalised keeps it rare.
fn is_author_line(line: &str) -> bool {
    if !line.contains(',') {
        return false;
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    words.len() >= 2
        && words.iter().all(|w| {
            let w = w.trim_matches(|c: char| !c.is_alphabetic());
            w.is_empty()
                || w == "and"
                || w == "&"
                || w.chars().next().is_some_and(char::is_uppercase)
        })
        && line.chars().filter(|c| c.is_ascii_digit()).count() <= 4
}

/// A line that could be (part of) a title.
fn is_plausible_title_line(line: &str) -> bool {
    let words = line.split_whitespace().count();
    (2..=24).contains(&words) && line.len() <= 220 && !is_junk_line(line) && !is_author_line(line)
}

/// Join title lines, undoing end-of-line hyphenation.
fn join_title_lines(lines: &[String]) -> String {
    let mut title = String::new();
    for line in lines {
        if title.is_empty() {
            title.push_str(line);
        } else if title.ends_with('-') {
            title.pop();
            title.push_str(line);
        } else {
            title.push(' ');
            title.push_str(line);
        }
    }
    clean_line(&title)
}

/// Title from the largest lines, when line heights carry signal:
/// the title is set in the biggest type on the page, so the first
/// cluster of near-maximum-height plausible lines is the title and
/// the journal header / authors (smaller) fall away.
fn large_line_title(lines: &[PdfLine]) -> Option<String> {
    let plausible: Vec<(usize, String, f32)> = lines
        .iter()
        .take(40)
        .enumerate()
        .map(|(i, l)| (i, clean_line(&l.text), l.height))
        .filter(|(_, text, height)| *height > 0.0 && is_plausible_title_line(text))
        .collect();
    if plausible.len() < 3 {
        return None;
    }
    let mut heights: Vec<f32> = plausible.iter().map(|(_, _, h)| *h).collect();
    heights.sort_by(f32::total_cmp);
    let median = heights[heights.len() / 2];
    let max = *heights.last()?;
    // No signal when everything is one size (plain-text extraction).
    if max < median * 1.3 {
        return None;
    }
    let threshold = max * 0.85;
    let start = plausible.iter().position(|(_, _, h)| *h >= threshold)?;
    let mut picked: Vec<String> = Vec::new();
    let mut last_index = plausible[start].0;
    for (index, text, height) in &plausible[start..] {
        if *height >= threshold && *index <= last_index + 2 && picked.len() < 4 {
            picked.push(text.clone());
            last_index = *index;
        } else if !picked.is_empty() {
            break;
        }
    }
    let title = join_title_lines(&picked);
    (title.len() >= 10).then_some(title)
}

/// Best-guess title from plain first-pages text: skip furniture and
/// an all-caps running head, take the first plausible line, and join
/// following lines while they still look like title rather than
/// authors, an abstract sentence or a heading.
#[must_use]
pub fn title_candidate(text: &str) -> Option<String> {
    let repaired = repair_line_breaks(text);
    let lines: Vec<String> = repaired.lines().take(40).map(clean_line).collect();
    let plausible: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| is_plausible_title_line(l))
        .map(|(i, _)| i)
        .collect();
    let mut start = *plausible.first()?;
    // An all-caps first line with a mixed-case candidate close behind
    // is a journal running head, not the title.
    let first = &lines[start];
    let all_caps = first.chars().any(char::is_alphabetic) && !first.chars().any(char::is_lowercase);
    if all_caps
        && let Some(&next) = plausible
            .iter()
            .find(|&&i| i > start && i <= start + 8 && lines[i].chars().any(char::is_lowercase))
    {
        start = next;
    }
    let mut picked = vec![lines[start].clone()];
    let mut index = start + 1;
    while picked.len() < 3 && index < lines.len() && index <= start + 4 {
        let line = &lines[index];
        index += 1;
        if line.is_empty() {
            continue;
        }
        if !is_plausible_title_line(line) {
            break;
        }
        let current = join_title_lines(&picked);
        let sentence_like = line.ends_with('.') && line.split_whitespace().count() > 8;
        let continues = current.ends_with(':')
            || current.ends_with('-')
            || line.chars().next().is_some_and(char::is_lowercase)
            || !sentence_like;
        if !continues || current.len() + line.len() > 200 {
            break;
        }
        // One wrapped line is normal; a third needs a strong signal,
        // otherwise the abstract's first sentence joins the title.
        if picked.len() == 2
            && !(current.ends_with(':')
                || current.ends_with('-')
                || line.chars().next().is_some_and(char::is_lowercase))
        {
            break;
        }
        picked.push(line.clone());
    }
    let title = join_title_lines(&picked);
    (title.len() >= 10).then_some(title)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A realistic journal first page: running head, title over two
    /// lines, authors, affiliation, abstract, DOI in the footer.
    const JOURNAL_PAGE: &str = "\
Journal of Examples 12 (2024) 123-145
Neural Widgets Learn to
Sort Themselves Out
Jane Doe, John Smith and Ana Lee
Department of Examples, Example University
Abstract
We show that neural widgets sort themselves out when trained
on enough examples, and we measure the effect carefully.
Keywords: widgets, sorting
© 2024 Example Press. https://doi.org/10.1000/example.2024.123";

    #[test]
    fn journal_page_doi_in_footer_and_title() {
        let found = identify_pdf_text(JOURNAL_PAGE);
        assert_eq!(found.doi.as_deref(), Some("10.1000/example.2024.123"));
        assert_eq!(
            found.title_candidate.as_deref(),
            Some("Neural Widgets Learn to Sort Themselves Out")
        );
        assert_eq!(
            found.primary_identifier(),
            Some(Identifier::Doi("10.1000/example.2024.123".into()))
        );
    }

    #[test]
    fn doi_org_link_broken_across_lines() {
        let text = "Some Paper Title Here\nJane Doe\nAvailable at https://doi.org/10.1000/\nexample.2024.123 for readers.";
        assert_eq!(
            extract_doi(text).as_deref(),
            Some("10.1000/example.2024.123")
        );
        // `doi:` label alone at the end of a line.
        let text = "Some Paper Title Here\ndoi:\n10.1000/example.2024.123";
        assert_eq!(
            extract_doi(text).as_deref(),
            Some("10.1000/example.2024.123")
        );
    }

    #[test]
    fn hyphenated_line_breaks() {
        // A DOI broken after its own hyphen keeps the hyphen.
        let text = "Title of the Paper\nDOI: 10.1000/jour-\nnal.2024.123";
        assert_eq!(
            extract_doi(text).as_deref(),
            Some("10.1000/jour-nal.2024.123")
        );
        // A hyphenated title word rejoins without the hyphen.
        let text = "Identifica-\ntion of Dropped Papers\nJane Doe\nAbstract\nText.";
        assert_eq!(
            title_candidate(text).as_deref(),
            Some("Identification of Dropped Papers")
        );
        // A suffix continuing as one token on the next line.
        let text = "Title of the Paper\n10.1000/example\n.2024.123";
        assert_eq!(
            extract_doi(text).as_deref(),
            Some("10.1000/example.2024.123")
        );
    }

    #[test]
    fn arxiv_stamp_and_datacite_doi() {
        let text = "arXiv:2401.01234v2 [cs.CL] 15 Jan 2024\nAttention Widgets Are All You Need\nJane Doe\nAbstract\nText.";
        let found = identify_pdf_text(text);
        assert_eq!(found.arxiv_id.as_deref(), Some("2401.01234"));
        assert_eq!(
            found.title_candidate.as_deref(),
            Some("Attention Widgets Are All You Need")
        );
        assert_eq!(
            found.primary_identifier(),
            Some(Identifier::Arxiv("2401.01234".into()))
        );
        // The DataCite DOI form resolves through arXiv.
        let found = identify_pdf_text("Title Here Now\ndoi:10.48550/arXiv.2401.01234");
        assert_eq!(found.arxiv_id.as_deref(), Some("2401.01234"));
        assert_eq!(
            found.primary_identifier(),
            Some(Identifier::Arxiv("2401.01234".into()))
        );
    }

    #[test]
    fn isbn_on_a_book_title_page() {
        let text = "The Example Book of Widgets\nSecond Edition\nJane Doe\nExample Press\nISBN-13: 978-0-13-468599-1\nPrinted in Exampleland";
        let found = identify_pdf_text(text);
        assert_eq!(found.isbn.as_deref(), Some("9780134685991"));
        assert_eq!(
            found.primary_identifier(),
            Some(Identifier::Isbn("9780134685991".into()))
        );
        // ISBN-10 normalises to ISBN-13; a bad checksum is not an ISBN.
        assert_eq!(
            extract_isbn("ISBN 0-306-40615-2").as_deref(),
            Some("9780306406157")
        );
        assert_eq!(extract_isbn("ISBN 978-0-13-468599-2"), None);
        assert_eq!(
            extract_isbn("Order number 9780134685991 today").as_deref(),
            Some("9780134685991")
        );
    }

    #[test]
    fn no_identifier_still_yields_a_title() {
        let text = "Workshop Notes on Widget Sorting\nJane Doe\nAbstract\nWe met and talked about widgets at length.";
        let found = identify_pdf_text(text);
        assert_eq!(found.doi, None);
        assert_eq!(found.arxiv_id, None);
        assert_eq!(found.isbn, None);
        assert_eq!(found.primary_identifier(), None);
        assert_eq!(
            found.title_candidate.as_deref(),
            Some("Workshop Notes on Widget Sorting")
        );
    }

    #[test]
    fn furniture_only_yields_nothing() {
        let text = "© 2024 Example Press\nAbstract\nKeywords: widgets\n123";
        let found = identify_pdf_text(text);
        assert!(found.is_empty(), "{found:?}");
        // A bare number that looks arXiv-shaped is not an identifier.
        assert_eq!(extract_arxiv_id("version 2401.01234 of the build"), None);
        assert_eq!(extract_doi("call 10.1000 for details"), None);
    }

    #[test]
    fn marked_doi_wins_over_a_bare_citation() {
        let text = "Building on 10.9999/earlier.work we present\nWidgets Revisited at Length\nJane Doe\ndoi: 10.1000/this.paper";
        assert_eq!(extract_doi(text).as_deref(), Some("10.1000/this.paper"));
    }

    #[test]
    fn largest_lines_are_the_title() {
        let line = |text: &str, height: f32| PdfLine {
            text: text.into(),
            height,
        };
        let lines = vec![
            line("Journal of Examples", 10.0),
            line("Neural Widgets Learn to", 22.0),
            line("Sort Themselves Out", 22.0),
            line("Jane Doe, John Smith", 12.0),
            line("Department of Examples", 10.0),
            line("Abstract", 11.0),
            line("We show that widgets sort themselves out.", 11.0),
            line("doi: 10.1000/example.2024.123", 9.0),
        ];
        let found = identify_pdf_lines(&lines);
        assert_eq!(
            found.title_candidate.as_deref(),
            Some("Neural Widgets Learn to Sort Themselves Out")
        );
        assert_eq!(found.doi.as_deref(), Some("10.1000/example.2024.123"));
        // Uniform heights carry no signal: the text heuristic runs.
        let flat: Vec<PdfLine> = lines
            .iter()
            .map(|l| PdfLine {
                text: l.text.clone(),
                height: 11.0,
            })
            .collect();
        assert_eq!(
            identify_pdf_lines(&flat).title_candidate.as_deref(),
            Some("Neural Widgets Learn to Sort Themselves Out")
        );
    }
}
