// Tauri 2 entrypoint — shared by desktop and mobile builds.
//
// In addition to the web UI, the app hosts a mesh node so the device
// participates in discovery, pairing, and shared inference. On Android this
// lets the phone advertise and serve its on-device providers (AICore) to the
// desktop, and route its own requests to the desktop's providers.

use std::sync::Arc;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir());

            let mut cfg = aetherion_mesh::NodeConfig::new(data_dir.join("mesh"), "phone");
            // Raw multicast discovery requires an Android MulticastLock, which is
            // held from the native layer; until that is wired, discovery is
            // disabled on Android so the node still runs (pairing by address).
            #[cfg(target_os = "android")]
            {
                cfg.discovery = false;
            }

            let providers: Vec<Arc<dyn aetherion_mesh::Provider>> = vec![];
            let node = tauri::async_runtime::block_on(aetherion_mesh::Node::start(cfg, providers))?;
            app.manage(node);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
