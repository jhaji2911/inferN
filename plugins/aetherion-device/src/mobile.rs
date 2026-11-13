use tauri::{plugin::PluginHandle, Runtime};

pub fn status<R: Runtime>(handle: &PluginHandle<R>) -> Result<String, String> {
    let value: serde_json::Value = handle
        .run_mobile_plugin("status", ())
        .map_err(|e| e.to_string())?;
    if let Some(text) = value.get("error").and_then(|e| e.as_str()) {
        return Ok(format!("unavailable: {text}"));
    }
    if value.get("available").and_then(|a| a.as_bool()).unwrap_or(false) {
        return Ok("available".into());
    }
    if let Some(detail) = value.get("detail").and_then(|d| d.as_str()) {
        return Ok(format!("unavailable: {detail}"));
    }
    Ok("unavailable".into())
}

pub fn generate<R: Runtime>(handle: &PluginHandle<R>, prompt: &str) -> Result<String, String> {
    let payload = serde_json::json!({ "prompt": prompt });
    let value: serde_json::Value = handle
        .run_mobile_plugin("generate", payload)
        .map_err(|e| e.to_string())?;
    if let Some(text) = value.get("text").and_then(|t| t.as_str()) {
        Ok(text.to_string())
    } else if let Some(err) = value.get("error").and_then(|e| e.as_str()) {
        Err(err.to_string())
    } else {
        Err("AICore returned no text".into())
    }
}

/// Start advertising the pairing payload over BLE.
pub fn advertise<R: Runtime>(handle: &PluginHandle<R>, payload: &str) -> Result<String, String> {
    let value: serde_json::Value = handle
        .run_mobile_plugin("bleAdvertise", serde_json::json!({ "payload": payload }))
        .map_err(|e| e.to_string())?;
    if let Some(err) = value.get("error").and_then(|e| e.as_str()) {
        return Err(err.to_string());
    }
    Ok(value
        .get("status")
        .and_then(|s| s.as_str())
        .unwrap_or("advertising")
        .to_string())
}

/// Stop advertising.
pub fn advertise_stop<R: Runtime>(handle: &PluginHandle<R>) -> Result<String, String> {
    let value: serde_json::Value = handle
        .run_mobile_plugin("bleStop", ())
        .map_err(|e| e.to_string())?;
    if let Some(err) = value.get("error").and_then(|e| e.as_str()) {
        return Err(err.to_string());
    }
    Ok("stopped".into())
}
