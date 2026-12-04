//! Bibliography import/export (`hayagriva` import, `biblatex` export).
//!
//! v0: `Item` → BibLaTeX string for `export_bibliography`. CSL import
//! (`hayagriva`) lands with the connector Word add-in.

use biblatex::{Bibliography, Entry, EntryType, Person};
use scholara_models::{Item, ItemType};
use thiserror::Error;

/// Bib errors.
#[derive(Debug, Error)]
pub enum BibError {
    /// Unsupported item shape for export.
    #[error("unsupported: {0}")]
    Unsupported(String),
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
fn cite_key(item: &Item) -> String {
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
        if let Some(doi) = &item.doi {
            entry.set_as("doi", doi);
        }
        if let Some(url) = &item.url {
            entry.set_as("url", url);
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
    }
}
