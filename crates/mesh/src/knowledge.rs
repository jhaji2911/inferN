//! The replicated source library.
//!
//! Every node keeps a full local replica, so retrieval works offline and no
//! device is a single point of failure. Paired nodes converge by exchanging a
//! manifest over the sealed channel and pulling whatever is newer on the other
//! side (last writer wins, deletions travel as tombstones).
//!
//! Sources are stored one file per source under the node's data directory.
//! Retrieval is BM25 over passages, with the index cached between writes.

use crate::{protocol::ContextItem, util::{now_ms, write_private}};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

const CHUNK_CHARS: usize = 1_200;
const MAX_BODY_BYTES: usize = 8_000_000;
const MAX_CHUNKS_PER_SOURCE: usize = 8_192;
const BM25_K1: f32 = 1.4;
const BM25_B: f32 = 0.75;
const MIN_SCORE: f32 = 0.05;
/// A passage must also be at least this fraction as good as the best one.
const RELATIVE_CUTOFF: f32 = 0.3;
const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "do", "does", "for", "from", "how", "in", "is",
    "it", "of", "on", "or", "should", "that", "the", "this", "to", "was", "were", "what", "when",
    "which", "who", "why", "with",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeSource {
    pub id: String,
    pub title: String,
    /// `file`, `url`, or `note`.
    pub kind: String,
    /// Filename, URL, or `note`.
    pub origin: String,
    #[serde(default)]
    pub body: String,
    pub created_at: u64,
    /// Version clock for replication: the newer write wins.
    #[serde(default)]
    pub updated_at: u64,
    /// A tombstone: the source was removed and its body dropped.
    #[serde(default)]
    pub deleted: bool,
    /// Name of the device that last wrote this source.
    #[serde(default)]
    pub author: String,
    /// What the local model made of this source: summary, topics, key terms.
    #[serde(default)]
    pub abstraction: Option<Abstraction>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Term {
    pub term: String,
    pub definition: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Abstraction {
    pub summary: String,
    pub topics: Vec<String>,
    pub terms: Vec<Term>,
    pub questions: Vec<String>,
    /// Which model wrote it, so a weak one can be told apart later.
    pub model: String,
    pub generated_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Topic {
    pub topic: String,
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GlossaryEntry {
    pub term: String,
    pub definition: String,
    pub source: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DomainMap {
    pub analysed: usize,
    pub pending: usize,
    pub topics: Vec<Topic>,
    pub glossary: Vec<GlossaryEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceSummary {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub origin: String,
    pub author: String,
    pub characters: usize,
    pub chunks: usize,
    pub created_at: u64,
    pub updated_at: u64,
    pub abstraction: Option<Abstraction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestEntry {
    pub id: String,
    pub updated_at: u64,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LibraryStats {
    pub sources: usize,
    pub chunks: usize,
    pub characters: usize,
    pub digest: String,
}

/// The same kind + origin always maps to the same id, on every device, so
/// re-ingesting a file updates it instead of duplicating it across the mesh.
pub fn source_id(kind: &str, origin: &str, title: &str) -> String {
    let key = if kind == "note" { format!("note\n{}", title.trim().to_lowercase()) } else { format!("{kind}\n{origin}") };
    hex::encode(&Sha256::digest(key.as_bytes())[..12])
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `incoming` replaces `current` when it is strictly newer; on a tie a
/// deletion wins so both sides settle on the same state.
fn wins(incoming_at: u64, incoming_deleted: bool, current: &KnowledgeSource) -> bool {
    incoming_at > current.updated_at || (incoming_at == current.updated_at && incoming_deleted && !current.deleted)
}

fn citation(source: &KnowledgeSource) -> String {
    match source.kind.as_str() {
        "file" | "photo" => source.origin.clone(),
        "url" => {
            let host = source.origin.split("//").nth(1).and_then(|rest| rest.split('/').next()).unwrap_or(&source.origin);
            if source.title == host { host.to_string() } else { format!("{} · {host}", source.title) }
        }
        _ => source.title.clone(),
    }
}

/// Pack paragraphs into passages of about `CHUNK_CHARS`, splitting an
/// over-long paragraph at whitespace and never inside a character.
fn passages(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, out: &mut Vec<String>| {
        let text = current.trim();
        if !text.is_empty() {
            out.push(text.to_string());
        }
        current.clear();
    };
    for paragraph in body.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        if !current.is_empty() && current.len() + paragraph.len() + 2 > CHUNK_CHARS {
            flush(&mut current, &mut out);
        }
        if paragraph.len() <= CHUNK_CHARS {
            if !current.is_empty() {
                current.push_str("\n\n");
            }
            current.push_str(paragraph);
            continue;
        }
        let mut rest = paragraph;
        while !rest.is_empty() && out.len() < MAX_CHUNKS_PER_SOURCE {
            let mut cut = rest.len().min(CHUNK_CHARS);
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            if cut < rest.len() {
                if let Some(space) = rest[..cut].rfind(char::is_whitespace) {
                    if space > CHUNK_CHARS / 2 {
                        cut = space;
                    }
                }
            }
            if cut == 0 {
                break;
            }
            out.push(rest[..cut].trim().to_string());
            rest = rest[cut..].trim_start();
        }
    }
    flush(&mut current, &mut out);
    out.truncate(MAX_CHUNKS_PER_SOURCE);
    out
}

pub(crate) fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut push = |word: &mut String| {
        if word.chars().count() > 1 && !STOP_WORDS.contains(&word.as_str()) {
            // Fold plurals so "seals" matches "seal".
            if word.len() > 3 && word.ends_with('s') && !word.ends_with("ss") {
                word.pop();
            }
            out.push(std::mem::take(word));
        } else {
            word.clear();
        }
    };
    for ch in text.chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if !current.is_empty() {
            push(&mut current);
        }
    }
    if !current.is_empty() {
        push(&mut current);
    }
    out
}

struct Passage {
    citation: String,
    text: String,
    frequency: HashMap<String, u32>,
    length: f32,
}

#[derive(Default)]
struct Index {
    passages: Vec<Passage>,
    document_frequency: HashMap<String, u32>,
    average_length: f32,
    per_source: HashMap<String, usize>,
}

impl Index {
    fn build(sources: &HashMap<String, KnowledgeSource>) -> Self {
        let mut index = Index::default();
        let mut total = 0.0;
        for source in sources.values().filter(|s| !s.deleted) {
            let cite = citation(source);
            let title_words = tokens(&source.title);
            let texts = passages(&source.body);
            index.per_source.insert(source.id.clone(), texts.len());
            let mut items: Vec<(String, String)> = texts.into_iter().map(|text| (cite.clone(), text)).collect();
            // The model's own summary makes the source findable by concept,
            // not only by the words it happens to use.
            if let Some(abstraction) = &source.abstraction {
                let mut summary = abstraction.summary.clone();
                if !abstraction.topics.is_empty() {
                    summary.push_str(&format!("\nTopics: {}.", abstraction.topics.join(", ")));
                }
                if !abstraction.questions.is_empty() {
                    summary.push_str(&format!("\nAnswers: {}", abstraction.questions.join(" ")));
                }
                items.push((format!("{cite} (summary)"), summary));
            }
            for (cite, text) in items {
                let mut frequency = HashMap::<String, u32>::new();
                let words = tokens(&text);
                let length = words.len() as f32;
                for word in words {
                    *frequency.entry(word).or_default() += 1;
                }
                // A title match should count even when the passage omits the word.
                for word in &title_words {
                    *frequency.entry(word.clone()).or_default() += 1;
                }
                for word in frequency.keys() {
                    *index.document_frequency.entry(word.clone()).or_default() += 1;
                }
                total += length;
                index.passages.push(Passage { citation: cite.clone(), text, frequency, length });
            }
        }
        index.average_length = if index.passages.is_empty() { 1.0 } else { (total / index.passages.len() as f32).max(1.0) };
        index
    }

    fn search(&self, query: &str, limit: usize) -> Vec<ContextItem> {
        let terms: HashSet<String> = tokens(query).into_iter().collect();
        if terms.is_empty() || self.passages.is_empty() {
            return vec![];
        }
        let count = self.passages.len() as f32;
        let weights: Vec<(&String, f32)> = terms
            .iter()
            .map(|term| {
                let df = self.document_frequency.get(term).copied().unwrap_or(0) as f32;
                (term, (1.0 + (count - df + 0.5) / (df + 0.5)).ln())
            })
            .collect();
        // Score relative to a passage of average length that mentions every
        // query term once, so the number shown to the operator reads as "how
        // much of the question this passage covers", between 0 and 1.
        let ceiling: f32 = weights.iter().map(|(_, idf)| *idf).sum::<f32>().max(f32::EPSILON);
        let mut matches: Vec<ContextItem> = self
            .passages
            .iter()
            .filter_map(|passage| {
                let norm = BM25_K1 * (1.0 - BM25_B + BM25_B * passage.length / self.average_length);
                let score: f32 = weights
                    .iter()
                    .filter_map(|(term, idf)| {
                        let tf = *passage.frequency.get(*term)? as f32;
                        Some(idf * tf * (BM25_K1 + 1.0) / (tf + norm))
                    })
                    .sum();
                let score = (score / ceiling).min(1.0);
                (score > MIN_SCORE).then(|| ContextItem { title: passage.citation.clone(), body: passage.text.clone(), score })
            })
            .collect();
        matches.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        if let Some(best) = matches.first().map(|m| m.score) {
            matches.retain(|m| m.score >= best * RELATIVE_CUTOFF);
        }
        matches.truncate(limit.clamp(1, 12));
        matches
    }
}

#[derive(Default)]
struct State {
    sources: HashMap<String, KnowledgeSource>,
    index: Option<Arc<Index>>,
}

pub struct KnowledgeStore {
    dir: PathBuf,
    state: Mutex<State>,
}

impl KnowledgeStore {
    pub fn open(dir: PathBuf) -> Self {
        let mut sources = HashMap::new();
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let parsed = std::fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str::<KnowledgeSource>(&text).ok());
            if let Some(source) = parsed.filter(|s| valid_id(&s.id)) {
                sources.insert(source.id.clone(), source);
            }
        }
        Self { dir, state: Mutex::new(State { sources, index: None }) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn persist(&self, source: &KnowledgeSource) -> Result<(), String> {
        let text = serde_json::to_string(source).map_err(|e| e.to_string())?;
        write_private(&self.dir.join(format!("{}.json", source.id)), &text).map_err(|e| format!("save source: {e}"))
    }

    fn index(&self, state: &mut State) -> Arc<Index> {
        state.index.get_or_insert_with(|| Arc::new(Index::build(&state.sources))).clone()
    }

    fn summary(source: &KnowledgeSource, index: &Index) -> SourceSummary {
        SourceSummary {
            id: source.id.clone(),
            title: source.title.clone(),
            kind: source.kind.clone(),
            origin: source.origin.clone(),
            author: source.author.clone(),
            characters: source.body.chars().count(),
            chunks: index.per_source.get(&source.id).copied().unwrap_or(0),
            created_at: source.created_at,
            updated_at: source.updated_at,
            abstraction: source.abstraction.clone(),
        }
    }

    /// Add a source, or replace the one with the same kind and origin.
    pub fn put(&self, title: &str, kind: &str, origin: &str, body: &str, author: &str) -> Result<SourceSummary, String> {
        let title = title.trim();
        if title.is_empty() {
            return Err("A source needs a title.".into());
        }
        let body = body.replace("\r\n", "\n").replace('\r', "\n");
        if body.trim().is_empty() {
            return Err("No readable text was found. A scanned or image-only document needs OCR first.".into());
        }
        if body.len() > MAX_BODY_BYTES {
            return Err("The extracted text exceeds the 8 MB limit. Split the document.".into());
        }
        let id = source_id(kind, origin, title);
        let now = now_ms();
        let mut state = self.lock();
        let previous = state.sources.get(&id);
        let kept_abstraction = previous.filter(|p| !p.deleted && p.body == body).and_then(|p| p.abstraction.clone());
        let source = KnowledgeSource {
            id: id.clone(),
            title: title.chars().take(160).collect(),
            kind: kind.into(),
            origin: origin.into(),
            body,
            created_at: previous.filter(|p| !p.deleted).map_or(now, |p| p.created_at),
            updated_at: previous.map_or(now, |p| now.max(p.updated_at + 1)),
            deleted: false,
            author: author.into(),
            // The analysis still describes the text if the text did not change.
            abstraction: kept_abstraction,
        };
        self.persist(&source)?;
        state.sources.insert(id.clone(), source);
        state.index = None;
        let index = self.index(&mut state);
        Ok(Self::summary(&state.sources[&id], &index))
    }

    /// Ids of live sources the model has not analysed yet.
    pub fn pending_abstraction(&self) -> Vec<String> {
        let mut pending: Vec<_> = self.lock().sources.values().filter(|s| !s.deleted && s.abstraction.is_none()).map(|s| (s.updated_at, s.id.clone())).collect();
        pending.sort();
        pending.into_iter().map(|(_, id)| id).collect()
    }

    /// Ids of every live source, oldest first.
    pub fn live_ids(&self) -> Vec<String> {
        let mut ids: Vec<_> = self.lock().sources.values().filter(|s| !s.deleted).map(|s| (s.updated_at, s.id.clone())).collect();
        ids.sort();
        ids.into_iter().map(|(_, id)| id).collect()
    }

    /// Attach an analysis to a source. It replicates like any other change.
    pub fn set_abstraction(&self, id: &str, abstraction: Abstraction) -> Result<bool, String> {
        let mut state = self.lock();
        let Some(source) = state.sources.get_mut(id).filter(|s| !s.deleted) else {
            return Ok(false);
        };
        source.abstraction = Some(abstraction);
        source.updated_at = now_ms().max(source.updated_at + 1);
        let updated = source.clone();
        state.index = None;
        drop(state);
        self.persist(&updated)?;
        Ok(true)
    }

    /// Topics and key terms across the library, most widely covered first.
    pub fn domains(&self) -> DomainMap {
        let state = self.lock();
        let mut map = DomainMap::default();
        let mut topics: HashMap<String, (String, Vec<String>)> = HashMap::new();
        let mut terms: HashMap<String, GlossaryEntry> = HashMap::new();
        for source in state.sources.values().filter(|s| !s.deleted) {
            let Some(abstraction) = &source.abstraction else {
                map.pending += 1;
                continue;
            };
            map.analysed += 1;
            let label = citation(source);
            for topic in &abstraction.topics {
                let key = topic.trim().to_lowercase();
                if key.is_empty() {
                    continue;
                }
                let entry = topics.entry(key).or_insert_with(|| (topic.trim().to_string(), Vec::new()));
                if !entry.1.contains(&label) {
                    entry.1.push(label.clone());
                }
            }
            for term in &abstraction.terms {
                let key = term.term.trim().to_lowercase();
                if !key.is_empty() && !term.definition.trim().is_empty() {
                    terms.entry(key).or_insert_with(|| GlossaryEntry { term: term.term.trim().to_string(), definition: term.definition.trim().to_string(), source: label.clone() });
                }
            }
        }
        map.topics = topics.into_values().map(|(topic, mut sources)| { sources.sort(); Topic { topic, sources } }).collect();
        map.topics.sort_by(|a, b| b.sources.len().cmp(&a.sources.len()).then(a.topic.cmp(&b.topic)));
        map.glossary = terms.into_values().collect();
        map.glossary.sort_by(|a, b| a.term.to_lowercase().cmp(&b.term.to_lowercase()));
        map
    }

    /// Remove a source everywhere: it becomes a tombstone that replicates.
    pub fn remove(&self, id: &str) -> Result<bool, String> {
        let mut state = self.lock();
        let Some(source) = state.sources.get_mut(id).filter(|s| !s.deleted) else {
            return Ok(false);
        };
        source.deleted = true;
        source.body.clear();
        source.abstraction = None;
        source.updated_at = now_ms().max(source.updated_at + 1);
        let tombstone = source.clone();
        state.index = None;
        drop(state);
        self.persist(&tombstone)?;
        Ok(true)
    }

    pub fn list(&self) -> Vec<SourceSummary> {
        let mut state = self.lock();
        let index = self.index(&mut state);
        let mut sources: Vec<_> = state.sources.values().filter(|s| !s.deleted).map(|s| Self::summary(s, &index)).collect();
        sources.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
        sources
    }

    pub fn get(&self, id: &str) -> Option<KnowledgeSource> {
        self.lock().sources.get(id).filter(|s| !s.deleted).cloned()
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<ContextItem> {
        let index = {
            let mut state = self.lock();
            self.index(&mut state)
        };
        index.search(query, limit)
    }

    pub fn stats(&self) -> LibraryStats {
        let mut state = self.lock();
        let index = self.index(&mut state);
        let live = state.sources.values().filter(|s| !s.deleted);
        LibraryStats {
            sources: live.clone().count(),
            chunks: index.passages.len(),
            characters: live.map(|s| s.body.len()).sum(),
            digest: Self::digest_of(&state.sources),
        }
    }

    // ---- replication ---------------------------------------------------------

    pub fn manifest(&self) -> Vec<ManifestEntry> {
        self.lock()
            .sources
            .values()
            .map(|s| ManifestEntry { id: s.id.clone(), updated_at: s.updated_at, deleted: s.deleted })
            .collect()
    }

    fn digest_of(sources: &HashMap<String, KnowledgeSource>) -> String {
        let mut lines: Vec<String> = sources.values().map(|s| format!("{}:{}:{}", s.id, s.updated_at, s.deleted)).collect();
        lines.sort();
        hex::encode(&Sha256::digest(lines.join("\n").as_bytes())[..8])
    }

    /// Fingerprint of the whole library. Two nodes with equal digests are in sync.
    pub fn digest(&self) -> String {
        Self::digest_of(&self.lock().sources)
    }

    /// Ids for which the remote manifest holds a newer version than this node.
    pub fn wanted(&self, remote: &[ManifestEntry]) -> Vec<String> {
        let state = self.lock();
        remote
            .iter()
            .filter(|entry| valid_id(&entry.id))
            .filter(|entry| state.sources.get(&entry.id).map_or(true, |mine| wins(entry.updated_at, entry.deleted, mine)))
            .map(|entry| entry.id.clone())
            .collect()
    }

    /// Full sources for `ids`, stopping once `budget` bytes of text are packed
    /// (always at least one) so a reply stays a reasonable size.
    pub fn export(&self, ids: &[String], budget: usize) -> Vec<KnowledgeSource> {
        let state = self.lock();
        let mut out = Vec::new();
        let mut used = 0;
        for source in ids.iter().filter_map(|id| state.sources.get(id)) {
            if !out.is_empty() && used + source.body.len() > budget {
                break;
            }
            used += source.body.len();
            out.push(source.clone());
        }
        out
    }

    /// Apply sources received from a paired peer. Returns how many changed.
    pub fn merge(&self, incoming: Vec<KnowledgeSource>) -> usize {
        let mut state = self.lock();
        let mut applied = 0;
        for mut source in incoming {
            if !valid_id(&source.id) || source.body.len() > MAX_BODY_BYTES {
                continue;
            }
            if state.sources.get(&source.id).is_some_and(|mine| !wins(source.updated_at, source.deleted, mine)) {
                continue;
            }
            if source.deleted {
                source.body.clear();
            }
            if self.persist(&source).is_ok() {
                state.sources.insert(source.id.clone(), source);
                applied += 1;
            }
        }
        if applied > 0 {
            state.index = None;
        }
        applied
    }

    /// Import the pre-replication single-file library, once.
    pub fn import_legacy(&self, path: &std::path::Path, author: &str) -> usize {
        #[derive(Deserialize)]
        struct Legacy {
            title: String,
            kind: String,
            origin: String,
            body: String,
        }
        let Some(sources) = std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str::<Vec<Legacy>>(&text).ok()) else {
            return 0;
        };
        let imported = sources
            .iter()
            .filter(|s| {
                let origin = if s.kind == "note" { "note" } else { s.origin.as_str() };
                self.put(&s.title, &s.kind, origin, &s.body, author).is_ok()
            })
            .count();
        let _ = std::fs::rename(path, path.with_extension("json.migrated"));
        imported
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> KnowledgeStore {
        KnowledgeStore::open(std::env::temp_dir().join(format!("aetherion-knowledge-{}", crate::pairing::random_session())))
    }

    #[test]
    fn retrieves_the_matching_passage_with_its_citation() {
        let store = store();
        store.put("Compressor procedure", "note", "note", "If the cold room exceeds 4 °C, inspect the compressor.", "a").unwrap();
        store.put("irrigation", "file", "irrigation.md", "Low pressure suggests a blocked irrigation filter.", "a").unwrap();
        let results = store.search("cold room compressor", 3);
        assert_eq!(results[0].title, "Compressor procedure");
        assert!(results[0].body.contains("inspect the compressor"));
        assert!(results[0].score > 0.3 && results[0].score <= 1.0);
        assert_eq!(store.search("blocked filters", 3)[0].title, "irrigation.md");
        assert!(store.search("quantum chromodynamics", 3).is_empty());
    }

    #[test]
    fn the_same_origin_updates_in_place_and_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("aetherion-knowledge-{}", crate::pairing::random_session()));
        let store = KnowledgeStore::open(dir.clone());
        store.put("Manual", "file", "manual.txt", "first edition", "a").unwrap();
        store.put("Manual", "file", "manual.txt", "second edition", "a").unwrap();
        store.put("One", "note", "note", "alpha", "a").unwrap();
        store.put("Two", "note", "note", "beta", "a").unwrap();
        assert_eq!(store.list().len(), 3);
        let reopened = KnowledgeStore::open(dir);
        assert_eq!(reopened.list().len(), 3);
        assert!(reopened.search("second", 1)[0].body.contains("second"));
        assert_eq!(reopened.digest(), store.digest());
    }

    #[test]
    fn two_replicas_converge_including_deletions() {
        let (a, b) = (store(), store());
        let manual = a.put("Manual", "file", "manual.txt", "inspect the door seals", "a").unwrap();
        b.put("Checklist", "note", "note", "check valves weekly", "b").unwrap();
        let sync = |from: &KnowledgeStore, to: &KnowledgeStore| to.merge(from.export(&to.wanted(&from.manifest()), usize::MAX));
        assert_eq!(sync(&a, &b), 1);
        assert_eq!(sync(&b, &a), 1);
        assert_eq!(a.digest(), b.digest());
        assert_eq!(b.search("door seal", 1)[0].title, "manual.txt");

        assert!(b.remove(&manual.id).unwrap());
        assert_eq!(sync(&b, &a), 1);
        assert_eq!(sync(&a, &b), 0);
        assert_eq!(a.list().len(), 1);
        assert!(a.search("door seal", 1).is_empty());
        assert_eq!(a.digest(), b.digest());
    }

    #[test]
    fn a_stale_or_malformed_remote_source_is_ignored() {
        let store = store();
        let current = store.put("Manual", "file", "manual.txt", "current", "a").unwrap();
        let mut stale = store.get(&current.id).unwrap();
        stale.updated_at -= 1;
        stale.body = "stale".into();
        let mut escaping = stale.clone();
        escaping.id = "../../escape".into();
        escaping.updated_at += 10;
        assert_eq!(store.merge(vec![stale, escaping]), 0);
        assert_eq!(store.get(&current.id).unwrap().body, "current");
    }

    #[test]
    fn an_analysis_makes_a_source_findable_by_concept_and_maps_the_domain() {
        let store = store();
        let manual = store.put("Manual", "file", "manual.md", "Replace the gasket when it tears.", "a").unwrap();
        assert!(store.search("refrigeration", 3).is_empty());
        assert_eq!(store.pending_abstraction(), vec![manual.id.clone()]);
        let abstraction = Abstraction {
            summary: "How to keep a walk-in cold.".into(),
            topics: vec!["Refrigeration".into(), "seals".into()],
            terms: vec![Term { term: "Gasket".into(), definition: "A rubber door seal.".into() }],
            questions: vec!["When should a gasket be replaced?".into()],
            model: "test".into(),
            generated_at: 1,
        };
        assert!(store.set_abstraction(&manual.id, abstraction.clone()).unwrap());
        assert!(store.pending_abstraction().is_empty());
        let hit = &store.search("refrigeration", 3)[0];
        assert_eq!(hit.title, "manual.md (summary)");
        let map = store.domains();
        assert_eq!((map.analysed, map.pending), (1, 0));
        assert_eq!(map.topics[0].topic, "Refrigeration");
        assert_eq!(map.glossary[0].term, "Gasket");
        // Same text keeps the analysis; new text drops it.
        store.put("Manual", "file", "manual.md", "Replace the gasket when it tears.", "a").unwrap();
        assert!(store.get(&manual.id).unwrap().abstraction.is_some());
        store.put("Manual", "file", "manual.md", "Completely different text now.", "a").unwrap();
        assert!(store.get(&manual.id).unwrap().abstraction.is_none());
        // It survives a restart.
        assert!(KnowledgeStore::open(store.dir.clone()).get(&manual.id).is_some());
    }

    #[test]
    fn passages_pack_paragraphs_and_respect_unicode_boundaries() {
        let short = "one\n\ntwo\n\nthree";
        assert_eq!(passages(short), vec![short.to_string()]);
        let hindi = "कर्कश शब्द ".repeat(500);
        let split = passages(&hindi);
        assert!(split.len() > 1);
        assert!(split.iter().all(|p| p.len() <= CHUNK_CHARS));
        assert_eq!(split.iter().flat_map(|p| p.split_whitespace()).count(), 1000);
    }
}
