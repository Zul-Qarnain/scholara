//! Dev-only seeding tool: fills a fresh `library.sqlite` with a realistic
//! demo library so the desktop app has something to render.
//!
//! ```text
//! cargo run -p scholara-db --example seed_library -- /tmp/demo.sqlite
//! ```
//!
//! It is an *example*, not a shipped binary, and it opens the library
//! read-write — so only run it when no `scholara-d` owns the file
//! (AGENTS.md §3.2 single-writer rule).

use std::time::{SystemTime, UNIX_EPOCH};

use scholara_db::LibraryDb;
use scholara_models::{Collection, Creator, Item, ItemType, Note};

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn ulid() -> String {
    ulid::Ulid::new().to_string()
}

fn creator(given: &str, family: &str) -> Creator {
    Creator {
        id: ulid(),
        given_name: given.to_string(),
        family_name: family.to_string(),
        role: "author".to_string(),
    }
}

struct Seed {
    title: &'static str,
    kind: ItemType,
    year: i32,
    creators: Vec<Creator>,
    doi: &'static str,
    tags: Vec<&'static str>,
    favorite: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "./library.sqlite".to_string());
    let mut db = LibraryDb::open_rw(&path)?;
    let now = now_millis();

    let seeds = vec![
        Seed {
            title: "Climate-Resilient Rice Varieties and Yield Adaptation in the Ganges Delta, Bangladesh",
            kind: ItemType::JournalArticle,
            year: 2023,
            creators: vec![
                creator("M.", "Rahman"),
                creator("M.", "Ahmed"),
                creator("S.", "Chowdhury"),
                creator("N.", "Rahman"),
            ],
            doi: "10.1095/ags.2023.103542",
            tags: vec!["Climate", "Rice", "Adaptation", "Bangladesh"],
            favorite: true,
        },
        Seed {
            title: "Machine Learning for Flood Prediction in Northwest Bangladesh Using Satellite-Derived Data",
            kind: ItemType::JournalArticle,
            year: 2024,
            creators: vec![
                creator("T.", "Islam"),
                creator("T.", "Lee"),
                creator("H.", "Kumar"),
                creator("P.", "Ahmed"),
            ],
            doi: "10.1016/j.envmod.2024.103987",
            tags: vec!["Machine Learning", "Flood", "Remote Sensing", "Bangladesh"],
            favorite: false,
        },
        Seed {
            title: "Impact of Salinization on Boro Rice Production in Coastal Bangladesh",
            kind: ItemType::JournalArticle,
            year: 2022,
            creators: vec![
                creator("R.", "Hasan"),
                creator("M.", "Siddique"),
                creator("A.", "Haque"),
            ],
            doi: "10.1016/j.agf.2022.127331",
            tags: vec!["Salinity", "Rice Production", "Climate"],
            favorite: false,
        },
        Seed {
            title: "Ensemble Neural Networks for Seasonal Rainfall Forecasting: A Case Study in Bangladesh",
            kind: ItemType::Preprint,
            year: 2024,
            creators: vec![
                creator("P.", "Das"),
                creator("Y.", "Wang"),
                creator("A.", "Lam"),
                creator("R.", "Islam"),
            ],
            doi: "10.48550/arXiv.2403.11842",
            tags: vec!["Machine Learning", "Rainfall", "Forecasting"],
            favorite: true,
        },
        Seed {
            title: "Assessing Groundwater Depletion Under Intensified Irrigation in Northwestern Bangladesh",
            kind: ItemType::JournalArticle,
            year: 2021,
            creators: vec![creator("S.", "Bhuiyan"), creator("K.", "Roy")],
            doi: "10.1016/j.jhydrol.2021.127902",
            tags: vec!["Groundwater", "Irrigation", "Bangladesh"],
            favorite: false,
        },
        Seed {
            title: "A Deep Learning Approach to Crop Yield Forecasting from Multispectral Satellite Imagery",
            kind: ItemType::ConferencePaper,
            year: 2023,
            creators: vec![creator("A.", "Sarker"), creator("D.", "Nakamura")],
            doi: "10.1109/ICCVW.2023.00184",
            tags: vec!["Machine Learning", "Remote Sensing", "Forecasting"],
            favorite: false,
        },
        Seed {
            title: "Submersible Rice Varieties: Performance Under Flash Flooding in Coastal Bangladesh",
            kind: ItemType::JournalArticle,
            year: 2020,
            creators: vec![creator("R.", "Karim"), creator("S.", "Jahan")],
            doi: "10.1016/j.cropro.2020.105530",
            tags: vec!["Rice", "Adaptation", "Bangladesh"],
            favorite: false,
        },
        Seed {
            title: "Scaling Transformer Models for Multilingual Agricultural Question Answering",
            kind: ItemType::Preprint,
            year: 2025,
            creators: vec![creator("L.", "Fernandes"), creator("K.", "Osei")],
            doi: "10.48550/arXiv.2501.09912",
            tags: vec!["Machine Learning", "NLP"],
            favorite: false,
        },
        Seed {
            title: "Carbon Sequestration Potential of Conservation Agriculture in the Indo-Gangetic Plain",
            kind: ItemType::JournalArticle,
            year: 2022,
            creators: vec![creator("N.", "Singh"), creator("V.", "Patel")],
            doi: "10.1016/j.fcr.2022.108877",
            tags: vec!["Climate", "Carbon", "Agriculture"],
            favorite: false,
        },
        Seed {
            title: "Bayesian Crop Insurance Pricing Under Correlated Climate Risk",
            kind: ItemType::Report,
            year: 2024,
            creators: vec![creator("E.", "Mensah"), creator("J.", "Carter")],
            doi: "10.23943/cass.2024.115",
            tags: vec!["Climate", "Economics", "Risk"],
            favorite: false,
        },
        Seed {
            title: "Satellite-Based Monitoring of Phenological Shifts in Boro Rice Under Climate Change",
            kind: ItemType::JournalArticle,
            year: 2023,
            creators: vec![creator("H.", "Tariq"), creator("M.", "Yasmin")],
            doi: "10.1016/j.rse.2023.113444",
            tags: vec!["Remote Sensing", "Climate", "Rice"],
            favorite: false,
        },
        Seed {
            title: "Edge Inference for Real-Time Crop Disease Detection on Low-Power Sensor Nodes",
            kind: ItemType::ConferencePaper,
            year: 2025,
            creators: vec![creator("G.", "Mensah"), creator("A.", "Wei")],
            doi: "10.1145/3712345.3712399",
            tags: vec!["Machine Learning", "Edge", "Sensors"],
            favorite: false,
        },
    ];

    // Collections, so the sidebar tree has something to show.
    let mut collection_ids = Vec::new();
    for name in ["Rice Production", "Climate Adaptation", "ML Methods"] {
        let collection = Collection {
            id: ulid(),
            name: name.to_string(),
            parent_id: None,
        };
        db.upsert_collection(&collection, now)?;
        collection_ids.push(collection.id);
    }

    let mut ids = Vec::new();
    for seed in seeds {
        let mut item = Item::new(seed.kind, seed.title, now)?;
        item.year = Some(seed.year);
        item.date = Some(seed.year.to_string());
        item.doi = Some(seed.doi.to_string());
        item.url = Some(format!("https://doi.org/{}", seed.doi));
        item.creators = seed.creators;
        item.tags = seed.tags.iter().map(|t| (*t).to_string()).collect();
        // Spread the items over the collections, round-robin.
        item.collections = vec![collection_ids[ids.len() % collection_ids.len()].clone()];
        db.insert_item(&item)?;
        if seed.favorite {
            db.set_favorite(&item.id, true)?;
        }
        ids.push(item.id);
    }

    let notes = [
        (
            "Key finding: Boro yield drops 6-9% under sustained salinity above 8 dS/m.",
            0,
        ),
        (
            "Follow-up: 2024 field trial pending; satellite NDVI correlates with yield at r=0.81.",
            1,
        ),
    ];
    for (body, idx) in notes {
        db.upsert_note(&Note {
            id: ulid(),
            item_id: ids[idx].clone(),
            body: body.to_string(),
            created_at: now,
            updated_at: now,
        })?;
    }

    println!("seeded {} items into {path}", ids.len());
    Ok(())
}
