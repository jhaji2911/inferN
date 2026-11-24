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

/// Read the text in an image (base64) with the on-device recogniser.
pub fn recognize<R: Runtime>(handle: &PluginHandle<R>, data: &str) -> Result<String, String> {
    let value: serde_json::Value = handle
        .run_mobile_plugin("recognizeText", serde_json::json!({ "data": data }))
        .map_err(|e| e.to_string())?;
    if let Some(err) = value.get("error").and_then(|e| e.as_str()) {
        return Err(err.to_string());
    }
    Ok(value.get("text").and_then(|t| t.as_str()).unwrap_or_default().to_string())
}

/// Gemini Nano's own report: base model, token limit, structured output.
pub fn capabilities<R: Runtime>(handle: &PluginHandle<R>) -> Result<serde_json::Value, String> {
    let value: serde_json::Value = handle.run_mobile_plugin("capabilities", ()).map_err(|e| e.to_string())?;
    match value.get("error").and_then(|e| e.as_str()) {
        Some(err) => Err(err.to_string()),
        None => Ok(value),
    }
}

/// Describe an image (base64) with Gemini Nano.
pub fn describe<R: Runtime>(handle: &PluginHandle<R>, data: &str, prompt: &str) -> Result<String, String> {
    let value: serde_json::Value = handle
        .run_mobile_plugin("describeImage", serde_json::json!({ "data": data, "prompt": prompt }))
        .map_err(|e| e.to_string())?;
    if let Some(err) = value.get("error").and_then(|e| e.as_str()) {
        return Err(err.to_string());
    }
    Ok(value.get("text").and_then(|t| t.as_str()).unwrap_or_default().to_string())
}

/// Has Gemini Nano read a drawn label correctly? Returns (passed, what it said).
pub fn vision_probe<R: Runtime>(handle: &PluginHandle<R>) -> Result<(bool, String), String> {
    let value: serde_json::Value = handle.run_mobile_plugin("visionProbe", ()).map_err(|e| e.to_string())?;
    let said = value
        .get("error")
        .or_else(|| value.get("answer"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    Ok((value.get("ok").and_then(|v| v.as_bool()).unwrap_or(false), said))
}

pub fn haptic<R: Runtime>(handle: &PluginHandle<R>, kind: &str) -> Result<(), String> {
    let _: serde_json::Value = handle
        .run_mobile_plugin("haptic", serde_json::json!({ "kind": kind }))
        .map_err(|e| e.to_string())?;
    Ok(())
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

/// Offline hotspot: `hotspotStart`, `hotspotStop` or `hotspotStatus`. Returns
/// `{status, ssid, passphrase, security}`.
pub fn hotspot<R: Runtime>(handle: &PluginHandle<R>, command: &str) -> Result<serde_json::Value, String> {
    let value: serde_json::Value = handle.run_mobile_plugin(command, ()).map_err(|e| e.to_string())?;
    if let Some(err) = value.get("error").and_then(|e| e.as_str()) {
        return Err(err.to_string());
    }
    Ok(value)
}

/// Broadcast a BTHome payload (hex) as a Bluetooth thermometer; empty stops.
pub fn ble_sensor<R: Runtime>(handle: &PluginHandle<R>, payload: &str) -> Result<String, String> {
    let value: serde_json::Value = handle.run_mobile_plugin("bleSensor", serde_json::json!({ "payload": payload })).map_err(|e| e.to_string())?;
    if let Some(err) = value.get("error").and_then(|e| e.as_str()) {
        return Err(err.to_string());
    }
    Ok(value.get("status").and_then(|s| s.as_str()).unwrap_or("ok").to_string())
}

/// Which built-in sensors this phone has.
pub fn sensors<R: Runtime>(handle: &PluginHandle<R>) -> Result<Vec<String>, String> {
    let value: serde_json::Value = handle.run_mobile_plugin("listSensors", ()).map_err(|e| e.to_string())?;
    Ok(value["sensors"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default())
}

/// Read one built-in sensor (blocks up to a few seconds).
pub fn read_sensor<R: Runtime>(handle: &PluginHandle<R>, sensor: &str) -> Result<f64, String> {
    let value: serde_json::Value = handle.run_mobile_plugin("readSensor", serde_json::json!({ "sensor": sensor })).map_err(|e| e.to_string())?;
    if let Some(err) = value.get("error").and_then(|e| e.as_str()) {
        return Err(err.to_string());
    }
    value["value"].as_f64().ok_or_else(|| "no value".to_string())
}

/// Keep the app (and its node) running in the background.
pub fn start_background<R: Runtime>(handle: &PluginHandle<R>) -> Result<(), String> {
    let _: serde_json::Value = handle.run_mobile_plugin("startBackground", ()).map_err(|e| e.to_string())?;
    Ok(())
}

/// Show an alert as a notification; `key` replaces an earlier one with the same key.
pub fn notify<R: Runtime>(handle: &PluginHandle<R>, key: &str, title: &str, body: &str, critical: bool) -> Result<(), String> {
    let _: serde_json::Value = handle
        .run_mobile_plugin("notify", serde_json::json!({ "key": key, "title": title, "body": body, "critical": critical }))
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn cancel_notification<R: Runtime>(handle: &PluginHandle<R>, key: &str) -> Result<(), String> {
    let _: serde_json::Value = handle
        .run_mobile_plugin("cancelNotification", serde_json::json!({ "key": key }))
        .map_err(|e| e.to_string())?;
    Ok(())
}
