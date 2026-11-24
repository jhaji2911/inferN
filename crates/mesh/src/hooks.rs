//! Webhooks: tell other tools what happened here. A hook is a URL and the
//! events it wants; n8n, Node-RED, Home Assistant or Zapier take it from there.
//!
//! Every event is signed (HMAC-SHA256 over "<timestamp>.<body>" with the hook's
//! secret) so the receiver can tell it came from this device. Deliveries wait
//! in a saved outbox and are retried with backoff until the receiver answers
//! 2xx, so a tool that is down for an hour still gets everything.

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// Events a hook can ask for, with what each means.
pub const EVENTS: &[(&str, &str)] = &[
    ("alert.raised", "An alert started"),
    ("alert.unacknowledged", "Nobody has answered an alert in time"),
    ("alert.acknowledged", "Someone answered an alert"),
    ("reading.recorded", "A watch got a new reading"),
    ("source.added", "A document or note was added to the library"),
    ("source.removed", "A document or note was removed"),
    ("limits.found", "Limits were found in a document"),
];

/// Wait before each retry; after the last one the delivery is given up.
const BACKOFF_S: &[u64] = &[10, 30, 120, 600, 1800, 3600, 3 * 3600];
const LOG_SIZE: usize = 200;
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
/// Shown instead of a stored secret.
pub const MASK: &str = "••••••";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Hook {
    pub id: String,
    pub name: String,
    pub url: String,
    pub events: Vec<String>,
    /// Signs every delivery. Shown once, when the hook is created.
    pub secret: String,
    pub enabled: bool,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    /// One of EVENTS, or `hook.test`.
    pub kind: String,
    pub at: u64,
    /// The device it happened on.
    pub device: String,
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delivery {
    pub id: String,
    pub hook_id: String,
    pub hook_name: String,
    pub event: String,
    pub event_id: String,
    pub at: u64,
    /// delivered, retrying or failed.
    pub status: String,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pending {
    pub delivery_id: String,
    pub hook_id: String,
    pub event: Event,
    pub attempts: u32,
    pub next_at: u64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    hooks: Vec<Hook>,
    outbox: Vec<Pending>,
    log: VecDeque<Delivery>,
}

pub struct HookStore {
    path: PathBuf,
    state: Mutex<State>,
}

pub fn random_hex(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

/// The signature header value: `t=<unix seconds>,v1=<hex hmac>`.
pub fn sign(secret: &str, timestamp: u64, body: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac accepts any key length");
    mac.update(format!("{timestamp}.{body}").as_bytes());
    format!("t={timestamp},v1={}", hex::encode(mac.finalize().into_bytes()))
}

/// Check a signature header, as a receiver would.
pub fn verify(secret: &str, header: &str, body: &str) -> bool {
    let mut t = None;
    let mut v1 = None;
    for part in header.split(',') {
        match part.split_once('=') {
            Some(("t", value)) => t = value.parse::<u64>().ok(),
            Some(("v1", value)) => v1 = Some(value),
            _ => {}
        }
    }
    let (Some(t), Some(v1)) = (t, v1) else { return false };
    let Ok(given) = hex::decode(v1) else { return false };
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac accepts any key length");
    mac.update(format!("{t}.{body}").as_bytes());
    mac.verify_slice(&given).is_ok()
}

/// POST one event to a URL. Ok with the status code when it answered 2xx.
pub fn send(url: &str, secret: &str, event: &Event, now_s: u64) -> Result<u16, (Option<u16>, String)> {
    let body = serde_json::to_string(event).map_err(|e| (None, e.to_string()))?;
    let agent = ureq::AgentBuilder::new().timeout(SEND_TIMEOUT).redirects(0).build();
    let result = agent
        .post(url)
        .set("Content-Type", "application/json")
        .set("User-Agent", "inferN-webhooks/1")
        .set("X-InferN-Event", &event.kind)
        .set("X-InferN-Delivery", &event.id)
        .set("X-InferN-Signature", &sign(secret, now_s, &body))
        .send_string(&body);
    match result {
        Ok(response) => Ok(response.status()),
        Err(ureq::Error::Status(code, _)) => Err((Some(code), format!("answered {code}"))),
        Err(e) => Err((None, e.to_string())),
    }
}

fn valid_url(url: &str) -> Result<(), String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).ok_or("The address must start with http:// or https://.")?;
    if rest.is_empty() || rest.starts_with('/') {
        return Err("The address needs a host.".into());
    }
    Ok(())
}

impl HookStore {
    pub fn open(path: PathBuf) -> Self {
        let state = std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Self { path, state: Mutex::new(state) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn save(&self, state: &State) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(state) {
            let tmp = self.path.with_extension("json.tmp");
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    /// Hooks with their secrets masked.
    pub fn list(&self) -> Vec<Hook> {
        self.lock().hooks.iter().map(|h| Hook { secret: MASK.into(), ..h.clone() }).collect()
    }

    pub fn get(&self, id: &str) -> Option<Hook> {
        self.lock().hooks.iter().find(|h| h.id == id).cloned()
    }

    /// Create or update a hook. A new hook comes back with its secret, the
    /// only time it is shown; an update keeps the stored secret.
    pub fn put(&self, mut hook: Hook, now: u64) -> Result<Hook, String> {
        hook.name = hook.name.trim().to_string();
        hook.url = hook.url.trim().to_string();
        if hook.name.is_empty() || hook.name.len() > 80 {
            return Err("Give the webhook a name of up to 80 characters.".into());
        }
        valid_url(&hook.url)?;
        hook.events.retain(|e| EVENTS.iter().any(|(k, _)| k == e));
        hook.events.dedup();
        if hook.events.is_empty() {
            return Err("Choose at least one event to send.".into());
        }
        let mut state = self.lock();
        let shown = match state.hooks.iter_mut().find(|h| !hook.id.is_empty() && h.id == hook.id) {
            Some(existing) => {
                hook.secret = existing.secret.clone();
                hook.created_at = existing.created_at;
                *existing = hook.clone();
                Hook { secret: MASK.into(), ..hook }
            }
            None => {
                hook.id = format!("h{}", random_hex(5));
                hook.secret = random_hex(24);
                hook.created_at = now;
                state.hooks.push(hook.clone());
                hook
            }
        };
        self.save(&state);
        Ok(shown)
    }

    pub fn remove(&self, id: &str) -> bool {
        let mut state = self.lock();
        let before = state.hooks.len();
        state.hooks.retain(|h| h.id != id);
        state.outbox.retain(|p| p.hook_id != id);
        let removed = state.hooks.len() != before;
        self.save(&state);
        removed
    }

    /// Queue an event for every enabled hook that wants it. Returns how many.
    pub fn enqueue(&self, event: &Event, now: u64) -> usize {
        let mut state = self.lock();
        let targets: Vec<(String, String)> = state
            .hooks
            .iter()
            .filter(|h| h.enabled && h.events.iter().any(|e| *e == event.kind))
            .map(|h| (h.id.clone(), h.name.clone()))
            .collect();
        for (hook_id, hook_name) in &targets {
            let delivery_id = format!("d{}", random_hex(6));
            state.outbox.push(Pending { delivery_id: delivery_id.clone(), hook_id: hook_id.clone(), event: event.clone(), attempts: 0, next_at: now });
            push_log(&mut state, Delivery {
                id: delivery_id, hook_id: hook_id.clone(), hook_name: hook_name.clone(), event: event.kind.clone(),
                event_id: event.id.clone(), at: now, status: "retrying".into(), attempts: 0, code: None, error: None,
            });
        }
        if !targets.is_empty() {
            self.save(&state);
        }
        targets.len()
    }

    /// Take the deliveries that are due now, with each hook's URL and secret.
    /// They leave the outbox until `finish` puts a failed one back.
    pub fn take_due(&self, now: u64) -> Vec<(Pending, Hook)> {
        let mut state = self.lock();
        let (due, later): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut state.outbox).into_iter().partition(|p| p.next_at <= now);
        state.outbox = later;
        let hooks = state.hooks.clone();
        due.into_iter().filter_map(|p| hooks.iter().find(|h| h.id == p.hook_id).cloned().map(|h| (p, h))).collect()
    }

    /// Record the outcome of one attempt; a failure is retried later or given up.
    pub fn finish(&self, mut pending: Pending, result: Result<u16, (Option<u16>, String)>, now: u64) {
        let mut state = self.lock();
        pending.attempts += 1;
        let (status, code, error) = match &result {
            Ok(code) => ("delivered", Some(*code), None),
            Err((code, error)) => match BACKOFF_S.get(pending.attempts as usize - 1) {
                Some(wait) if state.hooks.iter().any(|h| h.id == pending.hook_id) => {
                    pending.next_at = now + wait * 1000;
                    ("retrying", *code, Some(error.clone()))
                }
                _ => ("failed", *code, Some(error.clone())),
            },
        };
        if let Some(entry) = state.log.iter_mut().find(|d| d.id == pending.delivery_id) {
            entry.status = status.into();
            entry.attempts = pending.attempts;
            entry.code = code;
            entry.error = error;
            entry.at = now;
        }
        if status == "retrying" {
            state.outbox.push(pending);
        }
        self.save(&state);
    }

    /// Log a one-off test delivery.
    pub fn log_test(&self, hook: &Hook, event: &Event, result: &Result<u16, (Option<u16>, String)>, now: u64) -> Delivery {
        let mut state = self.lock();
        let delivery = Delivery {
            id: format!("d{}", random_hex(6)), hook_id: hook.id.clone(), hook_name: hook.name.clone(), event: event.kind.clone(),
            event_id: event.id.clone(), at: now, status: if result.is_ok() { "delivered" } else { "failed" }.into(), attempts: 1,
            code: match result { Ok(c) => Some(*c), Err((c, _)) => *c },
            error: result.as_ref().err().map(|(_, e)| e.clone()),
        };
        push_log(&mut state, delivery.clone());
        self.save(&state);
        delivery
    }

    /// Recent deliveries, newest first.
    pub fn deliveries(&self) -> Vec<Delivery> {
        self.lock().log.iter().rev().cloned().collect()
    }

    /// Send everything that is due now. Blocking; safe to call from several
    /// threads, since a delivery leaves the outbox while it is being sent.
    pub fn deliver_due(&self, now: u64) {
        for (pending, hook) in self.take_due(now) {
            let result = send(&hook.url, &hook.secret, &pending.event, now / 1000);
            self.finish(pending, result, now);
        }
    }

    pub fn waiting(&self) -> usize {
        self.lock().outbox.len()
    }
}

fn push_log(state: &mut State, delivery: Delivery) {
    state.log.push_back(delivery);
    while state.log.len() > LOG_SIZE {
        state.log.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> HookStore {
        let dir = std::env::temp_dir().join(format!("hooks-{}-{}", std::process::id(), random_hex(4)));
        HookStore::open(dir.join("hooks.json"))
    }

    fn hook(events: &[&str]) -> Hook {
        Hook { name: "n8n".into(), url: "http://127.0.0.1:5678/webhook/x".into(), events: events.iter().map(|e| e.to_string()).collect(), enabled: true, ..Hook::default() }
    }

    fn event(kind: &str) -> Event {
        Event { id: "e1".into(), kind: kind.into(), at: 1, device: "desk".into(), data: serde_json::json!({}) }
    }

    #[test]
    fn a_signature_verifies_and_a_changed_body_does_not() {
        let header = sign("s3cret", 1700000000, r#"{"a":1}"#);
        assert!(verify("s3cret", &header, r#"{"a":1}"#));
        assert!(!verify("s3cret", &header, r#"{"a":2}"#));
        assert!(!verify("other", &header, r#"{"a":1}"#));
    }

    #[test]
    fn the_secret_is_shown_once_and_kept_on_update() {
        let s = store();
        let made = s.put(hook(&["alert.raised"]), 1).unwrap();
        assert_eq!(made.secret.len(), 48);
        assert_eq!(s.list()[0].secret, MASK);
        let updated = s.put(Hook { id: made.id.clone(), secret: MASK.into(), name: "renamed".into(), ..hook(&["alert.raised"]) }, 2).unwrap();
        assert_eq!(updated.secret, MASK);
        assert_eq!(s.get(&made.id).unwrap().secret, made.secret);
        assert!(s.put(hook(&[]), 3).is_err());
        assert!(s.put(Hook { url: "ftp://x".into(), ..hook(&["alert.raised"]) }, 3).is_err());
    }

    #[test]
    fn only_hooks_that_want_an_event_get_it_and_failures_back_off() {
        let s = store();
        s.put(hook(&["alert.raised"]), 1).unwrap();
        s.put(hook(&["reading.recorded"]), 1).unwrap();
        assert_eq!(s.enqueue(&event("alert.raised"), 1000), 1);
        let due = s.take_due(1000);
        assert_eq!(due.len(), 1);
        let (pending, _) = due.into_iter().next().unwrap();
        s.finish(pending, Err((Some(503), "answered 503".into())), 1000);
        assert!(s.take_due(5000).is_empty(), "not due again until the backoff passes");
        let (pending, _) = s.take_due(1000 + 10_000).into_iter().next().unwrap();
        assert_eq!(pending.attempts, 1);
        s.finish(pending, Ok(200), 12_000);
        assert_eq!(s.deliveries()[0].status, "delivered");
        assert_eq!(s.waiting(), 0);
    }

    #[test]
    fn a_delivery_is_given_up_after_the_last_retry() {
        let s = store();
        s.put(hook(&["alert.raised"]), 1).unwrap();
        s.enqueue(&event("alert.raised"), 0);
        let mut now = 0;
        for _ in 0..=BACKOFF_S.len() {
            let (pending, _) = s.take_due(now).into_iter().next().expect("due");
            s.finish(pending, Err((None, "refused".into())), now);
            now += 4 * 3600 * 1000;
        }
        assert_eq!(s.deliveries()[0].status, "failed");
        assert_eq!(s.waiting(), 0);
    }
}
