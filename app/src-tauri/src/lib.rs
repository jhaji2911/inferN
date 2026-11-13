// Tauri 2 entrypoint — shared by desktop and mobile builds.
//
// On mobile the app is an ENDPOINT: it hosts a mesh node that advertises its
// on-device providers (AICore / Gemini Nano) so paired devices can route to it.
//
// On desktop the app is the CONSOLE: it does not start a node. The node lives in
// the `aetherion-server` cell, and the UI talks to it over HTTP. Starting a node
// here too would create a second, conflicting node on the same machine.

use tauri::Manager;

#[cfg(mobile)]
use std::sync::Arc;

#[cfg(mobile)]
mod aicore;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default().plugin(aetherion_device::init());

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
