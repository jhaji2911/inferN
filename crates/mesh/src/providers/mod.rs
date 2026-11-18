//! Inference providers. A provider turns a request into text on this device.
//! Providers are blocking; the node calls them from `spawn_blocking`.

mod callback;
mod ollama;
mod opencode;

pub use callback::CallbackProvider;
pub use ollama::OllamaProvider;
pub use opencode::OpenCodeProvider;

use crate::protocol::{GenerateRequest, GenerateResponse, ProviderInfo};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// Not usable right now (not installed, backgrounded, model missing).
    Unavailable(String),
    /// Rate limited or in use; retry elsewhere.
    Busy(String),
    Failed(String),
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProviderError::Unavailable(m) => write!(f, "unavailable: {m}"),
            ProviderError::Busy(m) => write!(f, "busy: {m}"),
            ProviderError::Failed(m) => write!(f, "failed: {m}"),
        }
    }
}

pub trait Provider: Send + Sync {
    fn id(&self) -> &str;
    fn info(&self) -> ProviderInfo;
    fn generate(&self, req: &GenerateRequest) -> Result<GenerateResponse, ProviderError>;

    /// Providers that support it stream answer text as it is produced. Others
    /// return only their final response; route attempts are still reported live.
    fn generate_stream(&self, req: &GenerateRequest, on_delta: &mut dyn FnMut(&str)) -> Result<GenerateResponse, ProviderError> {
        let _ = on_delta;
        self.generate(req)
    }

    /// Load whatever the provider needs so the first request is fast. Blocking.
    fn warm(&self) {}
}
