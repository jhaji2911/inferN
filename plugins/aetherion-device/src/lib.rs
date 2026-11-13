//! Aetherion device plugin: exposes AICore / Gemini Nano and holds the Wi-Fi
//! MulticastLock so mDNS discovery works on Android.

use tauri::{
    plugin::{Builder, PluginHandle, TauriPlugin},
    Manager, Runtime,
};

#[cfg(mobile)]
mod mobile;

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
}

/// Registers the plugin. On Android this loads the Kotlin `DevicePlugin` and
/// stores the handle as managed state.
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
