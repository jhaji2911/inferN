//! Bridges AICore / Gemini Nano into the mesh as an on-device provider.

use aetherion_device::DevicePlugin;
use aetherion_mesh::{
    protocol::{GenerateRequest, GenerateResponse, Locality, ProviderInfo},
    CallbackProvider, ProviderError,
};
use tauri::Runtime;

const MODEL: &str = "gemini-nano";

/// What this device's Gemini Nano says about itself, fetched once it is ready.
#[derive(Clone, Default)]
pub struct Limits {
    pub token_limit: Option<u32>,
    pub base_model: Option<String>,
}

static LIMITS: std::sync::Mutex<Option<Limits>> = std::sync::Mutex::new(None);

pub fn limits() -> Limits {
    LIMITS.lock().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or_default()
}

/// Ask the device for its limits (blocking). Safe to call repeatedly.
pub fn learn_limits<R: Runtime>(device: &DevicePlugin<R>) {
    if let Ok(report) = device.capabilities() {
        let token_limit = report.get("tokenLimit").and_then(|v| v.as_u64()).map(|v| v as u32);
        let base_model = report.get("baseModel").and_then(|v| v.as_str()).map(str::to_string);
        *LIMITS.lock().unwrap_or_else(|p| p.into_inner()) = Some(Limits { token_limit, base_model });
    }
}

/// Characters the bridge may send: about three per token, which is safe for
/// mixed English and numbers. Unknown limits fall back to a small budget.
fn char_budget() -> usize {
    limits().token_limit.map_or(3_800, |tokens| (tokens as usize * 3).max(1_500))
}

pub fn provider<R: Runtime>(device: DevicePlugin<R>) -> CallbackProvider {
    let status = device.clone();
    let generate = device.clone();
    CallbackProvider::new(
        "aicore",
        move || {
            let ready = status.status().map(|s| s == "available").unwrap_or(false);
            let learned = limits();
            ProviderInfo {
                id: "aicore".into(),
                kind: "aicore".into(),
                label: "AICore (Gemini Nano)".into(),
                models: vec![learned.base_model.clone().unwrap_or_else(|| MODEL.into())],
                locality: Locality::OnDevice,
                tier: 1,
                ready,
                detail: status.status().unwrap_or_else(|e| format!("unavailable: {e}")),
                // The device's own token limit when it has told us; otherwise a
                // small safe figure. Longer prompts are refused, never cut.
                max_context_tokens: Some(learned.token_limit.unwrap_or(950)),
                constraints: vec!["foreground only".into(), "per-app quota".into()],
                // No constrained decoding; the node's capability check decides
                // whether it can be trusted with a JSON schema.
                features: vec![],
            }
        },
        move |req: &GenerateRequest| {
            let prompt = aetherion_mesh::prompt::single_message(req, Some(char_budget()));
            generate
                .generate(&prompt)
                .map(|text| GenerateResponse {
                    text,
                    provider_id: "aicore".into(),
                    model: MODEL.into(),
                    latency_ms: 0,
                })
                .map_err(ProviderError::Unavailable)
        },
    )
}
