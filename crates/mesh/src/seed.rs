//! Starter knowledge packs shipped with the app.
//!
//! These are written reference documents, not model output: safety limits and
//! procedures must not be invented by a small model. Installing a pack adds
//! ordinary sources, so they can be edited, replaced or removed like any other.

use crate::knowledge::{KnowledgeStore, SourceSummary};
use serde::Serialize;

pub struct Pack {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

pub const PACKS: &[Pack] = &[Pack {
    id: "operations-starter",
    name: "Operations starter",
    description: "Cold-chain handling, refrigeration and irrigation maintenance, lockout/tagout, incident reporting and a glossary. Generic reference to adapt to your site.",
    files: &[
        ("cold-chain-handling.md", include_str!("../seed/cold-chain-handling.md")),
        ("refrigeration-maintenance.md", include_str!("../seed/refrigeration-maintenance.md")),
        ("irrigation-systems.md", include_str!("../seed/irrigation-systems.md")),
        ("equipment-safety-lockout.md", include_str!("../seed/equipment-safety-lockout.md")),
        ("incident-reporting.md", include_str!("../seed/incident-reporting.md")),
        ("glossary.md", include_str!("../seed/glossary.md")),
    ],
}];

#[derive(Serialize)]
pub struct PackView {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub documents: usize,
    pub installed: usize,
}

pub fn origin(file: &str) -> String {
    format!("starter/{file}")
}

pub fn list(store: &KnowledgeStore) -> Vec<PackView> {
    let present: Vec<String> = store.list().into_iter().map(|s| s.origin).collect();
    PACKS
        .iter()
        .map(|pack| PackView {
            id: pack.id,
            name: pack.name,
            description: pack.description,
            documents: pack.files.len(),
            installed: pack.files.iter().filter(|(file, _)| present.contains(&origin(file))).count(),
        })
        .collect()
}

/// Add every document of a pack. Installing again refreshes them in place.
pub fn install(store: &KnowledgeStore, pack: &str, author: &str) -> Result<Vec<SourceSummary>, String> {
    let pack = PACKS.iter().find(|p| p.id == pack).ok_or("Unknown starter pack.")?;
    pack.files
        .iter()
        .map(|(file, body)| {
            let title = body.lines().next().unwrap_or(file).trim_start_matches('#').trim();
            store.put(title, "file", &origin(file), body, author)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_installs_once_and_can_be_searched() {
        let store = KnowledgeStore::open(std::env::temp_dir().join(format!("aetherion-seed-{}", crate::pairing::random_session())));
        assert_eq!(list(&store)[0].installed, 0);
        assert_eq!(install(&store, "operations-starter", "test").unwrap().len(), 6);
        assert_eq!(install(&store, "operations-starter", "test").unwrap().len(), 6);
        assert_eq!(store.list().len(), 6);
        assert_eq!(list(&store)[0].installed, 6);
        assert_eq!(store.search("cold room above 4 degrees how long before quarantine", 1)[0].title, "starter/cold-chain-handling.md");
        assert_eq!(store.search("lockout tagout steps", 1)[0].title, "starter/equipment-safety-lockout.md");
        assert!(install(&store, "nope", "test").is_err());
    }
}
