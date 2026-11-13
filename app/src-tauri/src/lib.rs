// Tauri 2 entrypoint — shared by desktop and mobile builds.
//
// Mobile = endpoint: hosts a mesh node (AICore provider) and can advertise a BLE
// pairing payload. Desktop = console: no node, but it can scan BLE for a phone.

#[cfg(mobile)]
use tauri::Manager;

#[cfg(mobile)]
use std::sync::Arc;

#[cfg(mobile)]
mod aicore;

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
        .invoke_handler(tauri::generate_handler![ble_advertise, ble_stop, ble_scan]);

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
                    providers.push(Arc::new(aicore::provider(device)));
                }

                match aetherion_mesh::Node::start(cfg, providers).await {
                    Ok(node) => {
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

    builder
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
