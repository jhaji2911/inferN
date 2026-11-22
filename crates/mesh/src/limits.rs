//! Limits from documents: the temperatures and humidities a manual says
//! something must be kept at, offered as watches a person confirms.
//!
//! The model only points; the code checks. Sentences that state a figure are
//! picked out without a model, the model says which of them are limits, and
//! every number it returns must appear in the sentence it cites. A limit that
//! fails that check is dropped, so a made-up number never becomes a watch.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Excerpts offered to the model for one document.
const MAX_EXCERPTS: usize = 48;
const MAX_EXCERPT_CHARS: usize = 320;

pub const SYSTEM: &str = "You read equipment manuals and list the operating limits a sensor could check. Use only numbers written in the excerpts. Never invent or convert a number. Answer only with the JSON asked for.";

/// Where a watch's limits came from, carried into the alerts it raises.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Basis {
    pub source_id: String,
    pub source_title: String,
    /// The manual's own sentence.
    pub quote: String,
}

/// A limit found in a document, not yet a watch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    /// What is limited: "Freezer compartment", "Room".
    pub subject: String,
    /// temperature (°C) or humidity (%).
    pub kind: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub basis: Basis,
}

const NOT_ENGLISH: &[&str] = &["la", "el", "les", "des", "du", "que", "est", "pour", "para", "y", "und", "der", "die", "los", "une", "en"];
const ENGLISH: &[&str] = &["the", "and", "or", "to", "is", "at", "be", "between", "below", "above", "keep", "set", "range", "will", "should", "not", "temperature", "humidity", "from"];

fn is_english(sentence: &str) -> bool {
    let words: Vec<String> = sentence
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let foreign = words.iter().filter(|w| NOT_ENGLISH.contains(&w.as_str())).count();
    let english = words.iter().filter(|w| ENGLISH.contains(&w.as_str())).count();
    english > 0 && english > foreign
}

fn has_temperature(sentence: &str) -> bool {
    let chars: Vec<char> = sentence.chars().collect();
    chars.iter().enumerate().any(|(i, c)| match c {
        '℃' | '℉' => true,
        '°' | 'º' => chars[i + 1..].iter().find(|c| !c.is_whitespace()).is_some_and(|c| matches!(c, 'C' | 'F')),
        _ => false,
    })
}

fn mentions_humidity(sentence: &str) -> bool {
    let lower = sentence.to_lowercase();
    lower.contains("humid") || lower.split(|c: char| !c.is_alphanumeric()).any(|w| w == "rh")
}

fn has_humidity(sentence: &str) -> bool {
    sentence.contains('%') && mentions_humidity(sentence)
}

/// Sentences of a document that state a temperature or a humidity, in order.
pub fn excerpts(body: &str) -> Vec<String> {
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut sentences = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = flat.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c == '•' {
            sentences.push(std::mem::take(&mut current));
            continue;
        }
        current.push(c);
        let ends = matches!(c, '.' | '!' | '?') && chars.get(i + 1).is_none_or(|n| n.is_whitespace())
            // "1.5" or "approx." inside a sentence is not an end.
            && !chars.get(i.wrapping_sub(1)).is_some_and(|p| p.is_ascii_digit() && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()));
        if ends {
            sentences.push(std::mem::take(&mut current));
        }
    }
    sentences.push(current);

    let mut out: Vec<String> = Vec::new();
    for sentence in sentences {
        let sentence = sentence.trim();
        if sentence.is_empty() || !(has_temperature(sentence) || has_humidity(sentence)) || !is_english(sentence) {
            continue;
        }
        let clipped: String = sentence.chars().take(MAX_EXCERPT_CHARS).collect();
        if !out.contains(&clipped) {
            out.push(clipped);
        }
    }
    if out.len() > MAX_EXCERPTS {
        // Keep the sentences most likely to state a limit, in document order.
        let score = |s: &str| {
            let l = s.to_lowercase();
            ["keep", "between", "range", "below", "above", "recommend", "should", "set", "operate", "lower", "higher", "not"]
                .iter()
                .filter(|w| l.contains(*w))
                .count()
        };
        let mut ranked: Vec<(usize, usize)> = out.iter().enumerate().map(|(i, s)| (score(s), i)).collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut keep: Vec<usize> = ranked.into_iter().take(MAX_EXCERPTS).map(|(_, i)| i).collect();
        keep.sort();
        out = keep.into_iter().map(|i| out[i].clone()).collect();
    }
    out
}

pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "limits": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "excerpt": { "type": "integer" },
                        "subject": { "type": "string" },
                        "kind": { "type": "string", "enum": ["temperature", "humidity"] },
                        "min": { "type": ["number", "null"] },
                        "max": { "type": ["number", "null"] },
                        "unit": { "type": "string", "enum": ["C", "F", "%"] }
                    },
                    "required": ["excerpt", "subject", "kind", "min", "max", "unit"]
                }
            }
        },
        "required": ["limits"]
    })
}

pub fn prompt(title: &str, excerpts: &[String]) -> String {
    let numbered: Vec<String> = excerpts.iter().enumerate().map(|(i, e)| format!("[{}] {e}", i + 1)).collect();
    format!(
        "Manual: {title}\n\nExcerpts:\n{}\n\n\
         List every limit on a temperature or humidity that something must be kept at, set within, or operated in: \
         the inside of a fridge, freezer or cooler, the room the appliance stands in, a set-point range. \
         Skip prices, fees, voltage, refrigerant, what a display can show, the points where a compressor stops or restarts, \
         and anything that is not a limit.\n\
         For each limit give: the excerpt number; subject, a short name for what is limited (\"Freezer compartment\", \"Room\", \"Red wine\"); \
         kind; min, the lowest allowed value, and max, the highest allowed value, exactly as written, \
         null when the excerpt gives no bound on that side. \
         Mind the direction: \"0°F or lower\" and \"must not rise above 43°C\" are a max; \
         \"do not operate at or below 0°C\" and \"too low, below 5°C\" are a min. \
         unit as written (C, F or %). When an excerpt gives both °F and °C, use the °C numbers.",
        numbered.join("\n")
    )
}

#[derive(Deserialize)]
struct Found {
    excerpt: usize,
    subject: String,
    kind: String,
    min: Option<f64>,
    max: Option<f64>,
    unit: String,
}

/// Numbers written in a sentence, with their signs. A dash between two
/// numbers ("41 - 66", "5-18") is a range, not a minus.
pub fn numbers(sentence: &str) -> Vec<f64> {
    numbers_at(sentence).into_iter().map(|(_, value)| value).collect()
}

/// Numbers with the character range each was written at.
fn numbers_at(sentence: &str) -> Vec<(std::ops::Range<usize>, f64)> {
    let chars: Vec<char> = sentence.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()))) {
            i += 1;
        }
        let text: String = chars[start..i].iter().collect();
        let Ok(mut value) = text.parse::<f64>() else { continue };
        if start > 0 && matches!(chars[start - 1], '-' | '−') {
            let before = chars[..start - 1].iter().rev().find(|c| !c.is_whitespace());
            if !before.is_some_and(|c| c.is_ascii_digit() || matches!(c, '°' | 'º' | 'F' | 'C' | '%' | '℉' | '℃')) {
                value = -value;
            }
        }
        out.push((start..i, value));
    }
    out
}

/// A long excerpt (a spec table flattened into one "sentence") cut down to the
/// words around the number the limit rests on, so an alert can quote it.
fn focus(quote: &str, value: f64) -> String {
    const BEFORE: usize = 110;
    const AFTER: usize = 60;
    let chars: Vec<char> = quote.chars().collect();
    let Some(at) = numbers_at(quote).into_iter().find(|(_, v)| (v - value).abs() < 0.05).map(|(r, _)| r.start) else { return quote.to_string() };
    if chars.len() <= BEFORE + AFTER {
        return quote.to_string();
    }
    let mut start = at.saturating_sub(BEFORE);
    while start > 0 && start < at && !chars[start - 1].is_whitespace() {
        start += 1;
    }
    let mut end = (at + AFTER).min(chars.len());
    while end < chars.len() && end > at && !chars[end].is_whitespace() {
        end -= 1;
    }
    let body: String = chars[start..end].iter().collect();
    format!("{}{}{}", if start > 0 { "…" } else { "" }, body.trim(), if end < chars.len() { "…" } else { "" })
}

#[derive(Debug, PartialEq)]
enum Side {
    Min,
    Max,
}

/// Which side of a one-sided limit the wording around `value` puts it on.
/// Small models often get "must not fall below 5°C" backwards; the words do not.
fn side_of(quote: &str, value: f64) -> Option<Side> {
    let chars: Vec<char> = quote.chars().collect();
    let (at, _) = numbers_at(quote).into_iter().find(|(_, v)| (v - value).abs() < 0.05)?;
    let before: String = chars[at.start.saturating_sub(100)..at.start].iter().collect::<String>().to_lowercase();
    let after: String = chars[at.end..(at.end + 30).min(chars.len())].iter().collect::<String>().to_lowercase();
    // Skip the unit and any bracketed conversion: "0°F (-18°C) or lower".
    let tail = after.trim_start_matches(|c: char| !c.is_alphabetic() || c == 'f' || c == 'c').trim_start();
    if ["or lower", "or less", "or colder", "or below", "maximum", "max"].iter().any(|w| tail.starts_with(w)) {
        return Some(Side::Max);
    }
    if ["or higher", "or more", "or warmer", "or above", "minimum", "min"].iter().any(|w| tail.starts_with(w)) {
        return Some(Side::Min);
    }
    let negated = ["not ", "never", "too low", "too high", "avoid", "n't "].iter().any(|w| before.contains(w));
    let last = |words: &[&str]| words.iter().filter_map(|w| before.rfind(w)).max();
    let below = last(&["below", "lower than", "under", "fall", "drop"]);
    let above = last(&["above", "higher than", "exceed", "over", "rise"]);
    match (below, above) {
        (Some(b), a) if a.is_none_or(|a| b > a) => Some(if negated { Side::Min } else { Side::Max }),
        (_, Some(_)) => Some(if negated { Side::Max } else { Side::Min }),
        _ => None,
    }
}

fn to_celsius(f: f64) -> f64 {
    ((f - 32.0) * 5.0 / 9.0 * 10.0).round() / 10.0
}

/// Keep only what the excerpts support, in °C or %, without duplicates.
pub fn verify(answer: &str, excerpts: &[String], source_id: &str, source_title: &str) -> Vec<Limit> {
    let Ok(parsed) = serde_json::from_str::<Value>(answer) else { return vec![] };
    let found: Vec<Found> = parsed
        .get("limits")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(|i| serde_json::from_value(i.clone()).ok()).collect())
        .unwrap_or_default();

    let mut out: Vec<Limit> = Vec::new();
    for f in found {
        let Some(quote) = f.excerpt.checked_sub(1).and_then(|i| excerpts.get(i)) else { continue };
        let fits = match (f.kind.as_str(), f.unit.as_str()) {
            ("temperature", "C" | "F") => has_temperature(quote),
            ("humidity", "%") => has_humidity(quote),
            _ => false,
        };
        if !fits || (f.min.is_none() && f.max.is_none()) {
            continue;
        }
        let written = numbers(quote);
        let stated = |v: Option<f64>| v.is_none_or(|v| written.iter().any(|w| (w - v).abs() < 0.05));
        if !stated(f.min) || !stated(f.max) {
            continue;
        }
        // A one-sided limit goes on the side its wording says.
        let (raw_min, raw_max) = match (f.min, f.max) {
            (Some(v), None) | (None, Some(v)) => match side_of(quote, v) {
                Some(Side::Min) => (Some(v), None),
                Some(Side::Max) => (None, Some(v)),
                None => (f.min, f.max),
            },
            both => both,
        };
        let canonical = |v: Option<f64>| v.map(|v| if f.unit == "F" { to_celsius(v) } else { v });
        let (min, max) = (canonical(raw_min), canonical(raw_max));
        if let (Some(lo), Some(hi)) = (min, max) {
            if lo > hi {
                continue;
            }
        }
        let subject = f.subject.trim().to_string();
        // The same limit written in °F and in °C differs only by rounding.
        let near = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => (a - b).abs() <= 0.5,
            (None, None) => true,
            _ => false,
        };
        if subject.is_empty() || out.iter().any(|l| l.kind == f.kind && near(l.min, min) && near(l.max, max)) {
            continue;
        }
        out.push(Limit {
            subject,
            kind: f.kind,
            min,
            max,
            basis: Basis { source_id: source_id.into(), source_title: source_title.into(), quote: focus(quote, raw_min.or(raw_max).unwrap_or_default()) },
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANUAL: &str = "Fresh food storage\n• Keep the fresh food compartment\nbetween 34°F and 40°F with an\noptimum temperature of 37°F. \
        Frozen food storage • Keep the freezer compartment at 0°F\nor lower. Performance may be affected if the voltage varies by 10% or more. \
        The humidity level can be set within a range of 35% RH to 80% RH. Cuando use por primera vez el deshumedificador, coloque el control a 45% ó 50%. \
        A restocking fee that is 35% of the purchase price applies. DO NOT install where the temperature will drop below 0°F (-18°C) or rise above 110°F (43°C).";

    #[test]
    fn picks_sentences_with_limits_and_skips_noise() {
        let found = excerpts(MANUAL);
        assert_eq!(found.len(), 4, "{found:#?}");
        assert!(found[0].starts_with("Keep the fresh food"));
        assert!(found.iter().all(|e| !e.contains("voltage") && !e.contains("restocking") && !e.contains("Cuando")));
    }

    #[test]
    fn reads_signs_and_ranges() {
        assert_eq!(numbers("drop below 0°F (-18°C) or rise above 110°F"), vec![0.0, -18.0, 110.0]);
        assert_eq!(numbers("Range 41 - 66 °F / 5 – 18 °C"), vec![41.0, 66.0, 5.0, 18.0]);
        assert_eq!(numbers("between 5-18°C and 48 – 50.9°F"), vec![5.0, 18.0, 48.0, 50.9]);
    }

    #[test]
    fn keeps_only_numbers_the_manual_states() {
        let ex = excerpts(MANUAL);
        let answer = json!({ "limits": [
            { "excerpt": 1, "subject": "Fresh food", "kind": "temperature", "min": 34, "max": 40, "unit": "F" },
            { "excerpt": 2, "subject": "Freezer", "kind": "temperature", "min": null, "max": 0, "unit": "F" },
            { "excerpt": 3, "subject": "Room", "kind": "humidity", "min": 35, "max": 80, "unit": "%" },
            { "excerpt": 4, "subject": "Room", "kind": "temperature", "min": -18, "max": 43, "unit": "C" },
            // Invented: -20 is not in the sentence.
            { "excerpt": 2, "subject": "Freezer", "kind": "temperature", "min": -20, "max": 0, "unit": "F" },
            // Wrong kind for the sentence, and an excerpt that does not exist.
            { "excerpt": 1, "subject": "Fridge", "kind": "humidity", "min": 34, "max": 40, "unit": "%" },
            { "excerpt": 9, "subject": "Ghost", "kind": "temperature", "min": 1, "max": 2, "unit": "C" }
        ]}).to_string();
        let limits = verify(&answer, &ex, "s1", "Fridge manual");
        let got: Vec<(&str, Option<f64>, Option<f64>)> = limits.iter().map(|l| (l.subject.as_str(), l.min, l.max)).collect();
        assert_eq!(got, vec![
            ("Fresh food", Some(1.1), Some(4.4)),
            ("Freezer", None, Some(-17.8)),
            ("Room", Some(35.0), Some(80.0)),
            ("Room", Some(-18.0), Some(43.0)),
        ]);
        assert_eq!(limits[1].basis.quote, "Keep the freezer compartment at 0°F or lower.");
    }

    #[test]
    fn the_wording_decides_the_side_of_a_one_sided_limit() {
        let side = |q: &str, v: f64| side_of(q, v);
        assert_eq!(side("Keep the freezer compartment at 0°F or lower.", 0.0), Some(Side::Max));
        assert_eq!(side("Keep it at 0°F (-18°C) or lower.", -18.0), Some(Side::Max));
        assert_eq!(side("Place the unit where the temperature will not fall below 41°F (5°C).", 5.0), Some(Side::Min));
        assert_eq!(side("Do not operate when the outdoor temperature is at or below 32°F (0°C).", 0.0), Some(Side::Min));
        assert_eq!(side("Room temperature is too low, below 5°C (41°F).", 5.0), Some(Side::Min));
        assert_eq!(side("Choose an area with temperatures above 60°F.", 60.0), Some(Side::Min));
        assert_eq!(side("The water must never rise above 60°C.", 60.0), Some(Side::Max));
        assert_eq!(side("Wine is best stored at approximately 55°F.", 55.0), None);

        // The model put the bound on the wrong side; the wording corrects it.
        let ex = vec!["Do not operate when the outdoor temperature is at or below 32°F (0°C).".to_string()];
        let answer = json!({ "limits": [{ "excerpt": 1, "subject": "Outdoors", "kind": "temperature", "min": null, "max": 0, "unit": "C" }] }).to_string();
        let limit = &verify(&answer, &ex, "s", "t")[0];
        assert_eq!((limit.min, limit.max), (Some(0.0), None));
    }

    #[test]
    fn a_broken_answer_yields_nothing() {
        assert!(verify("not json", &excerpts(MANUAL), "s", "t").is_empty());
    }
}
