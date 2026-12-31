//! Generate the APK's seed library: a real `library.sqlite` (schema from
//! `scholara-db`) holding clearly-fake example papers, so a first launch
//! shows a populated library instead of an empty screen.
//!
//! Usage: `cargo run -p scholara-android --example seed_db -- <path>`
//!
//! The database is closed cleanly before exit, which checkpoints the WAL
//! into the main file — the APK copies only `library.sqlite`, so the
//! items must all be in it. Every record is a placeholder (titles say
//! "Example", authors are invented, DOIs use the reserved `10.0000`
//! prefix); nothing real is bundled.
//!
//! The seed is deterministic: fixed ULIDs and timestamps, so the
//! library order (and any screenshot of it) is the same on every
//! build. The app copies it to `library-v2.sqlite` on the phone, so
//! installs that already hold the alpha.7 seed pick this one up.

use scholara_db::LibraryDb;
use scholara_models::{
    Collection, Creator, Feed, Item, ItemType, Note, SavedSearch, SearchCondition, SearchField,
    SearchMatchMode, SearchOperator,
};
use ulid::Ulid;

/// Base timestamp for the seed (2026-01-01T00:00:00Z in millis).
const BASE_MS: u64 = 1_767_225_600_000;
const DAY_MS: u64 = 86_400_000;

/// A fixed ULID: `index` days after the base time, `index` as the
/// random part. Papers added later sort later, exactly like real ones.
fn seed_id(index: u64) -> String {
    Ulid::from_parts(BASE_MS + index * DAY_MS, u128::from(index)).to_string()
}

fn seed_ms(index: u64) -> i64 {
    i64::try_from(BASE_MS + index * DAY_MS).unwrap_or(1_700_000_000_000)
}

/// One fake example paper for the seed library.
struct SeedPaper {
    /// Position in the seed; also its ULID/timestamp offset.
    index: u64,
    item_type: ItemType,
    title: &'static str,
    date: &'static str,
    year: i32,
    venue: &'static str,
    authors: &'static [(&'static str, &'static str)],
    summary: &'static str,
    doi: Option<&'static str>,
    tags: &'static [&'static str],
    /// Indexes into the seed collections (0 = Thesis, 1 = Reading List).
    collections: &'static [usize],
    favorite: bool,
    reading_status: &'static str,
    priority: i64,
    volume: Option<&'static str>,
    issue: Option<&'static str>,
    pages: Option<&'static str>,
    publisher: Option<&'static str>,
    isbn: Option<&'static str>,
    arxiv_id: Option<&'static str>,
    /// Seed it in the trash, so the Trash scope is not empty.
    trashed: bool,
}

fn example(
    db: &mut LibraryDb,
    paper: &SeedPaper,
    collection_ids: &[String],
) -> Result<String, Box<dyn std::error::Error>> {
    let mut item = Item::new(paper.item_type.clone(), paper.title, seed_ms(paper.index))?;
    item.id = seed_id(paper.index);
    item.date = Some(paper.date.to_string());
    item.year = Some(paper.year);
    item.container_title = Some(paper.venue.to_string());
    item.doi = paper.doi.map(str::to_string);
    item.volume = paper.volume.map(str::to_string);
    item.issue = paper.issue.map(str::to_string);
    item.pages = paper.pages.map(str::to_string);
    item.publisher = paper.publisher.map(str::to_string);
    item.isbn = paper.isbn.map(str::to_string);
    item.arxiv_id = paper.arxiv_id.map(str::to_string);
    item.abstract_text = Some(format!(
        "Fake example record bundled with the Scholara Android app so the \
         library screen is not empty on first launch. {}",
        paper.summary
    ));
    item.creators = paper
        .authors
        .iter()
        .enumerate()
        .map(|(n, (given, family))| Creator {
            id: seed_id(100 + paper.index * 10 + u64::try_from(n).unwrap_or(0)),
            given_name: (*given).to_string(),
            family_name: (*family).to_string(),
            role: "author".to_string(),
        })
        .collect();
    item.tags = paper.tags.iter().map(|t| (*t).to_string()).collect();
    item.collections = paper
        .collections
        .iter()
        .filter_map(|&i| collection_ids.get(i).cloned())
        .collect();
    let id = item.id.clone();
    db.insert_item(&item)?;
    if paper.favorite {
        db.set_favorite(&id, true)?;
    }
    db.set_reading_state(&id, Some(paper.reading_status), Some(paper.priority))?;
    if paper.trashed {
        db.delete_item(&id, seed_ms(paper.index) + 1)?;
    }
    Ok(id)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .expect("usage: seed_db <output-library.sqlite>");
    let mut db = LibraryDb::open_rw(&path)?;

    // Collections first: papers file into them by ULID.
    let mut collection_ids: Vec<String> = Vec::new();
    for (n, name) in ["Thesis", "Reading List"].iter().enumerate() {
        let index = 50 + u64::try_from(n).unwrap_or(0);
        let collection = Collection {
            id: seed_id(index),
            name: (*name).to_string(),
            parent_id: None,
        };
        db.upsert_collection(&collection, seed_ms(index))?;
        collection_ids.push(collection.id);
    }

    let papers = [
        SeedPaper {
            index: 6,
            item_type: ItemType::JournalArticle,
            title: "Example Paper Alpha: Getting Started with Scholara",
            date: "2024",
            year: 2024,
            venue: "Journal of Example Studies",
            authors: &[("Ada", "Example"), ("Alan", "Sample")],
            summary: "A local-first reference manager keeps your library on your \
                      own devices first. Papers, notes and highlights stay \
                      readable offline; sync is optional.",
            doi: Some("10.0000/example.alpha"),
            tags: &["methods", "reading", "sync"],
            collections: &[0],
            favorite: true,
            reading_status: "reading",
            priority: 2,
            volume: Some("12"),
            issue: Some("3"),
            pages: Some("101-118"),
            publisher: Some("Example Academic Press"),
            isbn: None,
            arxiv_id: None,
            trashed: false,
        },
        SeedPaper {
            index: 5,
            item_type: ItemType::ConferencePaper,
            title: "Example Paper Beta: Syncing a Library Between Devices",
            date: "2025",
            year: 2025,
            venue: "Proceedings of the Imaginary Systems Conference",
            authors: &[("Grace", "Placeholder")],
            summary: "An invented walkthrough of folder-based group sync: the \
                      operation log merges notes and highlights without a \
                      server account, and a local-first library stays usable \
                      while devices are offline.",
            doi: Some("10.0000/example.beta"),
            tags: &["sync", "methods"],
            collections: &[0],
            favorite: false,
            reading_status: "unread",
            priority: 3,
            volume: None,
            issue: None,
            pages: Some("44-52"),
            publisher: Some("Imaginary Systems Society"),
            isbn: None,
            arxiv_id: None,
            trashed: false,
        },
        SeedPaper {
            index: 4,
            item_type: ItemType::Book,
            title: "Example Book Gamma: A Field Guide to Personal Libraries",
            date: "2023",
            year: 2023,
            venue: "Example Press",
            authors: &[("Edsger", "Mockauthor")],
            summary: "A made-up book about organising papers, included as a \
                      third example. Chapters cover collections, tags and \
                      reading queues in a personal library.",
            doi: None,
            tags: &["reading"],
            collections: &[1],
            favorite: false,
            reading_status: "read",
            priority: 0,
            volume: None,
            issue: None,
            pages: None,
            publisher: Some("Example Press"),
            isbn: Some("978-0-00-000000-0"),
            arxiv_id: None,
            trashed: false,
        },
        SeedPaper {
            index: 3,
            item_type: ItemType::JournalArticle,
            title: "Example Paper Delta: Notes on Imaginary Archives",
            date: "2022",
            year: 2022,
            venue: "Annals of Imaginary Archives",
            authors: &[("Edsger", "Mockauthor")],
            summary: "Invented notes on keeping an archive readable for \
                      decades: plain files, stable identifiers and exports \
                      that do not depend on one vendor.",
            doi: Some("10.0000/example.delta"),
            tags: &["methods"],
            collections: &[],
            favorite: false,
            reading_status: "unread",
            priority: 1,
            volume: Some("8"),
            issue: Some("1"),
            pages: Some("1-14"),
            publisher: Some("Example Academic Press"),
            isbn: None,
            arxiv_id: None,
            trashed: false,
        },
        SeedPaper {
            index: 2,
            item_type: ItemType::Preprint,
            title: "Example Preprint Epsilon: Searching a Library Offline",
            date: "2026",
            year: 2026,
            venue: "Example Preprint Server",
            authors: &[("Alan", "Sample"), ("Grace", "Placeholder")],
            summary: "A placeholder preprint about full-text search over a \
                      local-first library: passages are indexed on the \
                      device, so searching inside papers works offline.",
            doi: None,
            tags: &["sync", "reading"],
            collections: &[1],
            favorite: true,
            reading_status: "unread",
            priority: 2,
            volume: None,
            issue: None,
            pages: None,
            publisher: None,
            isbn: None,
            arxiv_id: Some("0000.00000"),
            trashed: false,
        },
        SeedPaper {
            index: 1,
            item_type: ItemType::Thesis,
            title: "Example Thesis Zeta: Cataloguing a Personal Library",
            date: "2021",
            year: 2021,
            venue: "Example University",
            authors: &[("Ada", "Example")],
            summary: "An imaginary thesis on cataloguing a personal library \
                      with collections, tags and saved searches.",
            doi: None,
            tags: &["reading", "methods"],
            collections: &[],
            favorite: false,
            reading_status: "read",
            priority: 0,
            volume: None,
            issue: None,
            pages: None,
            publisher: Some("Example University"),
            isbn: None,
            arxiv_id: None,
            trashed: false,
        },
        SeedPaper {
            index: 0,
            item_type: ItemType::JournalArticle,
            title: "Example Paper Eta: A Draft in the Trash",
            date: "2020",
            year: 2020,
            venue: "Journal of Example Studies",
            authors: &[("Alan", "Sample")],
            summary: "This placeholder sits in the trash so the Trash scope \
                      shows what a trashed paper looks like.",
            doi: Some("10.0000/example.eta"),
            tags: &["methods"],
            collections: &[],
            favorite: false,
            reading_status: "unread",
            priority: 0,
            volume: None,
            issue: None,
            pages: None,
            publisher: None,
            isbn: None,
            arxiv_id: None,
            trashed: true,
        },
    ];

    let mut ids: Vec<String> = Vec::new();
    for paper in &papers {
        ids.push(example(&mut db, paper, &collection_ids)?);
    }
    // Alpha (ids[0]) and Beta (ids[1]) are related, and Alpha carries
    // a note, so the Details screen shows both sections populated.
    db.link_items(&ids[0], &ids[1], seed_ms(7))?;
    db.upsert_note(&Note {
        id: seed_id(60),
        item_id: ids[0].clone(),
        body: "Example note: start here, then read the sync paper (Beta).".to_string(),
        created_at: seed_ms(7),
        updated_at: seed_ms(7),
    })?;

    let search = SavedSearch {
        id: seed_id(61),
        name: "Recent papers".to_string(),
        match_mode: SearchMatchMode::All,
        conditions: vec![SearchCondition {
            field: SearchField::Year,
            operator: SearchOperator::GreaterThan,
            value: "2022".to_string(),
        }],
        created_at: seed_ms(7),
        updated_at: seed_ms(7),
    };
    db.upsert_saved_search(&search, seed_ms(7))?;

    db.upsert_feed(&Feed {
        id: seed_id(62),
        name: "Example Journal Feed".to_string(),
        url: "https://example.invalid/journal-feed.xml".to_string(),
        collection_id: collection_ids[1].clone(),
        created_at: seed_ms(7),
        last_refreshed_at: None,
        last_error: None,
    })?;

    // Dropping the only connection checkpoints the WAL into the main file.
    drop(db);
    println!("seed library written to {path}");
    Ok(())
}
