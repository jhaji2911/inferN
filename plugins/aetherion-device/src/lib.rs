//! Aetherion device plugin: exposes AICore / Gemini Nano on Android and, for
//! pairing, either advertises a BLE pairing payload (Android peripheral) or
//! scans for one (desktop central).

use tauri::{
    plugin::{Builder, PluginHandle, TauriPlugin},
    Manager, Runtime,
};

#[cfg(not(mobile))]
mod desktop;
#[cfg(mobile)]
mod mobile;

/// Result of a BLE pairing scan. `error` explains why nothing was found: no
/// adapter, a disabled radio, or a denied Bluetooth permission.
#[derive(Debug, Default, serde::Serialize)]
pub struct ScanResult {
    pub devices: Vec<serde_json::Value>,
    pub error: Option<String>,
}

pub struct DevicePlugin<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> Clone for DevicePlugin<R> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<R: Runtime> DevicePlugin<R> {
    /// Human-readable AICore status.
    pub fn status(&self) -> Result<String, String> {
        #[cfg(mobile)]
        {
            return mobile::status(&self.0);
        }
        #[cfg(not(mobile))]
        {
            let _ = &self.0;
            Ok("unavailable on this platform".into())
        }
    }

    /// Run a prompt through Gemini Nano on-device.
    pub fn generate(&self, prompt: &str) -> Result<String, String> {
        #[cfg(mobile)]
        {
            return mobile::generate(&self.0, prompt);
        }
        #[cfg(not(mobile))]
        {
            let _ = (&self.0, prompt);
            Err("on-device inference is only available on Android".into())
        }
    }

    /// Advertise a pairing payload over BLE (phone).
    pub fn advertise(&self, payload: &str) -> Result<String, String> {
        #[cfg(mobile)]
        {
            return mobile::advertise(&self.0, payload);
        }
        #[cfg(not(mobile))]
        {
            let _ = (&self.0, payload);
            Err("BLE advertising is only available on Android".into())
        }
    }

    pub fn advertise_stop(&self) -> Result<String, String> {
        #[cfg(mobile)]
        {
            return mobile::advertise_stop(&self.0);
        }
        #[cfg(not(mobile))]
        {
            let _ = &self.0;
            Err("BLE advertising is only available on Android".into())
        }
    }
}

/// Scan for BLE pairing payloads (desktop).
#[cfg(not(mobile))]
pub async fn scan(timeout: std::time::Duration) -> ScanResult {
    desktop::scan(timeout).await
}

/// Registers the plugin. On Android this loads the Kotlin `DevicePlugin`.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("device")
        .setup(|app, api| {
            #[cfg(target_os = "android")]
            {
                let handle = api
                    .register_android_plugin("app.tauri.device", "DevicePlugin")
                    .map_err(|e| Box::<dyn std::error::Error>::from(e.to_string()))?;
                app.manage(DevicePlugin(handle));
            }
            #[cfg(not(target_os = "android"))]
            {
                let _ = (&app, &api);
            }
            Ok(())
        })
        .build()
}

/// Returns the plugin facade from the app handle.
pub fn get<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<DevicePlugin<R>, String> {
    app.try_state::<DevicePlugin<R>>()
        .map(|state| state.inner().clone())
        .ok_or_else(|| "device plugin not registered on this platform".into())
}
