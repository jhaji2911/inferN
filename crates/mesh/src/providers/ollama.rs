use super::{Provider, ProviderError};
use crate::prompt;
use crate::protocol::{GenerateRequest, GenerateResponse, Locality, ProviderInfo};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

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
        let model = std::env::var("AETHERION_OLLAMA_MODEL").ok().unwrap_or_else(|| "qwen3:4b".into());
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

    fn pick_model(&self, requested: Option<&str>, installed: &[String]) -> Option<String> {
        if let Some(want) = requested {
            return installed.iter().find(|m| m.as_str() == want).cloned();
        }
        if let Some(pref) = &self.preferred_model {
            if installed.contains(pref) {
                return Some(pref.clone());
            }
        }
        installed.first().cloned()
    }
}

impl Provider for OllamaProvider {
    fn id(&self) -> &str {
        "ollama"
    }

    fn info(&self) -> ProviderInfo {
        let (models, ready, detail) = match self.installed_models() {
            Ok(models) if !models.is_empty() => {
                let detail = format!("{} model(s) installed", models.len());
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
        }
    }

    fn generate(&self, req: &GenerateRequest) -> Result<GenerateResponse, ProviderError> {
        let installed = self.installed_models().map_err(ProviderError::Unavailable)?;
        let model = self
            .pick_model(req.model.as_deref(), &installed)
            .ok_or_else(|| ProviderError::Unavailable("requested model is not installed in Ollama".into()))?;
        let started = Instant::now();
        let mut body = json!({
            "model": model,
            "stream": false,
            // qwen3 and other hybrid-reasoning models otherwise spend the whole
            // token budget in `thinking` and return an empty `content`.
            "think": false,
            "messages": [
                {"role": "system", "content": prompt::SYSTEM},
                {"role": "user", "content": prompt::user_message(req, Some(24_000))},
            ],
        });
        if let Some(max) = req.max_output_tokens {
            body["options"] = json!({ "num_predict": max });
        }
        let resp = Self::agent(Duration::from_secs(180))
            .post(&format!("{}/api/chat", self.base))
            .send_json(body)
            .map_err(|e| ProviderError::Failed(format!("Ollama request failed: {e}")))?;
        let value: Value = resp.into_json().map_err(|e| ProviderError::Failed(e.to_string()))?;
        let message = &value["message"];
        let content = message["content"].as_str().unwrap_or("").trim();
        // Models that cannot disable thinking put everything in `thinking`.
        let thinking = message["thinking"].as_str().unwrap_or("").trim();
        let text = if content.is_empty() { thinking } else { content }.to_string();
        if text.is_empty() {
            return Err(ProviderError::Failed("Ollama returned no text".into()));
        }
        Ok(GenerateResponse {
            text,
            provider_id: "ollama".into(),
            model,
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }
}
