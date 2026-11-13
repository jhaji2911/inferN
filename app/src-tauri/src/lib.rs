// Tauri 2 entrypoint — shared by desktop and mobile builds.
//
// The app hosts a mesh node so the device participates in discovery, pairing,
// and shared inference. On Android it exposes AICore / Gemini Nano as an
// on-device provider (through the device plugin) so the desktop can route
// requests to the phone's NPU.
//
// The node starts on the async runtime, never on the main thread: provider
// probing (Ollama timeouts, AICore status) must not block UI startup.

use std::sync::Arc;
use tauri::Manager;

mod aicore;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(aetherion_device::init())
        .setup(|app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let data_dir = handle
                    .path()
                    .app_data_dir()
                    .unwrap_or_else(|_| std::env::temp_dir());

                let mut cfg = aetherion_mesh::NodeConfig::new(data_dir.join("mesh"), "phone");
                #[cfg(target_os = "android")]
                {
                    cfg.discovery = true;
                }

                let mut providers: Vec<Arc<dyn aetherion_mesh::Provider>> = vec![];
                #[cfg(target_os = "android")]
                {
                    if let Ok(device) = aetherion_device::get(&handle) {
                        providers.push(Arc::new(aicore::provider(device)));
                    }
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
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
