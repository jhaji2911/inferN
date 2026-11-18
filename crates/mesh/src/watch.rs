//! Watches: something a device keeps an eye on, such as a fridge display seen
//! through a phone camera, and the ladder that decides what a reading means.
//!
//! The ladder, cheapest first; each level runs only if the one before it is
//! not sure:
//! 0. sense: a reading arrives (a camera frame read on the device, or a value
//!    posted by a sensor or plugin), with how confident the read was;
//! 1. rules: limits held for N minutes, a rising trend, an unreadable display.
//!    A clearly normal reading stops here and costs nothing;
//! 2. the small model on this device judges the recent readings;
//! 3. escalation: a stronger device runs the matching workflow against the
//!    site's procedures;
//! 4. people: an alert reaches every paired device until someone acknowledges.
//!
//! This file holds the data and the deterministic parts (reading text into a
//! number, the rules). The node runs levels 2 to 4.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;

/// Readings kept per watch, in memory and on disk.
pub const HISTORY: usize = 720;
/// Within this many degrees of a limit counts as close.
const MARGIN: f64 = 0.5;
/// A rise this fast (per hour) towards the upper limit is worth a look.
const RISING_PER_HOUR: f64 = 2.0;
/// Reads below this confidence are treated as unreadable.
pub const MIN_READ_CONFIDENCE: f32 = 0.5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Watch {
    pub id: String,
    pub name: String,
    pub zone: String,
    /// What is measured; the rules and workflow treat it as °C.
    pub kind: String,
    /// Passed to the workflow: pharma, dairy, frozen, ...
    pub product: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// How long a reading must stay out of range before it is a breach.
    pub sustain_minutes: u32,
    /// How often a reading is expected; three missed is a stale feed.
    pub interval_s: u32,
    /// Workflow a stronger device runs on escalation.
    pub workflow: Option<String>,
    pub enabled: bool,
    pub created_at: u64,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            zone: String::new(),
            kind: "temperature".into(),
            product: "pharma".into(),
            min: Some(2.0),
            max: Some(8.0),
            sustain_minutes: 10,
            interval_s: 60,
            workflow: Some("cold-chain-triage".into()),
            enabled: true,
            created_at: 0,
        }
    }
}

impl Watch {
    pub fn limits(&self) -> String {
        match (self.min, self.max) {
            (Some(lo), Some(hi)) => format!("{lo} to {hi} °C"),
            (None, Some(hi)) => format!("at most {hi} °C"),
            (Some(lo), None) => format!("at least {lo} °C"),
            (None, None) => "no limits set".into(),
        }
    }

    fn out_of_range(&self, value: f64) -> bool {
        self.max.is_some_and(|hi| value > hi) || self.min.is_some_and(|lo| value < lo)
    }

    fn near_limit(&self, value: f64) -> bool {
        self.max.is_some_and(|hi| value > hi - MARGIN) || self.min.is_some_and(|lo| value < lo + MARGIN)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub ts: u64,
    /// None when the display could not be read.
    pub value: Option<f64>,
    pub confidence: f32,
    /// camera, manual, or the plugin that sent it.
    pub source: String,
    /// What the text recognition saw, trimmed; for the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Normal,
    Watching,
    Alert,
    Unknown,
}

/// What one level of the ladder did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub level: u8,
    pub name: String,
    /// ok, flag, skip, alert, failed ...
    pub outcome: String,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub took_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assessment {
    pub ts: u64,
    pub value: Option<f64>,
    pub status: Status,
    pub steps: Vec<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    pub id: String,
    pub watch_id: String,
    pub watch_name: String,
    pub zone: String,
    pub origin_node: String,
    pub origin_name: String,
    /// breach (the reading) or stale (no readings). Old alerts have none.
    #[serde(default)]
    pub kind: String,
    /// critical, warning or info.
    pub severity: String,
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub actions: Vec<String>,
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acked_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acked_at: Option<u64>,
}

impl Alert {
    /// Whether this alert is about the feed stopping, not the reading.
    pub fn is_stale(&self) -> bool {
        self.kind == "stale" || (self.kind.is_empty() && self.title.ends_with(": no readings"))
    }
}

// ---- level 0: text to a reading ------------------------------------------------

/// Find the temperature in text read off a display. Returns the value and how
/// sure the read is: a number marked with ° or C is surer than a bare number,
/// and several competing numbers make it less sure.
pub fn parse_reading(text: &str) -> Option<(f64, f32)> {
    let normalized = text.replace(['\u{2212}', '\u{2013}'], "-").replace(',', ".");
    // Displays space their digits, so recognition returns "9. 2" for 9.2:
    // drop spaces around a decimal point that sits between digits.
    let raw: Vec<char> = normalized.chars().collect();
    let mut chars: Vec<char> = Vec::with_capacity(raw.len());
    for (i, &c) in raw.iter().enumerate() {
        if c == ' ' {
            let prev = chars.last().copied();
            let next = raw[i + 1..].iter().copied().find(|ch| *ch != ' ');
            let before_digit = chars.len() >= 2 && chars[chars.len() - 2].is_ascii_digit();
            let joins_after_point = prev == Some('.') && before_digit && next.is_some_and(|n| n.is_ascii_digit());
            let joins_before_point = prev.is_some_and(|p| p.is_ascii_digit()) && next == Some('.') && {
                let after: Vec<char> = raw[i + 1..].iter().copied().filter(|ch| *ch != ' ').take(2).collect();
                after.get(1).is_some_and(|d| d.is_ascii_digit())
            };
            if joins_after_point || joins_before_point {
                continue;
            }
        }
        chars.push(c);
    }
    let mut candidates: Vec<(f64, bool)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit() || (chars[i] == '-' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()));
        // A digit glued to letters before it (a model number like "K2") is not a reading.
        let glued = i > 0 && chars[i - 1].is_alphabetic();
        if !starts || glued {
            i += 1;
            continue;
        }
        let begin = i;
        i += 1;
        while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()))) {
            i += 1;
        }
        let token: String = chars[begin..i].iter().collect();
        let Ok(value) = token.parse::<f64>() else { continue };
        // What follows: spaces, then ° or C or F marks a temperature.
        let mut j = i;
        while j < chars.len() && chars[j] == ' ' {
            j += 1;
        }
        let marked = chars.get(j).is_some_and(|c| matches!(c, '°' | 'º' | '˚')) || (chars.get(j).is_some_and(|c| matches!(c, 'C' | 'c')) && !chars.get(j + 1).is_some_and(|c| c.is_alphabetic()));
        let fahrenheit = (chars.get(j).is_some_and(|c| matches!(c, '°' | 'º' | '˚')) && chars.get(j + 1).is_some_and(|c| matches!(c, 'F' | 'f'))) || (chars.get(j).is_some_and(|c| matches!(c, 'F')) && !chars.get(j + 1).is_some_and(|c| c.is_alphabetic()));
        let value = if fahrenheit { ((value - 32.0) * 5.0 / 9.0 * 10.0).round() / 10.0 } else { value };
        // Plausible for a fridge, freezer or room; rules out dates and clocks.
        if (-60.0..=80.0).contains(&value) {
            candidates.push((value, marked || fahrenheit));
        }
    }
    let marked: Vec<f64> = candidates.iter().filter(|(_, m)| *m).map(|(v, _)| *v).collect();
    if let Some(&value) = marked.first() {
        let confidence = if marked.len() == 1 { 0.95 } else { 0.7 };
        return Some((value, confidence));
    }
    match candidates.len() {
        0 => None,
        1 => Some((candidates[0].0, 0.75)),
        _ => Some((candidates[0].0, 0.4)),
    }
}

/// A camera read that jumps faster than a fridge or room can change is more
/// likely a misread than a reading: over 2 °C at more than 2 °C a minute.
pub fn plausible(previous: Option<&Reading>, value: f64, ts: u64) -> bool {
    let Some((prev_value, prev_ts)) = previous.and_then(|r| r.value.filter(|_| r.confidence >= MIN_READ_CONFIDENCE).map(|v| (v, r.ts))) else {
        return true;
    };
    let minutes = (ts.saturating_sub(prev_ts) as f64 / 60_000.0).max(0.5);
    let jump = (value - prev_value).abs();
    jump <= 2.0 || jump / minutes <= 2.0
}

// ---- level 1: rules --------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RuleOutcome {
    /// normal, flag (worth a closer look) or breach.
    pub verdict: &'static str,
    pub minutes_out_of_range: u32,
    /// Degrees per hour over the last 15 minutes, when there is enough data.
    pub trend_per_hour: Option<f64>,
    pub reasons: Vec<String>,
}

/// A pause longer than this ends a session: readings before it are history,
/// not the current state.
pub fn session_gap_ms(watch: &Watch) -> u64 {
    3 * watch.interval_s.max(10) as u64 * 1000
}

/// The readings since the last pause, oldest first.
pub fn current_session<'a>(watch: &Watch, history: &'a [Reading]) -> &'a [Reading] {
    let gap = session_gap_ms(watch);
    let mut start = history.len();
    while start > 0 {
        let here = &history[start - 1];
        if start < history.len() && history[start].ts.saturating_sub(here.ts) > gap {
            break;
        }
        start -= 1;
    }
    &history[start..]
}

/// Apply the watch's rules to its history (oldest first, latest last). Only
/// the current session counts.
pub fn evaluate(watch: &Watch, history: &[Reading]) -> RuleOutcome {
    let history = current_session(watch, history);
    let mut reasons = Vec::new();
    let Some(latest) = history.last() else {
        return RuleOutcome { verdict: "normal", minutes_out_of_range: 0, trend_per_hour: None, reasons };
    };
    // Unreadable reads in a row.
    // Unreadable reads in a row, with no long gap between them: frames from
    // before a pause do not add up with new ones.
    let unreadable = history.iter().rev().take_while(|r| r.value.is_none() || r.confidence < MIN_READ_CONFIDENCE).count();
    if unreadable >= 3 {
        reasons.push(format!("the display could not be read {unreadable} times in a row"));
        return RuleOutcome { verdict: "breach", minutes_out_of_range: 0, trend_per_hour: None, reasons };
    }
    let readable: Vec<&Reading> = history.iter().filter(|r| r.value.is_some() && r.confidence >= MIN_READ_CONFIDENCE).collect();
    let Some(current) = readable.last().copied() else {
        reasons.push("no clear reading yet".into());
        return RuleOutcome { verdict: "flag", minutes_out_of_range: 0, trend_per_hour: None, reasons };
    };
    if unreadable > 0 {
        reasons.push("the latest frame could not be read".into());
    }
    let value = current.value.unwrap_or_default();

    // How long it has been out of range without a break.
    let mut streak_start = None;
    for reading in readable.iter().rev() {
        if watch.out_of_range(reading.value.unwrap_or_default()) {
            streak_start = Some(reading.ts);
        } else {
            break;
        }
    }
    let minutes_out = streak_start.map_or(0, |start| (latest.ts.saturating_sub(start) / 60_000) as u32);

    // Trend: least squares over the last 15 minutes.
    let window: Vec<(f64, f64)> = readable
        .iter()
        .filter(|r| current.ts.saturating_sub(r.ts) <= 15 * 60_000)
        .map(|r| (r.ts as f64 / 3_600_000.0, r.value.unwrap_or_default()))
        .collect();
    let trend = if window.len() >= 3 && window.last().unwrap().0 - window[0].0 > 1.0 / 60.0 {
        let n = window.len() as f64;
        let (sx, sy) = window.iter().fold((0.0, 0.0), |(a, b), (x, y)| (a + x, b + y));
        let (mx, my) = (sx / n, sy / n);
        let (num, den) = window.iter().fold((0.0, 0.0), |(a, b), (x, y)| (a + (x - mx) * (y - my), b + (x - mx).powi(2)));
        (den > 0.0).then(|| num / den)
    } else {
        None
    };

    let verdict = if watch.out_of_range(value) {
        if minutes_out >= watch.sustain_minutes {
            reasons.push(format!("{value} °C has been outside {} for {minutes_out} min", watch.limits()));
            "breach"
        } else {
            reasons.push(format!("{value} °C is outside {}, for {minutes_out} min so far", watch.limits()));
            "flag"
        }
    } else if watch.near_limit(value) {
        reasons.push(format!("{value} °C is close to the limit ({})", watch.limits()));
        "flag"
    } else if trend.is_some_and(|t| t >= RISING_PER_HOUR) && watch.max.is_some() {
        reasons.push(format!("rising {:.1} °C per hour towards {} °C", trend.unwrap_or_default(), watch.max.unwrap_or_default()));
        "flag"
    } else if unreadable > 0 {
        "flag"
    } else {
        "normal"
    };
    RuleOutcome { verdict, minutes_out_of_range: minutes_out, trend_per_hour: trend, reasons }
}

/// No reading for three intervals: the camera or sensor has stopped.
pub fn is_stale(watch: &Watch, last_reading: Option<u64>, now: u64) -> bool {
    watch.enabled && last_reading.is_some_and(|ts| now.saturating_sub(ts) > 3 * watch.interval_s.max(10) as u64 * 1000)
}

// ---- store ---------------------------------------------------------------------

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    watches: Vec<Watch>,
    #[serde(default)]
    history: HashMap<String, Vec<Reading>>,
    #[serde(default)]
    assessments: HashMap<String, Assessment>,
    #[serde(default)]
    alerts: Vec<Alert>,
}

#[derive(Default)]
struct State {
    watches: Vec<Watch>,
    history: HashMap<String, VecDeque<Reading>>,
    assessments: HashMap<String, Assessment>,
    alerts: Vec<Alert>,
    /// Watches with a ladder run in progress, so readings do not pile up.
    busy: std::collections::HashSet<String>,
}

pub struct WatchStore {
    path: PathBuf,
    state: Mutex<State>,
}

/// What a device tells its peers about each of its watches, so every device
/// can show who is watching what. Small: no ladder, a short series.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchSummary {
    pub id: String,
    pub name: String,
    pub zone: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub enabled: bool,
    pub status: Option<Status>,
    pub value: Option<f64>,
    pub ts: Option<u64>,
    pub source: Option<String>,
    #[serde(default)]
    pub series: Vec<(u64, f64)>,
}

/// A watch as the screens show it.
#[derive(Debug, Clone, Serialize)]
pub struct WatchView {
    #[serde(flatten)]
    pub watch: Watch,
    pub latest: Option<Reading>,
    pub assessment: Option<Assessment>,
    /// Recent readable values for a sparkline: (ts, value).
    pub series: Vec<(u64, f64)>,
}

impl WatchStore {
    pub fn open(path: PathBuf) -> Self {
        let saved: Saved = std::fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let state = State {
            watches: saved.watches,
            history: saved.history.into_iter().map(|(id, list)| (id, list.into_iter().collect())).collect(),
            assessments: saved.assessments,
            alerts: saved.alerts,
            busy: Default::default(),
        };
        Self { path, state: Mutex::new(state) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn save(&self, state: &State) {
        let saved = Saved {
            watches: state.watches.clone(),
            history: state.history.iter().map(|(id, list)| (id.clone(), list.iter().cloned().collect())).collect(),
            assessments: state.assessments.clone(),
            alerts: state.alerts.clone(),
        };
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string(&saved) {
            let tmp = self.path.with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    pub fn list(&self) -> Vec<WatchView> {
        let state = self.lock();
        state
            .watches
            .iter()
            .map(|watch| {
                let history = state.history.get(&watch.id);
                WatchView {
                    watch: watch.clone(),
                    latest: history.and_then(|h| h.back().cloned()),
                    assessment: state.assessments.get(&watch.id).cloned(),
                    series: history
                        .map(|h| h.iter().filter_map(|r| r.value.filter(|_| r.confidence >= MIN_READ_CONFIDENCE).map(|v| (r.ts, v))).rev().take(120).collect::<Vec<_>>().into_iter().rev().collect())
                        .unwrap_or_default(),
                }
            })
            .collect()
    }

    pub fn summaries(&self) -> Vec<WatchSummary> {
        self.list()
            .into_iter()
            .map(|view| WatchSummary {
                id: view.watch.id.clone(),
                name: view.watch.name.clone(),
                zone: view.watch.zone.clone(),
                min: view.watch.min,
                max: view.watch.max,
                enabled: view.watch.enabled,
                status: view.latest.as_ref().and(view.assessment.as_ref()).map(|a| a.status),
                value: view.latest.as_ref().and_then(|r| r.value),
                ts: view.latest.as_ref().map(|r| r.ts),
                source: view.latest.as_ref().map(|r| r.source.clone()),
                series: view.series.iter().rev().take(30).rev().copied().collect(),
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<Watch> {
        self.lock().watches.iter().find(|w| w.id == id).cloned()
    }

    pub fn put(&self, mut watch: Watch, now: u64) -> Result<Watch, String> {
        watch.name = watch.name.trim().to_string();
        if watch.name.is_empty() || watch.name.len() > 80 {
            return Err("Give the watch a name of up to 80 characters.".into());
        }
        if let (Some(lo), Some(hi)) = (watch.min, watch.max) {
            if lo >= hi {
                return Err("The lower limit must be below the upper limit.".into());
            }
        }
        watch.interval_s = watch.interval_s.clamp(5, 3600);
        watch.sustain_minutes = watch.sustain_minutes.min(24 * 60);
        let mut state = self.lock();
        if watch.id.is_empty() {
            watch.id = format!("w{}", &crate::pairing::random_session()[..10]);
            watch.created_at = now;
        }
        match state.watches.iter_mut().find(|w| w.id == watch.id) {
            Some(existing) => {
                watch.created_at = existing.created_at;
                *existing = watch.clone();
            }
            None => state.watches.push(watch.clone()),
        }
        self.save(&state);
        Ok(watch)
    }

    pub fn remove(&self, id: &str) -> bool {
        let mut state = self.lock();
        let before = state.watches.len();
        state.watches.retain(|w| w.id != id);
        state.history.remove(id);
        state.assessments.remove(id);
        let removed = state.watches.len() != before;
        if removed {
            self.save(&state);
        }
        removed
    }

    /// Add a reading; returns the history, oldest first.
    pub fn record(&self, id: &str, reading: Reading) -> Vec<Reading> {
        let mut state = self.lock();
        let history = state.history.entry(id.to_string()).or_default();
        history.push_back(reading);
        while history.len() > HISTORY {
            history.pop_front();
        }
        let out = history.iter().cloned().collect();
        self.save(&state);
        out
    }

    pub fn last(&self, id: &str) -> Option<Reading> {
        self.lock().history.get(id).and_then(|h| h.back().cloned())
    }

    /// The latest reading that was read clearly.
    pub fn last_clear(&self, id: &str) -> Option<Reading> {
        self.lock().history.get(id).and_then(|h| h.iter().rev().find(|r| r.value.is_some() && r.confidence >= MIN_READ_CONFIDENCE).cloned())
    }

    pub fn last_reading_at(&self, id: &str) -> Option<u64> {
        self.lock().history.get(id).and_then(|h| h.back()).map(|r| r.ts)
    }

    pub fn set_assessment(&self, id: &str, assessment: Assessment) {
        let mut state = self.lock();
        state.assessments.insert(id.to_string(), assessment);
        self.save(&state);
    }

    /// Claim a watch for a ladder run; false if one is already running.
    pub fn begin(&self, id: &str) -> bool {
        self.lock().busy.insert(id.to_string())
    }

    pub fn end(&self, id: &str) {
        self.lock().busy.remove(id);
    }

    // ---- alerts

    pub fn alerts(&self) -> Vec<Alert> {
        let mut alerts = self.lock().alerts.clone();
        alerts.sort_by(|a, b| b.updated_at.max(b.created_at).cmp(&a.updated_at.max(a.created_at)));
        alerts
    }

    /// The open (unacknowledged) alert about a watch's reading, if any.
    pub fn open_alert(&self, watch_id: &str) -> Option<Alert> {
        self.lock().alerts.iter().find(|a| a.watch_id == watch_id && a.acked_at.is_none() && !a.is_stale()).cloned()
    }

    /// Whether a no-readings alert for this watch was raised after `ts`.
    pub fn stale_alerted_since(&self, watch_id: &str, ts: u64) -> bool {
        self.lock().alerts.iter().any(|a| a.watch_id == watch_id && a.is_stale() && a.created_at > ts)
    }

    /// The latest alert for a watch that someone acknowledged within `within_ms`.
    pub fn recently_acked(&self, watch_id: &str, now: u64, within_ms: u64) -> Option<Alert> {
        self.lock()
            .alerts
            .iter()
            .filter(|a| a.watch_id == watch_id && !a.is_stale() && a.acked_at.is_some_and(|at| now.saturating_sub(at) < within_ms))
            .max_by_key(|a| a.acked_at)
            .cloned()
    }

    /// Insert or update an alert (by id). Returns true if it is new here.
    pub fn upsert_alert(&self, alert: Alert) -> bool {
        let mut state = self.lock();
        let new = match state.alerts.iter_mut().find(|a| a.id == alert.id) {
            Some(existing) => {
                // An acknowledgement is never undone by an older copy.
                let acked = existing.acked_at.is_some();
                if !acked || alert.acked_at.is_some() {
                    *existing = alert;
                }
                false
            }
            None => {
                state.alerts.push(alert);
                true
            }
        };
        let len = state.alerts.len();
        if len > 100 {
            state.alerts.drain(..len - 100);
        }
        self.save(&state);
        new
    }

    /// Mark an alert acknowledged. Returns it, or None if unknown.
    pub fn ack(&self, id: &str, by: &str, at: u64) -> Option<Alert> {
        let mut state = self.lock();
        let alert = state.alerts.iter_mut().find(|a| a.id == id)?;
        if alert.acked_at.is_none() {
            alert.acked_at = Some(at);
            alert.acked_by = Some(by.to_string());
            alert.updated_at = at;
        }
        let out = alert.clone();
        self.save(&state);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(ts_min: u64, value: f64) -> Reading {
        Reading { ts: ts_min * 60_000, value: Some(value), confidence: 0.95, source: "test".into(), raw: None }
    }

    #[test]
    fn reads_a_temperature_off_a_display() {
        assert_eq!(parse_reading("FRIDGE 1\n4.2 °C\n12:41"), Some((4.2, 0.95)));
        assert_eq!(parse_reading("-18.5C"), Some((-18.5, 0.95)));
        assert_eq!(parse_reading("TEMP 9,1 °C"), Some((9.1, 0.95)));
        assert_eq!(parse_reading("46.4°F").map(|r| r.0), Some(8.0));
        // A bare number is less certain; a model number is not a reading.
        assert_eq!(parse_reading("Model K2\n5.5"), Some((5.5, 0.75)));
        // Several bare numbers: unsure.
        assert!(parse_reading("3 7 5").unwrap().1 < MIN_READ_CONFIDENCE);
        assert_eq!(parse_reading("no digits here"), None);
        // Spaced segment digits, as recognition returns them.
        assert_eq!(parse_reading("FRIDGE 1 • MIN/MAX 9. 2°c MODEL TX-22 14:05"), Some((9.2, 0.95)));
        assert_eq!(parse_reading("7 .9 °C"), Some((7.9, 0.95)));
        assert_eq!(parse_reading("2026"), None);
    }

    fn fridge() -> Watch {
        Watch { id: "w".into(), name: "Fridge".into(), min: Some(2.0), max: Some(8.0), sustain_minutes: 10, ..Watch::default() }
    }

    #[test]
    fn normal_readings_stop_at_the_rules() {
        let history: Vec<Reading> = (0..10).map(|m| reading(m, 4.5)).collect();
        assert_eq!(evaluate(&fridge(), &history).verdict, "normal");
    }

    #[test]
    fn a_short_excursion_is_flagged_and_a_long_one_is_a_breach() {
        let mut history: Vec<Reading> = (0..5).map(|m| reading(m, 5.0)).collect();
        history.extend((5..9).map(|m| reading(m, 9.0)));
        let outcome = evaluate(&fridge(), &history);
        assert_eq!(outcome.verdict, "flag");
        assert_eq!(outcome.minutes_out_of_range, 3);
        history.extend((9..17).map(|m| reading(m, 9.4)));
        let outcome = evaluate(&fridge(), &history);
        assert_eq!(outcome.verdict, "breach", "{outcome:?}");
        assert_eq!(outcome.minutes_out_of_range, 11);
    }

    #[test]
    fn a_fast_rise_is_flagged_before_it_crosses() {
        let history: Vec<Reading> = (0..10).map(|m| reading(m, 4.0 + m as f64 * 0.1)).collect();
        let outcome = evaluate(&fridge(), &history);
        assert_eq!(outcome.verdict, "flag", "{outcome:?}");
        assert!(outcome.trend_per_hour.unwrap() > 5.0);
    }

    #[test]
    fn an_unreadable_display_is_flagged_then_breached() {
        let mut history = vec![reading(0, 5.0)];
        let blank = |m: u64| Reading { ts: m * 60_000, value: None, confidence: 0.0, source: "camera".into(), raw: None };
        history.push(blank(1));
        assert_eq!(evaluate(&fridge(), &history).verdict, "flag");
        history.push(blank(2));
        history.push(blank(3));
        assert_eq!(evaluate(&fridge(), &history).verdict, "breach");
        // After a pause, old unreadable frames do not count with a new one.
        let mut paused = vec![reading(0, 5.0), blank(1), blank(2)];
        paused.push(blank(30));
        assert_eq!(evaluate(&fridge(), &paused).verdict, "flag");
    }

    #[test]
    fn acknowledging_a_stopped_feed_does_not_silence_a_warm_fridge() {
        let dir = std::env::temp_dir().join(format!("watch-kinds-{}", std::process::id()));
        let store = WatchStore::open(dir.join("w.json"));
        let alert = |id: &str, kind: &str, title: &str| Alert {
            id: id.into(), watch_id: "w".into(), watch_name: "Fridge".into(), zone: String::new(), origin_node: String::new(), origin_name: String::new(),
            kind: kind.into(), severity: "warning".into(), title: title.into(), detail: String::new(), actions: vec![], created_at: 1, updated_at: 1, acked_by: None, acked_at: None,
        };
        store.upsert_alert(alert("s", "stale", "Fridge: no readings"));
        store.upsert_alert(alert("old", "", "Fridge: no readings"));
        store.ack("s", "nurse", 100);
        store.ack("old", "nurse", 100);
        assert!(store.recently_acked("w", 200, 60_000).is_none(), "a stale ack must not hold breach alerts");
        assert!(store.open_alert("w").is_none());
        store.upsert_alert(alert("b", "breach", "Fridge: 9.2 °C"));
        assert_eq!(store.open_alert("w").map(|a| a.id), Some("b".into()));
        assert!(store.stale_alerted_since("w", 0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn readings_from_before_a_pause_do_not_count() {
        // Warm for 10 minutes, then the camera stopped for 6; now it reads 4.6.
        let mut history: Vec<Reading> = (0..10).map(|m| reading(m, 9.2)).collect();
        history.push(reading(16, 4.6));
        let outcome = evaluate(&fridge(), &history);
        assert_eq!(outcome.verdict, "normal", "{outcome:?}");
        // And warm again after the pause starts its own count.
        history.push(reading(17, 9.2));
        let outcome = evaluate(&fridge(), &history);
        assert_eq!(outcome.minutes_out_of_range, 0, "{outcome:?}");
        assert_eq!(outcome.verdict, "flag");
    }

    #[test]
    fn a_sudden_jump_from_the_camera_is_doubted() {
        let previous = reading(0, 4.6);
        assert!(plausible(Some(&previous), 5.1, 30_000));
        assert!(!plausible(Some(&previous), 9.0, 30_000), "4.6 to 9 in 30 s is a misread");
        assert!(plausible(Some(&previous), 9.0, 10 * 60_000), "4.4 °C over 10 min can happen with the door open");
        assert!(plausible(None, 9.0, 0));
    }

    #[test]
    fn a_feed_that_stops_is_stale() {
        let watch = Watch { interval_s: 60, ..fridge() };
        assert!(!is_stale(&watch, Some(0), 120_000));
        assert!(is_stale(&watch, Some(0), 200_000));
        assert!(!is_stale(&watch, None, 200_000));
    }
}
