//! Generate the APK's seed library: a real `library.sqlite` (schema from
//! `scholara-db`) holding clearly-fake example papers, so a first launch
//! shows a populated library instead of an empty screen.
//!
//! Usage: `cargo run -p scholara-android --example seed_db -- <path>`
//!
//! The database is closed cleanly before exit, which checkpoints the WAL
//! into the main file — the APK copies only `library.sqlite`, so the
//! items must all be in it. Every record is a placeholder (titles say
//! "Example", authors are invented); nothing real is bundled.

use scholara_db::LibraryDb;
use scholara_models::{Creator, Item, ItemType};
use ulid::Ulid;

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(1_700_000_000_000)
}

/// One fake example paper for the seed library.
struct SeedPaper {
    item_type: ItemType,
    title: &'static str,
    date: &'static str,
    year: i32,
    venue: &'static str,
    authors: &'static [(&'static str, &'static str)],
    summary: &'static str,
}

fn example(db: &mut LibraryDb, paper: &SeedPaper) -> Result<(), Box<dyn std::error::Error>> {
    let mut item = Item::new(paper.item_type.clone(), paper.title, now_millis())?;
    item.date = Some(paper.date.to_string());
    item.year = Some(paper.year);
    item.container_title = Some(paper.venue.to_string());
    item.abstract_text = Some(format!(
        "Fake example record bundled with the Scholara Android app so the \
         library screen is not empty on first launch. {}",
        paper.summary
    ));
    item.creators = paper
        .authors
        .iter()
        .map(|(given, family)| Creator {
            id: Ulid::new().to_string(),
            given_name: (*given).to_string(),
            family_name: (*family).to_string(),
            role: "author".to_string(),
        })
        .collect();
    item.tags = vec!["example".to_string()];
    db.insert_item(&item)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .expect("usage: seed_db <output-library.sqlite>");
    let mut db = LibraryDb::open_rw(&path)?;

    example(
        &mut db,
        &SeedPaper {
            item_type: ItemType::JournalArticle,
            title: "Example Paper Alpha: Getting Started with Scholara",
            date: "2024",
            year: 2024,
            venue: "Journal of Example Studies",
            authors: &[("Ada", "Example"), ("Alan", "Sample")],
            summary: "Explains, in invented terms, what a local-first reference manager does.",
        },
    )?;
    example(
        &mut db,
        &SeedPaper {
            item_type: ItemType::ConferencePaper,
            title: "Example Paper Beta: Syncing a Library Between Devices",
            date: "2025",
            year: 2025,
            venue: "Proceedings of the Imaginary Systems Conference",
            authors: &[("Grace", "Placeholder")],
            summary: "An invented walkthrough of folder-based group sync.",
        },
    )?;
    example(
        &mut db,
        &SeedPaper {
            item_type: ItemType::Book,
            title: "Example Book Gamma: A Field Guide to Personal Libraries",
            date: "2023",
            year: 2023,
            venue: "Example Press",
            authors: &[("Edsger", "Mockauthor")],
            summary: "A made-up book about organising papers, included as a third example.",
        },
    )?;

    // Dropping the only connection checkpoints the WAL into the main file.
    drop(db);
    println!("seed library written to {path}");
    Ok(())
}
