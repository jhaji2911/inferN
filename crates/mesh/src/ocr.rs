//! Local text recognition for images and scanned PDFs.
//!
//! Engines, in order of preference:
//! 1. `aetherion-ocr`, a small helper over the macOS Vision framework
//!    (`tools/ocr/ocr.swift`). Handles images and scanned PDFs, offline.
//! 2. An Ollama vision model (`AETHERION_OCR_MODEL`, default `glm-ocr`),
//!    for images on any platform.
//!
//! 3. An engine registered by the host app (`set_external`), such as the
//!    on-device ML Kit recogniser on Android. It reads images only.
//!
//! A node with no engine can still read scans: it asks a paired device that
//! advertises one (see `Node::ocr_via_peer`).

use crate::util::unb64;
use serde_json::json;
use std::{
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const RUN_TIMEOUT: Duration = Duration::from_secs(180);
const OLLAMA_IMAGES: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Engine {
    /// Path of the Vision helper.
    Vision(PathBuf),
    /// Ollama base URL and model name.
    Ollama(String, String),
    /// Registered by the host app; the label names it.
    External(String),
}

impl Engine {
    pub fn label(&self) -> String {
        match self {
            Engine::Vision(_) => "Apple Vision".into(),
            Engine::Ollama(_, model) => format!("Ollama {model}"),
            Engine::External(label) => label.clone(),
        }
    }
}

type Hook = Arc<dyn Fn(&str, &[u8]) -> Result<String, String> + Send + Sync>;
static EXTERNAL: Mutex<Option<(String, Hook)>> = Mutex::new(None);

/// Let the host app provide recognition, for example from the phone's own
/// text recogniser. It takes precedence over the other engines.
pub fn set_external(label: &str, recognise: impl Fn(&str, &[u8]) -> Result<String, String> + Send + Sync + 'static) {
    *EXTERNAL.lock().unwrap_or_else(|p| p.into_inner()) = Some((label.to_string(), Arc::new(recognise)));
}

fn helper_path() -> Option<PathBuf> {
    let name = "aetherion-ocr";
    let mut candidates: Vec<PathBuf> = std::env::var_os("AETHERION_OCR_BIN").map(PathBuf::from).into_iter().collect();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(name));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("target").join(name));
        candidates.push(cwd.join("tools/ocr").join(name));
    }
    candidates.extend(std::env::var_os("PATH").into_iter().flat_map(|paths| std::env::split_paths(&paths).map(|dir| dir.join(name)).collect::<Vec<_>>()));
    candidates.into_iter().find(|path| path.is_file())
}

fn ollama_engine() -> Option<Engine> {
    let base = std::env::var("AETHERION_OLLAMA_URL").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    let model = std::env::var("AETHERION_OCR_MODEL").unwrap_or_else(|_| "glm-ocr".into());
    if model.trim().is_empty() {
        return None;
    }
    let tags: serde_json::Value = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_millis(400))
        .timeout(Duration::from_millis(900))
        .build()
        .get(&format!("{}/api/tags", base.trim_end_matches('/')))
        .call()
        .ok()?
        .into_json()
        .ok()?;
    let installed = tags["models"].as_array()?.iter().filter_map(|m| m["name"].as_str()).any(|name| name == model || name.split(':').next() == Some(model.as_str()));
    installed.then(|| Engine::Ollama(base.trim_end_matches('/').to_string(), model))
}

static CACHE: Mutex<Option<(Instant, Option<Engine>)>> = Mutex::new(None);

/// The engine this node can run now. Cached for 30 s: peers ask on every
/// capability refresh and checking Ollama is a network round trip.
pub fn engine() -> Option<Engine> {
    if let Some((label, _)) = EXTERNAL.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        return Some(Engine::External(label.clone()));
    }
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((at, found)) = cache.as_ref() {
        // "None" is rechecked sooner: Ollama may still be starting.
        let ttl = if found.is_some() { 30 } else { 8 };
        if at.elapsed() < Duration::from_secs(ttl) {
            return found.clone();
        }
    }
    let found = helper_path().map(Engine::Vision).or_else(ollama_engine);
    *cache = Some((Instant::now(), found.clone()));
    found
}

fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).filter(|ext| ext.len() <= 5).unwrap_or_else(|| "bin".into())
}

fn run_helper(helper: &PathBuf, name: &str, bytes: &[u8]) -> Result<String, String> {
    let path = std::env::temp_dir().join(format!("aetherion-ocr-{}.{}", crate::pairing::random_session(), extension(name)));
    std::fs::write(&path, bytes).map_err(|e| format!("could not stage the file for OCR: {e}"))?;
    let result = (|| {
        let mut child = Command::new(helper)
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start the OCR helper: {e}"))?;
        let drain = |stream: Option<Box<dyn Read + Send>>| {
            let buffer = Arc::new(Mutex::new(Vec::new()));
            let sink = buffer.clone();
            if let Some(mut stream) = stream {
                std::thread::spawn(move || {
                    let mut chunk = [0u8; 8192];
                    while let Ok(n) = stream.read(&mut chunk) {
                        if n == 0 {
                            break;
                        }
                        sink.lock().unwrap_or_else(|p| p.into_inner()).extend_from_slice(&chunk[..n]);
                    }
                });
            }
            buffer
        };
        let out = drain(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
        let err = drain(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() > RUN_TIMEOUT => {
                    let _ = child.kill();
                    return Err("text recognition timed out".to_string());
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(40)),
                Err(e) => return Err(format!("OCR helper failed: {e}")),
            }
        };
        // Give the reader threads a moment to flush the last bytes.
        std::thread::sleep(Duration::from_millis(30));
        let text = String::from_utf8_lossy(&out.lock().unwrap_or_else(|p| p.into_inner())).into_owned();
        if !status.success() {
            let detail = String::from_utf8_lossy(&err.lock().unwrap_or_else(|p| p.into_inner())).trim().to_string();
            return Err(format!("text recognition failed: {}", if detail.is_empty() { "unreadable file".into() } else { detail }));
        }
        Ok(text)
    })();
    let _ = std::fs::remove_file(&path);
    result
}

fn run_ollama(base: &str, model: &str, name: &str, bytes: &[u8]) -> Result<String, String> {
    if !OLLAMA_IMAGES.contains(&extension(name).as_str()) {
        return Err("this OCR model reads PNG, JPEG, WebP, GIF and BMP images only".into());
    }
    let body = json!({
        "model": model,
        "stream": false,
        "keep_alive": "5m",
        "messages": [{ "role": "user", "content": "Text Recognition:", "images": [crate::util::b64(bytes)] }],
        "options": { "temperature": 0, "num_predict": 4096 },
    });
    let reply: serde_json::Value = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout(RUN_TIMEOUT)
        .build()
        .post(&format!("{base}/api/chat"))
        .send_json(body)
        .map_err(|e| format!("OCR model request failed: {e}"))?
        .into_json()
        .map_err(|e| e.to_string())?;
    Ok(reply["message"]["content"].as_str().unwrap_or_default().to_string())
}

/// Recognise text with this node's own engine. Blocking.
pub fn recognize(name: &str, bytes: &[u8]) -> Result<String, String> {
    let engine = engine().ok_or("no OCR engine on this device")?;
    let text = match &engine {
        Engine::Vision(helper) => run_helper(helper, name, bytes)?,
        Engine::Ollama(base, model) => run_ollama(base, model, name, bytes)?,
        Engine::External(_) => {
            let hook = EXTERNAL.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|(_, hook)| hook.clone());
            hook.ok_or("no OCR engine on this device")?(name, bytes)?
        }
    };
    Ok(crate::ingest::tidy(&text))
}

/// Decode the payload of an `Op::Ocr` request.
pub fn decode(data: &str) -> Result<Vec<u8>, String> {
    unb64(data)
}
