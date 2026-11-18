use super::{Provider, ProviderError};
use crate::prompt;
use crate::protocol::{GenerateRequest, GenerateResponse, Locality, ProviderInfo};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// qwen3-style models can put a `</think>` pass in `message.content` even when
/// `think` is false. Everything before the marker is not an answer.
fn strip_hidden_thinking(text: &str) -> &str {
    [ "</think>", "</thinking>", "</analysis>" ]
        .iter()
        .filter_map(|marker| text.rfind(marker).map(|index| index + marker.len()))
        .max()
        .map(|index| &text[index..])
        .unwrap_or(text)
}

/// The model the cell asks for by default: the non-thinking Qwen3 4B build.
/// Plain `qwen3:4b` is the thinking-only build, which ignores `think: false`
/// and spends hundreds of tokens reasoning before every answer.
pub const DEFAULT_MODEL: &str = "qwen3:4b-instruct";

/// Lower is better for a direct answer: instruct builds first, thinking-only
/// builds last. With reasoning requested the order flips.
fn directness(model: &str) -> u8 {
    let name = model.to_ascii_lowercase();
    if name.contains("embed") {
        9
    } else if name.contains("instruct") {
        0
    } else if name.contains("thinking") || name.contains("reason") || name.starts_with("deepseek-r") {
        2
    } else {
        1
    }
}

/// A model served by a local Ollama daemon. Inference runs on this machine.
pub struct OllamaProvider {
    base: String,
    preferred_model: Option<String>,
}

impl OllamaProvider {
    pub fn new(base: impl Into<String>, preferred_model: Option<String>) -> Self {
        Self { base: base.into().trim_end_matches('/').to_string(), preferred_model }
    }

    pub fn from_env() -> Self {
        let base = std::env::var("AETHERION_OLLAMA_URL").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
        let model = std::env::var("AETHERION_OLLAMA_MODEL").ok().filter(|m| !m.trim().is_empty()).unwrap_or_else(|| DEFAULT_MODEL.into());
        Self::new(base, Some(model))
    }

    fn agent(timeout: Duration) -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(500))
            .timeout(timeout)
            .build()
    }

    fn installed_models(&self) -> Result<Vec<String>, String> {
        let resp = Self::agent(Duration::from_millis(900))
            .get(&format!("{}/api/tags", self.base))
            .call()
            .map_err(|e| format!("Ollama not reachable at {}: {e}", self.base))?;
        let body: Value = resp.into_json().map_err(|e| e.to_string())?;
        Ok(body["models"]
            .as_array()
            .map(|models| {
                models
                    .iter()
                    .filter_map(|m| m["name"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }

    fn pick_model(&self, requested: Option<&str>, installed: &[String], reasoning: bool) -> Option<String> {
        if let Some(want) = requested {
            return installed.iter().find(|m| m.as_str() == want).cloned();
        }
        if let Some(pref) = &self.preferred_model {
            if installed.contains(pref) && !(reasoning && directness(pref) == 0 && installed.iter().any(|m| directness(m) == 2)) {
                return Some(pref.clone());
            }
        }
        let rank = |model: &String| match (directness(model), reasoning) {
            (9, _) => 9,
            (level, false) => level,
            (level, true) => 2 - level,
        };
        installed.iter().filter(|m| rank(m) < 9).min_by_key(|m| rank(m)).cloned()
    }
}

impl Provider for OllamaProvider {
    fn id(&self) -> &str {
        "ollama"
    }

    fn info(&self) -> ProviderInfo {
        let (models, ready, detail) = match self.installed_models() {
            Ok(mut models) if !models.is_empty() => {
                // List the model that answers by default first.
                if let Some(default) = self.pick_model(None, &models, false) {
                    models.retain(|m| *m != default);
                    models.insert(0, default);
                }
                let detail = if directness(&models[0]) == 2 {
                    format!("{} always reasons before answering; run `ollama pull {DEFAULT_MODEL}` for fast answers", models[0])
                } else {
                    format!("{} model(s) installed", models.len())
                };
                (models, true, detail)
            }
            Ok(_) => (vec![], false, "Ollama is running but has no models; run `ollama pull <model>`".into()),
            Err(e) => (vec![], false, e),
        };
        ProviderInfo {
            id: "ollama".into(),
            kind: "ollama".into(),
            label: "Ollama (local model)".into(),
            models,
            locality: Locality::OnDevice,
            tier: 2,
            ready,
            detail,
            max_context_tokens: Some(8192),
            constraints: vec![],
            features: vec!["structured".into()],
        }
    }

    fn generate(&self, req: &GenerateRequest) -> Result<GenerateResponse, ProviderError> {
        self.generate_stream(req, &mut |_| {})
    }

    /// An empty generate request makes Ollama load the model and keep it.
    fn warm(&self) {
        let Some(model) = self.installed_models().ok().and_then(|installed| self.pick_model(None, &installed, false)) else {
            return;
        };
        let _ = Self::agent(Duration::from_secs(120))
            .post(&format!("{}/api/generate", self.base))
            .send_json(json!({ "model": model, "keep_alive": "30m", "options": { "num_ctx": 8192 } }));
    }

    fn generate_stream(&self, req: &GenerateRequest, on_delta: &mut dyn FnMut(&str)) -> Result<GenerateResponse, ProviderError> {
        let installed = self.installed_models().map_err(ProviderError::Unavailable)?;
        let model = self
            .pick_model(req.model.as_deref(), &installed, req.reasoning)
            .ok_or_else(|| ProviderError::Unavailable("requested model is not installed in Ollama".into()))?;
        let started = Instant::now();
        let mut body = json!({
            "model": model,
            "stream": true,
            // Off by default: qwen3/qwen3.5 hybrid reasoning otherwise spends
            // the answer budget on a long thinking pass. Opt in per request.
            "think": req.reasoning,
            // Keep the model in memory between questions.
            "keep_alive": "30m",
            "messages": [
                {"role": "system", "content": prompt::system(req)},
                {"role": "user", "content": prompt::user_message(req, Some(24_000))},
            ],
        });
        // Constrained decoding: the model can only emit JSON that fits the schema.
        if let Some(schema) = &req.format {
            body["format"] = schema.clone();
        }
        let mut options = json!({ "num_ctx": 8192 });
        if let Some(temperature) = req.temperature {
            options["temperature"] = json!(temperature);
        }
        if let Some(seed) = req.seed {
            options["seed"] = json!(seed);
        }
        if let Some(max) = req.max_output_tokens {
            // A reasoning pass consumes tokens before the answer. Without a
            // larger internal budget an explicit reasoning=true request would
            // spend everything on thinking and return an empty answer.
            let budget = if req.reasoning {
                max.saturating_mul(6).saturating_add(128)
            } else {
                // Leave room for the model's hidden `</think>` pass so a short
                // answer limit does not swallow the answer itself.
                max.max(768)
            };
            options["num_predict"] = json!(budget);
        }
        body["options"] = options;
        let resp = Self::agent(Duration::from_secs(180))
            .post(&format!("{}/api/chat", self.base))
            .send_json(body)
            .map_err(|e| ProviderError::Failed(format!("Ollama request failed: {e}")))?;
        let mut text = String::new();
        let mut thinking = String::new();
        let mut emitted = 0usize;
        let mut done = false;
        for line in std::io::BufRead::lines(std::io::BufReader::new(resp.into_reader())) {
            let line = line.map_err(|e| ProviderError::Failed(format!("Ollama stream failed: {e}")))?;
            if line.trim().is_empty() {
                continue;
            }
            let value: Value = serde_json::from_str(&line).map_err(|e| {
                ProviderError::Failed(format!("invalid Ollama stream response: {e}: {line}"))
            })?;
            if let Some(error) = value["error"].as_str() {
                if !error.is_empty() {
                    return Err(ProviderError::Failed(error.to_string()));
                }
            }
            if let Some(delta) = value["message"]["content"].as_str() {
                if !delta.is_empty() {
                    text.push_str(delta);
                    // With reasoning off, hold everything up to `</think>`;
                    // the client must only see the actual answer tokens.
                    let clean = if req.reasoning { delta } else { strip_hidden_thinking(&text) };
                    if clean.len() > emitted {
                        let fresh = &clean[emitted..];
                        emitted = clean.len();
                        on_delta(fresh);
                    }
                }
            }
            // Never put a long hidden reasoning pass into a direct answer.
            if let Some(delta) = value["message"]["thinking"].as_str() {
                thinking.push_str(delta);
            }
            if value["done"].as_bool() == Some(true) {
                done = true;
            }
        }
        if !done {
            return Err(ProviderError::Failed("Ollama ended its stream before completion".into()));
        }
        let mut answer = strip_hidden_thinking(&text).trim().to_string();
        if answer.is_empty() && !req.reasoning {
            // Compatibility with a model that ignores think=false and returns
            // its whole pass in `thinking`.
            answer = thinking.trim().to_string();
            if !answer.is_empty() {
                on_delta(&answer);
            }
        } else if !req.reasoning && answer.len() > emitted {
            on_delta(&answer[emitted..]);
        }
        if answer.is_empty() {
            return Err(ProviderError::Failed("Ollama returned no text; the token budget may be too small".into()));
        }
        let text = answer;
        Ok(GenerateResponse {
            text,
            provider_id: "ollama".into(),
            model,
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_answers_avoid_thinking_only_models() {
        let ollama = OllamaProvider::new("http://127.0.0.1:1", Some(DEFAULT_MODEL.into()));
        let installed: Vec<String> = ["qwen3:4b-thinking", "nomic-embed-text", "gemma3:4b", "qwen3:4b-instruct"].map(String::from).to_vec();
        assert_eq!(ollama.pick_model(None, &installed, false).as_deref(), Some("qwen3:4b-instruct"));
        assert_eq!(ollama.pick_model(None, &installed, true).as_deref(), Some("qwen3:4b-thinking"));
        assert_eq!(ollama.pick_model(Some("gemma3:4b"), &installed, false).as_deref(), Some("gemma3:4b"));
        // Without the preferred model, never fall back to an embedding model.
        let fallback: Vec<String> = ["nomic-embed-text", "qwen3:4b-thinking", "llama3.2"].map(String::from).to_vec();
        assert_eq!(ollama.pick_model(None, &fallback, false).as_deref(), Some("llama3.2"));
    }

    #[test]
    fn hides_the_qwen3_thinking_pass() {
        let raw = "We are given a question...\n</think>\nInspect the compressor and door seals.";
        assert_eq!(strip_hidden_thinking(raw), "\nInspect the compressor and door seals.");
        assert_eq!(strip_hidden_thinking("Just an answer."), "Just an answer.");
    }
}
