//! How far an answer can be trusted, measured against the sources it was given.
//!
//! Three things are measured, all between 0 and 1:
//! - evidence: how well the best passage matches the question (the retrieval
//!   score: the share of the question's weighted terms it covers);
//! - support: the share of the answer's statements whose content words are
//!   found in the passages, so an answer that wanders off the sources scores low;
//! - corroboration: how many separate documents matched well, capped at three.
//!
//! This is lexical and cheap: it runs on every answer, on any device, with no
//! extra model call. It says how well grounded an answer is, not whether it is
//! true. A source can be wrong, and a paraphrase can score below a quotation.

use crate::protocol::ContextItem;
use serde::Serialize;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Confidence {
    /// high, medium, low, or none (no source matched).
    pub level: String,
    pub score: f32,
    pub evidence: f32,
    pub support: f32,
    /// Separate documents that matched at least half as well as the best one.
    pub sources: usize,
    pub reason: String,
}

/// A statement counts as supported when this share of its content words
/// appears in the passages.
const SUPPORTED: f32 = 0.6;
/// Statements shorter than this many content words ("Yes.", headings) are skipped.
const MIN_WORDS: usize = 4;

fn statements(answer: &str) -> Vec<&str> {
    answer
        .split(|c: char| matches!(c, '.' | '!' | '?' | '\n' | ';'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

/// `retrieved` is false when the caller turned the library off; then there is
/// nothing to measure against and no confidence is reported.
pub fn assess(answer: &str, context: &[ContextItem], retrieved: bool) -> Option<Confidence> {
    if context.is_empty() {
        return retrieved.then(|| Confidence {
            level: "none".into(),
            score: 0.0,
            evidence: 0.0,
            support: 0.0,
            sources: 0,
            reason: "No source in the library matched, so this comes from the model's general knowledge.".into(),
        });
    }
    let evidence = context.iter().map(|c| c.score).fold(0.0f32, f32::max).clamp(0.0, 1.0);
    let sources = context
        .iter()
        .filter(|c| c.score >= evidence * 0.5)
        // A document's own summary is the same document.
        .map(|c| c.title.trim_end_matches(" (summary)"))
        .collect::<HashSet<_>>()
        .len();

    let known: HashSet<String> = context.iter().flat_map(|c| crate::knowledge::tokens(&c.body)).collect();
    let (mut total, mut supported) = (0usize, 0usize);
    for statement in statements(answer) {
        let words: HashSet<String> = crate::knowledge::tokens(statement).into_iter().collect();
        if words.len() < MIN_WORDS {
            continue;
        }
        total += 1;
        let found = words.iter().filter(|w| known.contains(*w)).count();
        if found as f32 / words.len() as f32 >= SUPPORTED {
            supported += 1;
        }
    }
    let support = if total == 0 { evidence } else { supported as f32 / total as f32 };
    let corroboration = sources.min(3) as f32 / 3.0;
    let score = (0.45 * evidence + 0.4 * support + 0.15 * corroboration).clamp(0.0, 1.0);

    let level = if score >= 0.6 { "high" } else if score >= 0.35 { "medium" } else { "low" };
    let doc = |n: usize| if n == 1 { "1 document".to_string() } else { format!("{n} documents") };
    let reason = match level {
        "high" => format!("Strong match in {}; {:.0}% of the answer is found in the sources.", doc(sources), support * 100.0),
        "medium" if support < 0.5 => format!("The sources match, but only {:.0}% of the answer is found in them; check the rest.", support * 100.0),
        "medium" => format!("Partial match in {}; {:.0}% of the answer is found in the sources.", doc(sources), support * 100.0),
        _ => format!("Weak match; only {:.0}% of the answer is found in the sources. Treat it as unverified.", support * 100.0),
    };
    Some(Confidence { level: level.into(), score, evidence, support, sources, reason })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str, body: &str, score: f32) -> ContextItem {
        ContextItem { title: title.into(), body: body.into(), score }
    }

    const MANUAL: &str = "If the freezer reads above minus 15 degrees for more than 30 minutes, \
        move vaccines to the backup unit and log the excursion with the time and peak temperature.";

    #[test]
    fn grounded_answer_is_high() {
        let context = [item("Cold chain", MANUAL, 0.82), item("Cold chain (summary)", MANUAL, 0.7), item("Vaccine SOP", MANUAL, 0.6)];
        let answer = "Move the vaccines to the backup unit. Log the excursion with the time and the peak temperature.";
        let c = assess(answer, &context, true).unwrap();
        assert_eq!(c.level, "high", "{c:?}");
        assert_eq!(c.sources, 2);
        assert!(c.support > 0.99);
    }

    #[test]
    fn answer_that_wanders_off_is_lower() {
        let context = [item("Cold chain", MANUAL, 0.82)];
        let grounded = assess("Move vaccines to the backup unit and log the excursion temperature.", &context, true).unwrap();
        let wandering = assess(
            "Call the regional pharmacist immediately. Discard every dose and order replacement stock from the national depot.",
            &context,
            true,
        )
        .unwrap();
        assert!(wandering.score < grounded.score, "{wandering:?} vs {grounded:?}");
        assert_eq!(wandering.support, 0.0);
        assert_ne!(wandering.level, "high");
    }

    #[test]
    fn no_sources() {
        assert_eq!(assess("anything", &[], true).unwrap().level, "none");
        assert!(assess("anything", &[], false).is_none());
    }
}
