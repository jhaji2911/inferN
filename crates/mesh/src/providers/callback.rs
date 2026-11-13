use super::{Provider, ProviderError};
use crate::protocol::{GenerateRequest, GenerateResponse, ProviderInfo};

type InfoFn = Box<dyn Fn() -> ProviderInfo + Send + Sync>;
type GenerateFn = Box<dyn Fn(&GenerateRequest) -> Result<GenerateResponse, ProviderError> + Send + Sync>;

/// Bridges a platform capability into the mesh. The Android app uses it to
/// expose AICore (Gemini Nano) through the Tauri plugin; tests use it to
/// supply deterministic providers.
pub struct CallbackProvider {
    id: String,
    info: InfoFn,
    generate: GenerateFn,
}

impl CallbackProvider {
    pub fn new(
        id: impl Into<String>,
        info: impl Fn() -> ProviderInfo + Send + Sync + 'static,
        generate: impl Fn(&GenerateRequest) -> Result<GenerateResponse, ProviderError> + Send + Sync + 'static,
    ) -> Self {
        Self { id: id.into(), info: Box::new(info), generate: Box::new(generate) }
    }
}

impl Provider for CallbackProvider {
    fn id(&self) -> &str {
        &self.id
    }
    fn info(&self) -> ProviderInfo {
        (self.info)()
    }
    fn generate(&self, req: &GenerateRequest) -> Result<GenerateResponse, ProviderError> {
        (self.generate)(req)
    }
}
