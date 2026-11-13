// Tauri 2 entrypoint — shared by desktop and mobile builds.
//
// The app hosts a mesh node so the device participates in discovery, pairing,
// and shared inference. On Android it exposes AICore / Gemini Nano as an
// on-device provider (through the device plugin) so the desktop can route
// requests to the phone's NPU.

use std::sync::Arc;
use tauri::Manager;

mod aicore;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(aetherion_device::init())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir());

            let mut cfg = aetherion_mesh::NodeConfig::new(data_dir.join("mesh"), "phone");
            // Raw multicast discovery requires an Android MulticastLock, held by
            // the device plugin. Discovery is re-enabled on Android because the
            // plugin acquires that lock on load.
            #[cfg(target_os = "android")]
            {
                cfg.discovery = true;
            }

            let mut providers: Vec<Arc<dyn aetherion_mesh::Provider>> = vec![];
            #[cfg(target_os = "android")]
            {
                if let Ok(device) = aetherion_device::get(app.handle()) {
                    providers.push(Arc::new(aicore::provider(device)));
                }
            }

            let node = tauri::async_runtime::block_on(aetherion_mesh::Node::start(cfg, providers))?;
            app.manage(node);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
