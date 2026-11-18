//! The watch ladder on a node: levels 2 to 4 (local model, escalation to a
//! stronger device, alerting people) and alert delivery across the mesh.
//! Levels 0 and 1 are deterministic and live in `watch.rs`.

use super::*;
use crate::watch::{self, Alert, Assessment, Reading, RuleOutcome, Status, Step, Watch};
use serde_json::Value;

/// An open alert is repeated this often until someone acknowledges it.
const REMIND_EVERY_MS: u64 = 5 * 60_000;
/// After someone acknowledges, the same watch raises no new alert for this long.
const ACK_HOLDS_MS: u64 = 30 * 60_000;

const JUDGE_SYSTEM: &str = "You watch a temperature-controlled store for a care team. You get the limits and the latest readings, newest last. Decide if it needs a person now. Answer only with the JSON asked for. status: ok (normal, or a blip that is already recovering), watch (keep an eye on it), alert (a person must act now). confidence: 0 to 1. reason: one short sentence a busy nurse understands.";

const READ_PROMPT: &str = "This is a photo of a thermometer or temperature display. What temperature does it show? Reply with only the number and unit, for example 4.2 °C. If you cannot read it, reply unreadable.";

fn step(level: u8, name: &str, outcome: &str, detail: impl Into<String>, by: Option<String>, started: Instant) -> Step {
    Step { level, name: name.into(), outcome: outcome.into(), detail: detail.into(), by, took_ms: started.elapsed().as_millis() as u64 }
}

impl Node {
    pub fn watches(&self) -> &watch::WatchStore {
        &self.watches
    }

    /// Read a display in a camera frame: text recognition first (on this
    /// device, or a paired one), then the on-device vision model if the text
    /// gave no clear number. Blocking.
    fn read_display(&self, bytes: &[u8]) -> (Option<(f64, f32)>, String, String) {
        let ocr_label = ocr::engine().map(|engine| engine.label()).unwrap_or_else(|| "a paired device".into());
        let text = self.recognize_anywhere("frame.jpg", bytes).unwrap_or_default();
        let parsed = watch::parse_reading(&text);
        if parsed.is_some_and(|(_, confidence)| confidence >= watch::MIN_READ_CONFIDENCE) {
            return (parsed, text, ocr_label);
        }
        // Segment displays defeat text recognition more often than a vision model.
        if let Some(engine) = vision::engine() {
            if let Ok(answer) = vision::describe(bytes, Some(READ_PROMPT)) {
                if let Some((value, confidence)) = watch::parse_reading(&answer) {
                    return (Some((value, confidence.min(0.85))), answer, engine);
                }
            }
        }
        (parsed, text, ocr_label)
    }

    /// Level 0 from a camera frame, then the ladder.
    pub async fn watch_frame(self: &Arc<Self>, id: &str, bytes: Vec<u8>) -> Result<Assessment, String> {
        let watch = self.watches.get(id).ok_or("There is no watch with that id.")?;
        let started = Instant::now();
        let node = self.clone();
        let (parsed, text, engine) = tokio::task::spawn_blocking(move || node.read_display(&bytes)).await.map_err(|e| e.to_string())?;
        let raw: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
        // A jump no fridge can make is a misread until the next frame agrees.
        let now = now_ms();
        // A value from before a pause says nothing about this frame.
        let previous = self.watches.last_clear(id).filter(|r| now.saturating_sub(r.ts) <= watch::session_gap_ms(&watch));
        // Two frames in a row that agree are believed, however far they jumped.
        let confirmed = |value: f64| self.watches.last(id).and_then(|r| r.value).is_some_and(|last| (last - value).abs() <= 0.3);
        let doubted = parsed.is_some_and(|(value, _)| !watch::plausible(previous.as_ref(), value, now) && !confirmed(value));
        let parsed = if doubted { parsed.map(|(v, _)| (v, 0.45)) } else { parsed };
        let reading = Reading {
            ts: now,
            value: parsed.map(|(v, _)| v),
            confidence: parsed.map_or(0.0, |(_, c)| c),
            source: "camera".into(),
            raw: (!raw.is_empty()).then_some(raw.clone()),
        };
        let sense = match parsed {
            Some((value, _)) if doubted => step(
                0,
                "Sense",
                "unreadable",
                format!("Read {value} °C, but it was {} °C moments ago; treating it as a misread until the next frame", previous.and_then(|r| r.value).unwrap_or_default()),
                Some(engine),
                started,
            ),
            Some((value, confidence)) => step(0, "Sense", "ok", format!("Read {value} °C from the display ({:.0}% sure)", confidence * 100.0), Some(engine), started),
            None => step(0, "Sense", "unreadable", if raw.is_empty() { "No text found in the frame".to_string() } else { format!("No temperature in “{raw}”") }, Some(engine), started),
        };
        self.run_ladder(watch, reading, sense).await
    }

    /// Level 0 from a value a sensor, plugin or person sent, then the ladder.
    pub async fn watch_value(self: &Arc<Self>, id: &str, value: f64, confidence: f32, source: &str) -> Result<Assessment, String> {
        let watch = self.watches.get(id).ok_or("There is no watch with that id.")?;
        if !value.is_finite() {
            return Err("The reading must be a number.".into());
        }
        let started = Instant::now();
        let source = if source.trim().is_empty() { "manual" } else { source.trim() };
        let reading = Reading { ts: now_ms(), value: Some(value), confidence: confidence.clamp(0.0, 1.0), source: source.into(), raw: None };
        let sense = step(0, "Sense", "ok", format!("{value} °C from {source}"), None, started);
        self.run_ladder(watch, reading, sense).await
    }

    async fn run_ladder(self: &Arc<Self>, watch: Watch, reading: Reading, sense: Step) -> Result<Assessment, String> {
        let value = reading.value;
        let history = self.watches.record(&watch.id, reading);
        let mut steps = vec![sense];

        // Level 1: rules.
        let started = Instant::now();
        let rules = watch::evaluate(&watch, &history);
        let detail = if rules.reasons.is_empty() { format!("Within {}", watch.limits()) } else { rules.reasons.join("; ") };
        steps.push(step(1, "Rules", if rules.verdict == "normal" { "ok" } else { rules.verdict }, detail, None, started));

        // An unclear frame (unreadable, or held as a misread) waits for the
        // next one; only repeated failures reach the models, via a breach.
        let unclear = history.last().is_some_and(|r| r.value.is_none() || r.confidence < watch::MIN_READ_CONFIDENCE);
        let status = if rules.verdict == "normal" {
            Status::Normal
        } else if unclear && rules.verdict != "breach" {
            steps.push(step(2, "Local model", "skip", "Waiting for a clear frame before judging", None, Instant::now()));
            Status::Watching
        } else if !self.watches.begin(&watch.id) {
            steps.push(step(2, "Local model", "skip", "A check of this watch is already running", None, Instant::now()));
            Status::Watching
        } else {
            let status = self.upper_ladder(&watch, watch::current_session(&watch, &history), &rules, &mut steps).await;
            self.watches.end(&watch.id);
            status
        };

        let alert_id = self.watches.open_alert(&watch.id).map(|alert| alert.id);
        let assessment = Assessment { ts: now_ms(), value, status, steps, alert_id };
        let previous = self.watches.list().into_iter().find(|v| v.watch.id == watch.id).and_then(|v| v.assessment).map(|a| a.status);
        self.watches.set_assessment(&watch.id, assessment.clone());
        if previous != Some(status) {
            let label = |s: Status| match s {
                Status::Normal => "normal",
                Status::Watching => "watching",
                Status::Alert => "alert",
                Status::Unknown => "unknown",
            };
            self.emit("watch", format!("{}: {}", watch.name, label(status)));
        }
        Ok(assessment)
    }

    /// Levels 2 to 4 for a reading the rules flagged.
    async fn upper_ladder(self: &Arc<Self>, watch: &Watch, history: &[Reading], rules: &RuleOutcome, steps: &mut Vec<Step>) -> Status {
        let latest = history.iter().rev().find_map(|r| r.value.filter(|_| r.confidence >= watch::MIN_READ_CONFIDENCE));

        // An alert is already open: remind people, do not decide again.
        if let Some(mut alert) = self.watches.open_alert(&watch.id) {
            let now = now_ms();
            if let Some(value) = latest {
                alert.detail = format!("Now {value} °C. {}", rules.reasons.join("; "));
            }
            let remind = now.saturating_sub(alert.updated_at.max(alert.created_at)) >= REMIND_EVERY_MS;
            steps.push(step(2, "Local model", "skip", "An alert is already open and waiting for someone", None, Instant::now()));
            if remind {
                alert.updated_at = now;
                self.watches.upsert_alert(alert.clone());
                let reached = self.deliver_alert(alert.clone()).await;
                steps.push(step(4, "People", "alert", format!("Reminded {reached} paired device{} and this one", if reached == 1 { "" } else { "s" }), None, Instant::now()));
            } else {
                self.watches.upsert_alert(alert);
            }
            return Status::Alert;
        }

        // Someone is already handling it.
        if let Some(acked) = self.watches.recently_acked(&watch.id, now_ms(), ACK_HOLDS_MS) {
            let minutes = now_ms().saturating_sub(acked.acked_at.unwrap_or_default()) / 60_000;
            steps.push(step(2, "Local model", "skip", format!("{} acknowledged the alert {minutes} min ago; no new alert for 30 min", acked.acked_by.unwrap_or_default()), None, Instant::now()));
            return Status::Alert;
        }

        // Level 2: the small model on this device.
        let started = Instant::now();
        let mut judged: Option<(String, f64, String)> = None;
        let recent: Vec<String> = history
            .iter()
            .rev()
            .take(12)
            .map(|r| match r.value {
                Some(v) => format!("{:.0} min ago: {v} °C", (now_ms().saturating_sub(r.ts)) as f64 / 60_000.0),
                None => format!("{:.0} min ago: unreadable", (now_ms().saturating_sub(r.ts)) as f64 / 60_000.0),
            })
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        // Small models misread a series, so state the facts the rules worked out.
        let position = match latest {
            Some(v) if watch.max.is_some_and(|hi| v > hi) || watch.min.is_some_and(|lo| v < lo) => format!("{v} °C, OUTSIDE the safe range"),
            Some(v) => format!("{v} °C, inside the safe range"),
            None => "unreadable".to_string(),
        };
        let direction = match rules.trend_per_hour {
            Some(t) if t > 0.5 => format!("rising {t:.1} °C per hour"),
            Some(t) if t < -0.5 => format!("falling {:.1} °C per hour", -t),
            Some(_) => "steady".to_string(),
            None => "not enough readings to tell".to_string(),
        };
        let prompt = format!(
            "Watch: {} in {}. Product: {}. Safe range: {}. It counts as a breach after {} minutes outside it.\nLatest reading: {position}.\nTrend: {direction}.\nMinutes outside the range so far: {}.\nRules found: {}.\nReadings, oldest first, newest last:\n{}",
            watch.name, watch.zone, watch.product, watch.limits(), watch.sustain_minutes, rules.minutes_out_of_range, rules.reasons.join("; "), recent.join("\n")
        );
        let request: Result<InferRequest, _> = serde_json::from_value(json!({
            "prompt": prompt,
            "system": JUDGE_SYSTEM,
            "format": {
                "type": "object",
                "properties": {
                    "status": { "type": "string", "enum": ["ok", "watch", "alert"] },
                    "confidence": { "type": "number", "minimum": 0, "maximum": 1 },
                    "reason": { "type": "string", "maxLength": 200 }
                },
                "required": ["status", "confidence", "reason"]
            },
            "temperature": 0.0,
            "seed": 7,
            "max_output_tokens": 160,
            "privacy": "device",
            "retrieve": false
        }));
        match request {
            Ok(request) => match self.infer(request).await {
                Ok(outcome) => match workflow::parse_json(&outcome.text) {
                    Ok(value) => {
                        let status = value["status"].as_str().unwrap_or("watch").to_string();
                        let confidence = value["confidence"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0);
                        let reason = value["reason"].as_str().unwrap_or("").chars().take(200).collect::<String>();
                        steps.push(step(2, "Local model", &status, format!("{reason} ({:.0}% sure)", confidence * 100.0), Some(format!("{} · {}", outcome.served_by.node_name, outcome.served_by.model)), started));
                        judged = Some((status, confidence, reason));
                    }
                    Err(e) => steps.push(step(2, "Local model", "failed", format!("Unclear answer ({e}); deciding on the rules"), Some(outcome.served_by.model), started)),
                },
                Err(failure) => steps.push(step(2, "Local model", "skip", format!("No model on this device could judge it ({}); deciding on the rules", failure.message), None, started)),
            },
            Err(e) => steps.push(step(2, "Local model", "failed", e.to_string(), None, started)),
        }

        let breach = rules.verdict == "breach";
        let model_alarmed = judged.as_ref().is_some_and(|(status, _, _)| status == "alert");
        let model_calm = judged.as_ref().is_some_and(|(status, confidence, _)| status == "ok" && *confidence >= 0.7);
        if !breach && !model_alarmed {
            return if model_calm { Status::Normal } else { Status::Watching };
        }

        // Level 3: a stronger device checks it against the procedures.
        let started = Instant::now();
        let mut severity = if latest.is_none() { "warning".to_string() } else { "critical".to_string() };
        let mut actions: Vec<String> = Vec::new();
        let mut escalation_note = String::new();
        match (&watch.workflow, latest) {
            (Some(workflow_id), Some(value)) => {
                let inputs = json!({
                    "zone": watch.zone.chars().take(80).collect::<String>(),
                    "product": watch.product,
                    "temp_c": value,
                    "minutes_above_limit": rules.minutes_out_of_range,
                });
                match self.run_workflow(workflow_id, inputs, false).await {
                    Ok(run) => {
                        let out = &run.output;
                        let found = out["severity"].as_str().unwrap_or("critical").to_string();
                        actions = match &out["corrective_actions"] {
                            Value::Array(items) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).take(5).collect(),
                            Value::String(text) => text.lines().map(|l| l.trim_start_matches(['-', '*', ' ']).to_string()).filter(|l| !l.is_empty()).take(5).collect(),
                            _ => Vec::new(),
                        };
                        let by = run.trace.iter().rev().find(|t| t.kind == "llm" && !t.skipped).and_then(|t| t.note.clone());
                        steps.push(step(3, "Escalate", if found == "ok" { "ok" } else { "alert" }, format!("{workflow_id}: {found}, {}", out["action_code"].as_str().unwrap_or("no action code")), by, started));
                        if found == "ok" {
                            return Status::Watching;
                        }
                        severity = if found == "critical" { "critical".into() } else { "warning".into() };
                        escalation_note = out["log_entry"].as_str().unwrap_or("").chars().take(300).collect();
                    }
                    Err(e) => steps.push(step(3, "Escalate", "failed", format!("Could not reach a stronger model ({e}); alerting on the rules"), None, started)),
                }
            }
            (None, _) => steps.push(step(3, "Escalate", "skip", "No workflow set for this watch; alerting on the rules", None, started)),
            (_, None) => steps.push(step(3, "Escalate", "skip", "No clear reading to check; alerting that the display can't be read", None, started)),
        }

        // Level 4: people.
        let now = now_ms();
        let title = match latest {
            Some(value) if rules.verdict == "breach" || model_alarmed => format!("{}: {value} °C", watch.name),
            _ => format!("{}: display unreadable", watch.name),
        };
        let mut detail = rules.reasons.join("; ");
        // Join sentences without doubling their full stops.
        let join = |a: &str, b: &str| format!("{}. {}", a.trim_end_matches(['.', ' ']), b.trim());
        if let Some((_, _, reason)) = judged.as_ref().filter(|(s, _, _)| s == "alert") {
            detail = join(&detail, reason);
        }
        if !escalation_note.is_empty() {
            detail = join(&detail, &escalation_note);
        }
        let alert = Alert {
            id: format!("a{}", &pairing::random_session()[..12]),
            watch_id: watch.id.clone(),
            watch_name: watch.name.clone(),
            zone: watch.zone.clone(),
            origin_node: self.id().to_string(),
            origin_name: self.cfg.name.clone(),
            kind: "breach".into(),
            severity,
            title,
            detail,
            actions,
            created_at: now,
            updated_at: now,
            acked_by: None,
            acked_at: None,
        };
        self.watches.upsert_alert(alert.clone());
        let started = Instant::now();
        let reached = self.deliver_alert(alert).await;
        steps.push(step(4, "People", "alert", format!("Alerted this device and {reached} paired device{}", if reached == 1 { "" } else { "s" }), None, started));
        Status::Alert
    }

    /// Show an alert here and send it to every paired device that is online.
    /// Returns how many peers took it.
    async fn deliver_alert(self: &Arc<Self>, alert: Alert) -> usize {
        self.emit("alert", format!("{} ({})", alert.title, alert.severity));
        let node = self.clone();
        tokio::task::spawn_blocking(move || node.broadcast(&Op::Alert { alert }))
            .await
            .unwrap_or(0)
    }

    /// Send an op to every online peer at once; count who answered.
    fn broadcast(&self, op: &Op) -> usize {
        let online: Vec<String> = self.peers.lock().unwrap_or_else(|p| p.into_inner()).iter().filter(|(_, s)| s.online).map(|(id, _)| id.clone()).collect();
        std::thread::scope(|scope| {
            let handles: Vec<_> = online.iter().map(|id| scope.spawn(move || self.rpc(id, op, Duration::from_secs(4)).is_ok())).collect();
            handles.into_iter().filter_map(|h| h.join().ok()).filter(|ok| *ok).count()
        })
    }

    /// An alert from a paired device.
    pub(super) fn receive_alert(&self, peer: &TrustedPeer, alert: Alert) -> Reply {
        let title = alert.title.clone();
        if self.watches.upsert_alert(alert) {
            self.emit("alert", format!("{title} (from {})", peer.name));
        }
        Reply::Pong
    }

    /// Acknowledge an alert here and on every paired device.
    pub fn ack_alert(self: &Arc<Self>, id: &str) -> Option<Alert> {
        let by = self.cfg.name.clone();
        let alert = self.watches.ack(id, &by, now_ms())?;
        self.emit("alert", format!("{} acknowledged on {by}", alert.title));
        let node = self.clone();
        let op = Op::AlertAck { id: id.to_string(), by };
        std::thread::spawn(move || node.broadcast(&op));
        Some(alert)
    }

    pub(super) fn receive_ack(&self, id: &str, by: &str) -> Reply {
        if let Some(alert) = self.watches.ack(id, by, now_ms()) {
            self.emit("alert", format!("{} acknowledged on {by}", alert.title));
        }
        Reply::Pong
    }

    /// From the refresh loop: a feed that has stopped is itself an alert.
    pub(super) fn check_watches(self: &Arc<Self>) {
        let now = now_ms();
        for view in self.watches.list() {
            let watch = view.watch;
            let last = self.watches.last_reading_at(&watch.id);
            // One alert per silence: none again until readings resume and stop.
            if !watch::is_stale(&watch, last, now) || self.watches.stale_alerted_since(&watch.id, last.unwrap_or_default()) {
                continue;
            }
            let minutes = now.saturating_sub(self.watches.last_reading_at(&watch.id).unwrap_or(now)) / 60_000;
            let alert = Alert {
                id: format!("a{}", &pairing::random_session()[..12]),
                watch_id: watch.id.clone(),
                watch_name: watch.name.clone(),
                zone: watch.zone.clone(),
                origin_node: self.id().to_string(),
                origin_name: self.cfg.name.clone(),
                kind: "stale".into(),
                severity: "warning".into(),
                title: format!("{}: no readings", watch.name),
                detail: format!("Nothing for {minutes} min. The camera or sensor may have stopped, or the app was closed."),
                actions: vec!["Check the device watching it is on, open and pointed at the display.".into()],
                created_at: now,
                updated_at: now,
                acked_by: None,
                acked_at: None,
            };
            self.watches.upsert_alert(alert.clone());
            self.emit("alert", format!("{} ({})", alert.title, alert.severity));
            self.broadcast(&Op::Alert { alert });
        }
    }
}
