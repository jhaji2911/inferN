// Tauri 2 entrypoint — shared by desktop and mobile builds.
//
// Mobile = endpoint: hosts a mesh node (AICore provider) and can advertise a BLE
// pairing payload. Desktop = console that can also run the Aetherion server
// itself (cell + mesh node + Ollama) behind a switch, and scan BLE for a phone.

#[cfg(not(mobile))]
mod server;

use tauri::Manager;

#[cfg(mobile)]
use std::sync::Arc;

#[cfg(mobile)]
mod aicore;
#[cfg(target_os = "macos")]
mod wifi;

/// The phone's offline hotspot: action is start, stop or status.
#[tauri::command]
async fn hotspot(app: tauri::AppHandle, action: String) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        let device = aetherion_device::get(&app)?;
        return tauri::async_runtime::spawn_blocking(move || device.hotspot(&action)).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (&app, action);
        Err("The offline hotspot runs on the phone.".into())
    }
}

/// The built-in sensors this device can watch (phone only; empty elsewhere).
#[tauri::command]
async fn phone_sensors(app: tauri::AppHandle) -> Vec<String> {
    #[cfg(target_os = "android")]
    {
        if let Ok(device) = aetherion_device::get(&app) {
            return tauri::async_runtime::spawn_blocking(move || device.sensors().unwrap_or_default()).await.unwrap_or_default();
        }
        return Vec::new();
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Vec::new()
    }
}

/// Reads the phone's built-in sensors for watches that use them, each when
/// its interval is due, and hands the values to the node. Ends with the node.
#[cfg(target_os = "android")]
/// Alerts become phone notifications: one per alert, updated when it changes
/// and cleared once someone answers it, here or on another device.
#[cfg(target_os = "android")]
fn spawn_alert_notifications(app: tauri::AppHandle, node: std::sync::Weak<aetherion_mesh::Node>) {
    tauri::async_runtime::spawn(async move {
        let Some(n) = node.upgrade() else { return };
        let mut events = n.subscribe_events();
        drop(n);
        let mut shown: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
        loop {
            let Some(n) = node.upgrade() else { break };
            let Ok(device) = aetherion_device::get(&app) else { break };
            for alert in n.watches().alerts() {
                let version = alert.updated_at.max(alert.created_at);
                if alert.acked_at.is_some() {
                    if shown.remove(&alert.id).is_some() {
                        let _ = device.cancel_notification(&alert.id);
                    }
                    continue;
                }
                if shown.get(&alert.id) == Some(&version) || aetherion_mesh::util::now_ms().saturating_sub(version) > 6 * 3600 * 1000 {
                    continue;
                }
                let mut body = alert.detail.clone();
                if let Some(basis) = &alert.basis {
                    body = format!("{} says: “{}”\n{body}", basis.source_title, basis.quote);
                }
                if !alert.origin_name.is_empty() {
                    body.push_str(&format!("\nFrom {}", alert.origin_name));
                }
                if device.notify(&alert.id, &alert.title, &body, alert.severity == "critical").is_ok() {
                    shown.insert(alert.id.clone(), version);
                }
            }
            drop(n);
            // Wake on the next alert event, or look again in a while anyway.
            loop {
                match tokio::time::timeout(std::time::Duration::from_secs(30), events.recv()).await {
                    Ok(Ok(event)) if event.kind != "alert" => continue,
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => return,
                    _ => break,
                }
            }
        }
    });
}

#[cfg(target_os = "android")]
fn spawn_phone_sensor_loop(app: tauri::AppHandle, node: std::sync::Weak<aetherion_mesh::Node>) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let Some(n) = node.upgrade() else { break };
            if n.is_stopped() {
                break;
            }
            let now = aetherion_mesh::util::now_ms();
            for view in n.watches().list() {
                let watch = view.watch;
                let aetherion_mesh::watch::Source::Phone { sensor } = &watch.source else { continue };
                let due = n.watches().last_reading_at(&watch.id).map_or(true, |at| now.saturating_sub(at) + 1000 >= watch.interval_s as u64 * 1000);
                if !watch.enabled || !due {
                    continue;
                }
                let Ok(device) = aetherion_device::get(&app) else { break };
                let name = sensor.clone();
                let read = tauri::async_runtime::spawn_blocking(move || device.read_sensor(&name)).await.unwrap_or_else(|e| Err(e.to_string()));
                let source = format!("phone · {}", sensor.replace('_', " "));
                let _ = match read {
                    Ok(value) => n.watch_reading(&watch.id, Some(value), 0.97, &source, None).await,
                    Err(reason) => n.watch_reading(&watch.id, None, 0.0, &source, Some(reason)).await,
                };
            }
        }
    });
}

/// The phone pretends to be a Bluetooth thermometer showing `temp_c` (BTHome
/// v2), for testing and demos without one; `None` stops.
#[tauri::command]
async fn ble_simulate_sensor(app: tauri::AppHandle, temp_c: Option<f64>) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        let payload: String = match temp_c {
            Some(t) => aetherion_mesh::sensors::bthome_payload(t, 100, (aetherion_mesh::util::now_ms() / 1000 % 256) as u8).iter().map(|b| format!("{b:02x}")).collect(),
            None => String::new(),
        };
        let device = aetherion_device::get(&app)?;
        return tauri::async_runtime::spawn_blocking(move || device.ble_sensor(&payload)).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (&app, temp_c);
        Err("Broadcasting as a sensor runs on the phone.".into())
    }
}

/// Join a phone's offline hotspot (macOS), then wait for it to answer at `expect`.
#[tauri::command]
async fn wifi_join(ssid: String, passphrase: String, expect: Vec<String>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        return tauri::async_runtime::spawn_blocking(move || wifi::join(&ssid, &passphrase, &expect)).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (ssid, passphrase, expect);
        Err("Joining a hotspot from the app works on macOS; join it from the system Wi-Fi menu instead.".into())
    }
}

#[tauri::command]
async fn wifi_leave() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        return tauri::async_runtime::spawn_blocking(wifi::leave).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "macos"))]
    Ok(())
}

/// The hotspot this app joined, if any.
#[tauri::command]
fn wifi_status() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        return wifi::joined();
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// Advertise a pairing payload over BLE (phone only).
#[tauri::command]
async fn ble_advertise(app: tauri::AppHandle, payload: String) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        let device = aetherion_device::get(&app)?;
        return device.advertise(&payload);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (&app, payload);
        Err("BLE advertising is only available on Android".into())
    }
}

#[tauri::command]
async fn ble_stop(app: tauri::AppHandle) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        let device = aetherion_device::get(&app)?;
        return device.advertise_stop();
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = &app;
        Err("BLE advertising is only available on Android".into())
    }
}

/// A short haptic effect on the phone; a no-op elsewhere.
#[tauri::command]
async fn haptic(app: tauri::AppHandle, kind: String) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        return aetherion_device::get(&app)?.haptic(&kind);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (&app, kind);
        Ok(())
    }
}

// ---- the server switch (desktop) ---------------------------------------------

#[tauri::command]
async fn server_status(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(not(mobile))]
    {
        let status = app.state::<server::Server>().status(&app);
        return serde_json::to_value(status).map_err(|e| e.to_string());
    }
    #[cfg(mobile)]
    {
        let _ = app;
        Err("The server runs on the desktop app.".into())
    }
}

#[tauri::command]
async fn server_start(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(not(mobile))]
    {
        let status = app.state::<server::Server>().start(&app).await;
        return serde_json::to_value(status).map_err(|e| e.to_string());
    }
    #[cfg(mobile)]
    {
        let _ = app;
        Err("The server runs on the desktop app.".into())
    }
}

#[tauri::command]
async fn server_stop(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(not(mobile))]
    {
        // Stopping waits for Ollama to unload; keep it off the async workers.
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || handle.state::<server::Server>().stop(&handle))
            .await
            .map_err(|e| e.to_string())?;
        return serde_json::to_value(app.state::<server::Server>().status(&app)).map_err(|e| e.to_string());
    }
    #[cfg(mobile)]
    {
        let _ = app;
        Err("The server runs on the desktop app.".into())
    }
}

#[tauri::command]
async fn server_settings(app: tauri::AppHandle, settings: serde_json::Value) -> Result<serde_json::Value, String> {
    #[cfg(not(mobile))]
    {
        let settings: server::Settings = serde_json::from_value(settings).map_err(|e| format!("invalid settings: {e}"))?;
        let status = app.state::<server::Server>().update_settings(&app, settings)?;
        return serde_json::to_value(status).map_err(|e| e.to_string());
    }
    #[cfg(mobile)]
    {
        let _ = (app, settings);
        Err("The server runs on the desktop app.".into())
    }
}

/// Scan for BLE pairing payloads (desktop only).
#[tauri::command]
async fn ble_scan() -> aetherion_device::ScanResult {
    #[cfg(not(target_os = "android"))]
    {
        return aetherion_device::scan(std::time::Duration::from_secs(6)).await;
    }
    #[cfg(target_os = "android")]
    {
        aetherion_device::ScanResult {
            devices: vec![],
            error: Some("BLE scanning runs on the desktop; the phone advertises.".into()),
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Diagnostic: scan for a phone that is advertising, print what was read,
    // and exit. Run it from inside the bundle so Bluetooth permission applies:
    //   Aetherion.app/Contents/MacOS/aetherion-app --ble-scan
    #[cfg(not(target_os = "android"))]
    if std::env::args().any(|arg| arg == "--ble-scan") {
        let result = tauri::async_runtime::block_on(aetherion_device::scan(
            std::time::Duration::from_secs(6),
        ));
        match serde_json::to_string_pretty(&result) {
            Ok(text) => println!("{text}"),
            Err(e) => eprintln!("could not serialize scan result: {e}"),
        }
        return;
    }

    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default()
        .plugin(aetherion_device::init())
        .invoke_handler(tauri::generate_handler![ble_advertise, ble_stop, ble_scan, haptic, server_status, server_start, server_stop, server_settings, hotspot, wifi_join, wifi_leave, wifi_status, ble_simulate_sensor, phone_sensors]);

    #[cfg(mobile)]
    {
        builder = builder.setup(|app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let data_dir = handle
                    .path()
                    .app_data_dir()
                    .unwrap_or_else(|_| std::env::temp_dir());

                let cfg = aetherion_mesh::NodeConfig::new(data_dir.join("mesh"), "phone");
                let mut providers: Vec<Arc<dyn aetherion_mesh::Provider>> = vec![];
                if let Ok(device) = aetherion_device::get(&handle) {
                    providers.push(Arc::new(aicore::provider(device.clone())));
                    // Photos are read by the phone's own recogniser. PDFs and
                    // anything it cannot read go to a paired device.
                    let reader = device.clone();
                    let seer = device.clone();
                    // The vision model is on the phone, so it is never downloaded.
                    // It is advertised only after it reads a drawn label correctly.
                    let probe = device.clone();
                    std::thread::spawn(move || {
                        for _ in 0..30 {
                            if probe.status().map(|s| s == "available").unwrap_or(false) {
                                aicore::learn_limits(&probe);
                                match probe.vision_probe() {
                                    Ok((true, said)) => {
                                        eprintln!("vision self-test passed: {said}");
                                        let seer = seer.clone();
                                        aetherion_mesh::vision::set_external("Gemini Nano (on-device)", move |bytes, prompt| {
                                            seer.describe(&aetherion_mesh::util::b64(bytes), prompt)
                                        });
                                    }
                                    Ok((false, said)) => eprintln!("vision self-test failed: {said}"),
                                    Err(e) => eprintln!("vision self-test could not run: {e}"),
                                }
                                return;
                            }
                            std::thread::sleep(std::time::Duration::from_secs(10));
                        }
                    });
                    aetherion_mesh::ocr::set_external("ML Kit on-device", move |name, bytes| {
                        if !aetherion_mesh::ingest::looks_like_image(name, bytes) {
                            return Err("on-device recognition reads images only".into());
                        }
                        let data = aetherion_mesh::util::b64(bytes);
                        match device.recognize(&data) {
                            Ok(text) if !text.trim().is_empty() => Ok(text),
                            // Nothing found, or the recogniser failed: ask the on-device
                            // language model to read it, if it has proven it can see.
                            first => match aetherion_mesh::vision::engine() {
                                Some(_) => reader.describe(&data, "Transcribe all the text in this image exactly as written. Reply with only the text."),
                                None => first,
                            },
                        }
                    });
                }

                match aetherion_mesh::Node::start(cfg, providers).await {
                    Ok(node) => {
                        #[cfg(target_os = "android")]
                        {
                            spawn_phone_sensor_loop(handle.clone(), std::sync::Arc::downgrade(&node));
                            spawn_alert_notifications(handle.clone(), std::sync::Arc::downgrade(&node));
                            if let Ok(device) = aetherion_device::get(&handle) {
                                if let Err(e) = device.start_background() {
                                    eprintln!("background: {e}");
                                }
                            }
                        }
                        handle.manage(node);
                    }
                    Err(e) => {
                        eprintln!("mesh node failed to start: {e}");
                    }
                }
            });
            Ok(())
        });
    }

    #[cfg(not(mobile))]
    {
        builder = builder.manage(server::Server::default()).setup(|app| {
            let handle = app.handle().clone();
            if server::load_settings(&handle).autostart {
                tauri::async_runtime::spawn(async move {
                    let _ = handle.state::<server::Server>().start(&handle).await;
                });
            }
            Ok(())
        });
    }

    builder
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, _event| {
            // Quitting the app switches the server off, Ollama included, so
            // nothing is left listening on the network.
            #[cfg(not(mobile))]
            if let tauri::RunEvent::Exit = _event {
                _app.state::<server::Server>().stop(_app);
                // Do not leave the Mac on a hotspot with no internet.
                #[cfg(target_os = "macos")]
                let _ = wifi::leave();
            }
        });
}
