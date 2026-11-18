//! Photo understanding with a local vision model served by Ollama.
//!
//! This is separate from text recognition: OCR reads the words in an image,
//! a vision model says what the picture shows (equipment, a gauge, damage, a
//! leak). A device with no vision model sends the photo to a paired one.

use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

type Hook = Arc<dyn Fn(&[u8], &str) -> Result<String, String> + Send + Sync>;
static EXTERNAL: Mutex<Option<(String, Hook)>> = Mutex::new(None);

/// Let the host app provide photo understanding, for example the phone's own
/// on-device model once it has passed its self-test.
pub fn set_external(label: &str, describe: impl Fn(&[u8], &str) -> Result<String, String> + Send + Sync + 'static) {
    *EXTERNAL.lock().unwrap_or_else(|p| p.into_inner()) = Some((label.to_string(), Arc::new(describe)));
}

const PREFERRED: &[&str] = &["qwen3-vl", "gemma3", "llama3.2-vision", "minicpm-v", "granite3.2-vision", "llava", "moondream"];

pub const DEFAULT_PROMPT: &str = "Describe this photo for an operations log. Say what equipment or scene is shown, any readings, labels or text you can read, and any visible damage, leaks, frost, wear or safety hazards. Be factual and brief. Do not guess at anything you cannot see.";

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_millis(500)).timeout(timeout).build()
}

fn base_url() -> String {
    std::env::var("AETHERION_OLLAMA_URL").unwrap_or_else(|_| "http://127.0.0.1:11434".into()).trim_end_matches('/').to_string()
}

fn can_see(base: &str, model: &str) -> bool {
    agent(Duration::from_millis(1500))
        .post(&format!("{base}/api/show"))
        .send_json(json!({ "model": model }))
        .ok()
        .and_then(|reply| reply.into_json::<Value>().ok())
        .and_then(|info| info["capabilities"].as_array().map(|caps| caps.iter().any(|c| c == "vision")))
        .unwrap_or(false)
}

fn detect() -> Option<(String, String)> {
    let base = base_url();
    let tags: Value = agent(Duration::from_millis(1200)).get(&format!("{base}/api/tags")).call().ok()?.into_json().ok()?;
    let installed: Vec<String> = tags["models"].as_array()?.iter().filter_map(|m| m["name"].as_str().map(str::to_string)).collect();
    let wanted = std::env::var("AETHERION_VISION_MODEL").ok().filter(|m| !m.trim().is_empty());
    let mut candidates: Vec<&String> = match &wanted {
        Some(name) => installed.iter().filter(|m| *m == name).collect(),
        None => installed.iter().filter(|m| !m.contains("ocr") && !m.contains("embed")).collect(),
    };
    // Known vision families first, in order of preference.
    candidates.sort_by_key(|m| PREFERRED.iter().position(|family| m.starts_with(family)).unwrap_or(usize::MAX));
    candidates.into_iter().find(|model| can_see(&base, model)).map(|model| (base, model.clone()))
}

static CACHE: Mutex<Option<(Instant, Option<(String, String)>)>> = Mutex::new(None);

fn detected() -> Option<(String, String)> {
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((at, found)) = cache.as_ref() {
        // "None" is rechecked sooner: Ollama may still be starting.
        let ttl = if found.is_some() { 60 } else { 8 };
        if at.elapsed() < Duration::from_secs(ttl) {
            return found.clone();
        }
    }
    let found = detect();
    *cache = Some((Instant::now(), found.clone()));
    found
}

/// The vision model this node can run: the host app's own, or one already
/// installed in Ollama. Nothing is ever downloaded for it.
pub fn engine() -> Option<String> {
    if let Some((label, _)) = EXTERNAL.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        return Some(label.clone());
    }
    detected().map(|(_, model)| model)
}

/// Describe a photo with this node's vision model. Blocking.
pub fn describe(bytes: &[u8], prompt: Option<&str>) -> Result<String, String> {
    let hook = EXTERNAL.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|(_, hook)| hook.clone());
    if let Some(hook) = hook {
        return hook(bytes, prompt.unwrap_or(DEFAULT_PROMPT));
    }
    let (base, model) = detected().ok_or("no vision model on this device")?;
    let reply: Value = agent(Duration::from_secs(150))
        .post(&format!("{base}/api/chat"))
        .send_json(json!({
            "model": model,
            "stream": false,
            "think": false,
            "keep_alive": "10m",
            "messages": [{ "role": "user", "content": prompt.unwrap_or(DEFAULT_PROMPT), "images": [crate::util::b64(bytes)] }],
            "options": { "temperature": 0, "seed": 42, "num_predict": 400, "num_ctx": 4096 },
        }))
        .map_err(|e| format!("vision model request failed: {e}"))?
        .into_json()
        .map_err(|e| e.to_string())?;
    let text = crate::ingest::tidy(reply["message"]["content"].as_str().unwrap_or_default());
    if text.is_empty() { Err("the vision model returned nothing".into()) } else { Ok(text) }
}
