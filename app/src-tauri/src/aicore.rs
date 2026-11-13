//! Bridges AICore / Gemini Nano into the mesh as an on-device provider.

use aetherion_device::DevicePlugin;
use aetherion_mesh::{
    protocol::{GenerateRequest, GenerateResponse, Locality, ProviderInfo},
    CallbackProvider, ProviderError,
};
use tauri::Runtime;

const MODEL: &str = "gemini-nano";

pub fn provider<R: Runtime>(device: DevicePlugin<R>) -> CallbackProvider {
    let status = device.clone();
    let generate = device.clone();
    CallbackProvider::new(
        "aicore",
        move || {
            let ready = status.status().map(|s| s == "available").unwrap_or(false);
            ProviderInfo {
                id: "aicore".into(),
                kind: "aicore".into(),
                label: "AICore (Gemini Nano)".into(),
                models: vec![MODEL.into()],
                locality: Locality::OnDevice,
                tier: 1,
                ready,
                detail: status.status().unwrap_or_else(|e| format!("unavailable: {e}")),
                max_context_tokens: Some(4000),
                constraints: vec!["foreground only".into(), "per-app quota".into()],
            }
        },
        move |req: &GenerateRequest| {
            let prompt = aetherion_mesh::prompt::single_message(req, Some(3800));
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
