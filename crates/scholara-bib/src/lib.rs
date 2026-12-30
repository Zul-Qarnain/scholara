//! Bibliographic interchange: export and import for the formats other
//! reference managers speak.
//!
//! Export: BibLaTeX ([`export_biblatex`]), BibTeX, RIS, CSL-JSON and CSV.
//! Import: BibTeX, RIS, CSL-JSON and CSV. Every format carries what the `Item` model
//! holds, including container, volume/issue/pages, publisher,
//! ISBN/ISSN/edition and arXiv/PMID identifiers.
//!
//! Formatted citations ([`mod@cite`]): hand-written APA 7, MLA 9,
//! Chicago author-date, IEEE and Vancouver renderers — in-text
//! citations and bibliographies, plain text and HTML.

pub mod cite;
mod export;
mod import;

pub use cite::{
    Style, format_bibliography, format_bibliography_entry, format_bibliography_entry_html,
    format_bibliography_html, format_citation, format_citation_html, format_citation_numbered,
    format_citation_numbered_html,
};
pub use export::{export_bibtex, export_csl_json, export_csv, export_ris};
pub use import::{ImportOutcome, import_bibtex, import_csl_json, import_csv, import_ris};

use biblatex::{Bibliography, Entry, EntryType, Person};
use scholara_models::{Item, ItemType};
use thiserror::Error;

/// Bib errors.
#[derive(Debug, Error)]
pub enum BibError {
    /// Unsupported item shape for export.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// Malformed BibTeX/RIS input.
    #[error("parse error: {0}")]
    Parse(String),
}

fn entry_type(t: &ItemType) -> EntryType {
    match t {
        ItemType::JournalArticle => EntryType::Article,
        ItemType::ConferencePaper => EntryType::InProceedings,
        ItemType::Book => EntryType::Book,
        ItemType::BookSection => EntryType::InBook,
        ItemType::Thesis => EntryType::PhdThesis,
        ItemType::Report => EntryType::TechReport,
        ItemType::WebPage
        | ItemType::Preprint
        | ItemType::Attachment
        | ItemType::Note
        | ItemType::Other(_) => EntryType::Misc,
    }
}

/// Stable citation key: `<family><year><first-word>`, ASCII alnum only,
/// falling back to the item id prefix.
pub(crate) fn cite_key(item: &Item) -> String {
    let alnum = |s: &str| {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
    };
    let family = item
        .creators
        .first()
        .map(|c| alnum(&c.family_name))
        .unwrap_or_default();
    let year = item.year.map(|y| y.to_string()).unwrap_or_default();
    let word = item
        .title
        .split_whitespace()
        .next()
        .map(alnum)
        .unwrap_or_default();
    let key = format!("{family}{year}{word}").to_lowercase();
    if key.len() >= 4 {
        key
    } else {
        format!("item-{}", item.id.get(..8).unwrap_or(&item.id))
    }
}

/// Export items as a BibLaTeX document string.
pub fn export_biblatex(items: &[Item]) -> Result<String, BibError> {
    let mut bib = Bibliography::new();
    for item in items {
        let mut entry = Entry::new(cite_key(item), entry_type(&item.item_type));
        entry.set_as("title", &item.title);
        if !item.creators.is_empty() {
            let people: Vec<Person> = item
                .creators
                .iter()
                .map(|c| Person {
                    name: c.family_name.clone(),
                    given_name: c.given_name.clone(),
                    prefix: String::new(),
                    suffix: String::new(),
                })
                .collect();
            entry.set_as("author", &people);
        }
        if let Some(year) = item.year {
            entry.set_as("year", &(year as i64));
        }
        if let Some(date) = &item.date {
            entry.set_as("date", date);
        }
        if let Some(container) = &item.container_title {
            let field = match item.item_type {
                ItemType::JournalArticle => "journaltitle",
                ItemType::ConferencePaper | ItemType::BookSection => "booktitle",
                _ => "series",
            };
            entry.set_as(field, container);
        }
        if let Some(v) = &item.volume {
            entry.set_as("volume", v);
        }
        if let Some(v) = &item.issue {
            entry.set_as("number", v);
        }
        if let Some(v) = &item.pages {
            entry.set_as("pages", v);
        }
        if let Some(v) = &item.publisher {
            entry.set_as("publisher", v);
        }
        if let Some(v) = &item.edition {
            entry.set_as("edition", v);
        }
        if let Some(v) = &item.isbn {
            entry.set_as("isbn", v);
        }
        if let Some(v) = &item.issn {
            entry.set_as("issn", v);
        }
        if let Some(doi) = &item.doi {
            entry.set_as("doi", doi);
        }
        if let Some(arxiv) = &item.arxiv_id {
            entry.set_as("eprint", arxiv);
            entry.set_as("eprinttype", &"arxiv".to_string());
        }
        if let Some(url) = &item.url {
            entry.set_as("url", url);
        }
        if let Some(abs) = &item.abstract_text {
            entry.set_as("abstract", abs);
        }
        if !item.tags.is_empty() {
            entry.set_as("keywords", &item.tags.join(", "));
        }
        bib.insert(entry);
    }
    Ok(bib.to_biblatex_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use scholara_models::Creator;

    fn sample() -> Item {
        let mut it =
            Item::new(ItemType::JournalArticle, "Deep Learning", 1_700_000_000_000).unwrap();
        it.year = Some(2016);
        it.doi = Some("10.1000/xyz".into());
        it.creators.push(Creator {
            id: "x".into(),
            given_name: "Ian".into(),
            family_name: "Goodfellow".into(),
            role: "author".into(),
        });
        it
    }

    #[test]
    fn exports_valid_biblatex() {
        let out = export_biblatex(&[sample()]).unwrap();
        assert!(out.contains("@article{goodfellow2016deep"), "got:\n{out}");
        assert!(out.contains("Goodfellow"));
        assert!(out.contains("2016"));
    }

    #[test]
    fn empty_exports_empty() {
        assert!(export_biblatex(&[]).unwrap().trim().is_empty());
        assert!(export_bibtex(&[]).unwrap().is_empty());
        assert!(export_ris(&[]).unwrap().is_empty());
        assert_eq!(export_csl_json(&[]).unwrap(), "[]");
        assert!(export_csv(&[]).unwrap().starts_with("id,type,title"));
    }

    /// A fake item with every field the model holds, plus characters
    /// each format must escape.
    fn full_sample() -> Item {
        let mut it = Item::new(
            ItemType::JournalArticle,
            "Widgets & Gadgets: 100% {Reproducible}",
            1_700_000_000_000,
        )
        .unwrap();
        it.year = Some(2024);
        it.date = Some("2024-03-15".into());
        it.doi = Some("10.1000/example.1".into());
        it.url = Some("https://example.org/widgets".into());
        it.abstract_text = Some("A study, with \"quotes\" and\na newline.".into());
        it.container_title = Some("Journal of Examples".into());
        it.volume = Some("12".into());
        it.issue = Some("3".into());
        it.pages = Some("123-145".into());
        it.publisher = Some("Example Press".into());
        it.isbn = Some("9780306406157".into());
        it.issn = Some("2049-3630".into());
        it.edition = Some("2nd".into());
        it.arxiv_id = Some("2401.00001".into());
        it.pmid = Some("12345678".into());
        it.tags = vec!["widgets".into(), "gadgets".into()];
        it.creators = vec![
            Creator {
                id: "a".into(),
                given_name: "Jane".into(),
                family_name: "Doe".into(),
                role: "author".into(),
            },
            Creator {
                id: "b".into(),
                given_name: "John Q.".into(),
                family_name: "Smith".into(),
                role: "author".into(),
            },
        ];
        it
    }

    fn assert_same_core(original: &Item, back: &Item) {
        assert_eq!(back.title, original.title);
        assert_eq!(back.year, original.year);
        assert_eq!(back.doi, original.doi);
        assert_eq!(back.url, original.url);
        assert_eq!(back.container_title, original.container_title);
        assert_eq!(back.volume, original.volume);
        assert_eq!(back.issue, original.issue);
        assert_eq!(back.pages, original.pages);
        assert_eq!(back.publisher, original.publisher);
        assert_eq!(back.edition, original.edition);
        assert_eq!(back.pmid, original.pmid);
        let names = |it: &Item| {
            it.creators
                .iter()
                .map(|c| (c.family_name.clone(), c.given_name.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(back), names(original));
    }

    #[test]
    fn bibtex_round_trip() {
        let item = full_sample();
        let text = export_bibtex(std::slice::from_ref(&item)).unwrap();
        assert!(text.contains("@article{doe2024widgets"), "got:\n{text}");
        assert!(text.contains(r"Widgets \& Gadgets: 100\% \{Reproducible\}"));
        assert!(text.contains("Doe, Jane and Smith, John Q."));
        let back = import_bibtex(&text, 0).unwrap();
        assert_eq!(back.len(), 1);
        assert_same_core(&item, &back[0]);
        assert_eq!(back[0].item_type, ItemType::JournalArticle);
        assert_eq!(back[0].tags, item.tags);
        assert_eq!(back[0].isbn, item.isbn);
        assert_eq!(back[0].issn, item.issn);
        assert_eq!(back[0].arxiv_id, item.arxiv_id);
    }

    #[test]
    fn ris_round_trip() {
        let item = full_sample();
        let text = export_ris(std::slice::from_ref(&item)).unwrap();
        assert!(text.starts_with("TY  - JOUR\n"), "got:\n{text}");
        assert!(text.contains("AU  - Doe, Jane\n"));
        assert!(text.contains("PY  - 2024\n"));
        assert!(text.contains("DO  - 10.1000/example.1\n"));
        assert!(text.trim_end().ends_with("ER  -"));
        // No raw newline may leak into a field value.
        assert!(text.contains("AB  - A study, with \"quotes\" and a newline.\n"));
        let back = import_ris(&text, 0).unwrap();
        assert_eq!(back.len(), 1);
        assert_same_core(&item, &back[0]);
        assert_eq!(back[0].tags, item.tags);
        assert_eq!(back[0].isbn, item.isbn);
    }

    #[test]
    fn csl_json_structure() {
        let text = export_csl_json(&[full_sample()]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let rec = &v[0];
        assert_eq!(rec["type"], "article-journal");
        assert_eq!(rec["title"], "Widgets & Gadgets: 100% {Reproducible}");
        assert_eq!(rec["author"][0]["family"], "Doe");
        assert_eq!(rec["author"][0]["given"], "Jane");
        assert_eq!(rec["author"][1]["family"], "Smith");
        assert_eq!(
            rec["issued"]["date-parts"][0],
            serde_json::json!([2024, 3, 15])
        );
        assert_eq!(rec["container-title"], "Journal of Examples");
        assert_eq!(rec["volume"], "12");
        assert_eq!(rec["issue"], "3");
        assert_eq!(rec["page"], "123-145");
        assert_eq!(rec["publisher"], "Example Press");
        assert_eq!(rec["ISBN"], "9780306406157");
        assert_eq!(rec["ISSN"], "2049-3630");
        assert_eq!(rec["PMID"], "12345678");
        assert_eq!(rec["DOI"], "10.1000/example.1");
        assert_eq!(rec["URL"], "https://example.org/widgets");
    }

    #[test]
    fn csv_rfc4180_quoting() {
        let text = export_csv(&[full_sample()]).unwrap();
        let mut lines = text.split("\r\n");
        assert_eq!(
            lines.next().unwrap(),
            "id,type,title,authors,year,date,container_title,volume,issue,pages,publisher,isbn,issn,edition,doi,arxiv_id,pmid,url,abstract,tags,collections"
        );
        let row = lines.next().unwrap();
        // Title has a comma-free but brace/ampersand text: unquoted is fine.
        assert!(
            row.contains("Widgets & Gadgets: 100% {Reproducible}"),
            "{row}"
        );
        // Authors contain commas, abstract has quotes + newline: quoted,
        // inner quotes doubled, newline kept inside the quoted field.
        assert!(text.contains("\"Doe, Jane; Smith, John Q.\""), "{text}");
        assert!(
            text.contains("\"A study, with \"\"quotes\"\" and\na newline.\""),
            "{text}"
        );
        assert!(text.ends_with("\r\n"));
    }

    #[test]
    fn bibtex_import_shapes() {
        let text = r#"
@book{doe2020,
  title = {A {Nested} Title},
  author = {Doe, Jane and John Q. Smith and Plato},
  year = 2020,
  doi = "10.1000/book.1",
}
@inproceedings{smith21,
  title = "On Widgets",
  author = {Smith, John},
  year = {2021},
  url = {https://example.org/conf},
  abstract = {We study widgets.},
}
@misc{note,
  title = {A Note},
  date = {2023-05-01},
}
@comment{ignored}
"#;
        let items = import_bibtex(text, 0).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].item_type, ItemType::Book);
        assert_eq!(items[0].title, "A Nested Title");
        assert_eq!(items[0].creators.len(), 3);
        assert_eq!(items[0].creators[1].family_name, "Smith");
        assert_eq!(items[0].creators[1].given_name, "John Q.");
        assert_eq!(items[0].creators[2].family_name, "Plato");
        assert_eq!(items[0].year, Some(2020));
        assert_eq!(items[1].item_type, ItemType::ConferencePaper);
        assert_eq!(items[1].abstract_text.as_deref(), Some("We study widgets."));
        // Year derived from the date when no year field exists.
        assert_eq!(items[2].year, Some(2023));
    }

    #[test]
    fn ris_import_shapes() {
        let text = "TY  - CONF\n\
                    TI  - On Widgets\n\
                    AU  - Doe, Jane\n\
                    AU  - John Q. Smith\n\
                    PY  - 2021\n\
                    DO  - 10.1000/conf.1\n\
                    UR  - https://example.org/conf\n\
                    AB  - We study\n\
                    widgets at length.\n\
                    KW  - widgets\n\
                    ER  - \n\
                    \n\
                    TY  - BOOK\n\
                    T1  - The Widget Book\n\
                    A1  - Doe, Jane\n\
                    Y1  - 2020/01/02\n\
                    ER  - \n";
        let items = import_ris(text, 0).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].item_type, ItemType::ConferencePaper);
        assert_eq!(items[0].creators.len(), 2);
        assert_eq!(items[0].creators[1].family_name, "Smith");
        assert_eq!(
            items[0].abstract_text.as_deref(),
            Some("We study widgets at length.")
        );
        assert_eq!(items[1].item_type, ItemType::Book);
        assert_eq!(items[1].title, "The Widget Book");
        assert_eq!(items[1].year, Some(2020));
    }

    #[test]
    fn csl_json_round_trip() {
        let mut item = full_sample();
        item.creators.push(Creator {
            id: "ed".into(),
            given_name: "Edith".into(),
            family_name: "Editor".into(),
            role: "editor".into(),
        });
        let text = export_csl_json(std::slice::from_ref(&item)).unwrap();
        let outcome = import_csl_json(&text, 0).unwrap();
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(outcome.duplicates_skipped, 0);
        assert_eq!(outcome.items.len(), 1);
        let back = &outcome.items[0];
        assert_same_core(&item, back);
        assert_eq!(back.item_type, ItemType::JournalArticle);
        assert_eq!(back.date.as_deref(), Some("2024-03-15"));
        assert_eq!(back.isbn, item.isbn);
        assert_eq!(back.issn, item.issn);
        assert_eq!(back.arxiv_id, item.arxiv_id);
        assert_eq!(back.tags, item.tags);
        assert_eq!(back.creators.len(), 3);
        assert_eq!(back.creators[2].role, "editor");
        assert_eq!(back.creators[2].family_name, "Editor");
    }

    #[test]
    fn csl_json_shapes_and_dedupe() {
        // Fake records: numeric volume, literal creator, literal date,
        // keyword list, a duplicate DOI, and a title-less record.
        let text = r#"[
          {"type":"paper-conference","title":"On Widgets",
           "author":[{"family":"Doe","given":"Jane"},{"literal":"Plato"}],
           "issued":{"date-parts":[[2021,5]]},
           "container-title":"Proc. Widgets","volume":7,"page":"1-9",
           "DOI":"10.1000/conf.1","keyword":["widgets","gadgets"]},
          {"type":"book","title":"On Widgets (again)","DOI":"https://doi.org/10.1000/CONF.1"},
          {"type":"thesis","title":"Widget Thesis","issued":{"literal":"March 2020"}},
          {"type":"book","author":[{"family":"NoTitle"}]}
        ]"#;
        let outcome = import_csl_json(text, 0).unwrap();
        assert_eq!(outcome.items.len(), 2);
        assert_eq!(outcome.duplicates_skipped, 1);
        assert_eq!(outcome.errors.len(), 1);
        assert!(
            outcome.errors[0].contains("record 4"),
            "{:?}",
            outcome.errors
        );
        let first = &outcome.items[0];
        assert_eq!(first.item_type, ItemType::ConferencePaper);
        assert_eq!(first.volume.as_deref(), Some("7"));
        assert_eq!(first.date.as_deref(), Some("2021-05"));
        assert_eq!(first.year, Some(2021));
        assert_eq!(first.creators[1].family_name, "Plato");
        assert_eq!(first.tags, vec!["widgets".to_owned(), "gadgets".to_owned()]);
        assert_eq!(outcome.items[1].year, Some(2020));
        assert_eq!(outcome.items[1].date, None);
        // Not an array / not JSON: fatal, like malformed BibTeX.
        assert!(import_csl_json("{\"title\":\"x\"}", 0).is_err());
        assert!(import_csl_json("not json", 0).is_err());
        assert!(import_csl_json("", 0).unwrap().items.is_empty());
    }

    #[test]
    fn csv_round_trip() {
        let mut item = full_sample();
        item.collections = vec!["col-1".into(), "col-2".into()];
        let text = export_csv(std::slice::from_ref(&item)).unwrap();
        let outcome = import_csv(&text, 0).unwrap();
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(outcome.items.len(), 1);
        let back = &outcome.items[0];
        assert_same_core(&item, back);
        assert_eq!(back.item_type, ItemType::JournalArticle);
        assert_eq!(back.date, item.date);
        assert_eq!(back.abstract_text, item.abstract_text);
        assert_eq!(back.isbn, item.isbn);
        assert_eq!(back.issn, item.issn);
        assert_eq!(back.arxiv_id, item.arxiv_id);
        assert_eq!(back.tags, item.tags);
        assert_eq!(back.collections, item.collections);
        // Fresh id: the exported id column is not reused.
        assert_ne!(back.id, item.id);
    }

    #[test]
    fn csv_variants_and_malformed_rows() {
        // Variant headers, quoted commas/quotes, `and`-joined authors,
        // first/last page, a short row, a title-less row, a duplicate
        // title, and an unterminated quote at the end: good rows
        // import, bad rows are reported, nothing is fatal.
        let text = "Title,Author,Publication Year,Journal,First Page,Last Page,Keywords,DOI\n\
                    \"Widgets, Revisited\",\"Doe, Jane and John Q. Smith\",2024,Journal of Examples,10,20,\"widgets; gadgets\",10.1000/w.1\n\
                    Short Row,Doe Jane,2024\n\
                    ,Doe Jane,2024,Journal of Examples,1,2,,\n\
                    widgets revisited,Doe Jane,2025,Journal of Examples,30,40,,\n\
                    \"Unterminated,Doe Jane,2024\n";
        let outcome = import_csv(text, 0).unwrap();
        assert_eq!(outcome.items.len(), 1, "{:?}", outcome.errors);
        assert_eq!(outcome.duplicates_skipped, 1);
        assert_eq!(outcome.errors.len(), 3, "{:?}", outcome.errors);
        assert!(outcome.errors.iter().any(|e| e.contains("record 3")));
        assert!(outcome.errors.iter().any(|e| e.contains("record 4")));
        assert!(outcome.errors.iter().any(|e| e.contains("unterminated")));
        let item = &outcome.items[0];
        assert_eq!(item.title, "Widgets, Revisited");
        assert_eq!(item.creators.len(), 2);
        assert_eq!(item.creators[1].family_name, "Smith");
        assert_eq!(item.year, Some(2024));
        assert_eq!(item.container_title.as_deref(), Some("Journal of Examples"));
        assert_eq!(item.pages.as_deref(), Some("10-20"));
        assert_eq!(item.tags, vec!["widgets".to_owned(), "gadgets".to_owned()]);
        // No title column at all is fatal; empty input is not.
        assert!(import_csv("name,year\nWidgets,2024\n", 0).is_err());
        assert!(import_csv("", 0).unwrap().items.is_empty());
    }

    #[test]
    fn malformed_input_errors_not_panics() {
        for bad in [
            "@article{key, title = {Unclosed",
            "@article{key, author = {Doe, Jane}}",
            "@article key, title = {No braces}}",
            "just some prose, no entries",
            "@article{key, title}",
        ] {
            assert!(import_bibtex(bad, 0).is_err(), "bibtex accepted: {bad}");
        }
        for bad in [
            "TI  - No type first\nER  - \n",
            "TY  - JOUR\nAU  - Doe, Jane\nER  - \n",
            "ER  - \n",
            "just some prose",
        ] {
            assert!(import_ris(bad, 0).is_err(), "ris accepted: {bad}");
        }
        // Empty input is an empty import, not an error.
        assert!(import_bibtex("", 0).unwrap().is_empty());
        assert!(import_ris("  \n", 0).unwrap().is_empty());
    }
}
