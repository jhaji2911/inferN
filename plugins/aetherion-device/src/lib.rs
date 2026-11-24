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
    /// Keep running in the background (Android); nothing elsewhere.
    pub fn start_background(&self) -> Result<(), String> {
        #[cfg(mobile)]
        {
            return mobile::start_background(&self.0);
        }
        #[cfg(not(mobile))]
        {
            let _ = &self.0;
            Ok(())
        }
    }

    /// Show an alert as a system notification (Android); nothing elsewhere.
    pub fn notify(&self, key: &str, title: &str, body: &str, critical: bool) -> Result<(), String> {
        #[cfg(mobile)]
        {
            return mobile::notify(&self.0, key, title, body, critical);
        }
        #[cfg(not(mobile))]
        {
            let _ = (&self.0, key, title, body, critical);
            Ok(())
        }
    }

    pub fn cancel_notification(&self, key: &str) -> Result<(), String> {
        #[cfg(mobile)]
        {
            return mobile::cancel_notification(&self.0, key);
        }
        #[cfg(not(mobile))]
        {
            let _ = (&self.0, key);
            Ok(())
        }
    }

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

    /// Read the text in an image (base64) on this device. Android only.
    pub fn recognize(&self, data: &str) -> Result<String, String> {
        #[cfg(mobile)]
        {
            return mobile::recognize(&self.0, data);
        }
        #[cfg(not(mobile))]
        {
            let _ = (&self.0, data);
            Err("on-device text recognition is only available on Android".into())
        }
    }

    /// What Gemini Nano reports about itself (token limit, structured output).
    pub fn capabilities(&self) -> Result<serde_json::Value, String> {
        #[cfg(mobile)]
        {
            return mobile::capabilities(&self.0);
        }
        #[cfg(not(mobile))]
        {
            let _ = &self.0;
            Err("only available on Android".into())
        }
    }

    /// Describe an image (base64) with the on-device model. Android only.
    pub fn describe(&self, data: &str, prompt: &str) -> Result<String, String> {
        #[cfg(mobile)]
        {
            return mobile::describe(&self.0, data, prompt);
        }
        #[cfg(not(mobile))]
        {
            let _ = (&self.0, data, prompt);
            Err("only available on Android".into())
        }
    }

    /// Self-test of image input: did the model read a drawn label correctly?
    pub fn vision_probe(&self) -> Result<(bool, String), String> {
        #[cfg(mobile)]
        {
            return mobile::vision_probe(&self.0);
        }
        #[cfg(not(mobile))]
        {
            let _ = &self.0;
            Err("only available on Android".into())
        }
    }

    /// A short haptic effect: selection, tick, click, success, warning, error or alert.
    pub fn haptic(&self, kind: &str) -> Result<(), String> {
        #[cfg(mobile)]
        {
            return mobile::haptic(&self.0, kind);
        }
        #[cfg(not(mobile))]
        {
            let _ = (&self.0, kind);
            Ok(())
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

    /// The phone's built-in sensors (light, pressure, vibration, ...).
    pub fn sensors(&self) -> Result<Vec<String>, String> {
        #[cfg(mobile)]
        {
            return mobile::sensors(&self.0);
        }
        #[cfg(not(mobile))]
        {
            let _ = &self.0;
            Ok(Vec::new())
        }
    }

    /// Read one built-in sensor.
    pub fn read_sensor(&self, sensor: &str) -> Result<f64, String> {
        #[cfg(mobile)]
        {
            return mobile::read_sensor(&self.0, sensor);
        }
        #[cfg(not(mobile))]
        {
            let _ = (&self.0, sensor);
            Err("Built-in sensors are read on the phone.".into())
        }
    }

    /// Broadcast a BTHome payload (hex) like a Bluetooth thermometer; empty stops.
    pub fn ble_sensor(&self, payload: &str) -> Result<String, String> {
        #[cfg(mobile)]
        {
            return mobile::ble_sensor(&self.0, payload);
        }
        #[cfg(not(mobile))]
        {
            let _ = (&self.0, payload);
            Err("Broadcasting as a sensor runs on the phone.".into())
        }
    }

    /// The phone's offline hotspot. `action` is start, stop or status.
    pub fn hotspot(&self, action: &str) -> Result<serde_json::Value, String> {
        let command = match action {
            "start" => "hotspotStart",
            "stop" => "hotspotStop",
            "status" => "hotspotStatus",
            other => return Err(format!("unknown hotspot action: {other}")),
        };
        #[cfg(mobile)]
        {
            return mobile::hotspot(&self.0, command);
        }
        #[cfg(not(mobile))]
        {
            let _ = (&self.0, command);
            Err("The offline hotspot runs on the phone.".into())
        }
    }
}

/// Listen for Bluetooth advertisements, without connecting (desktop).
#[cfg(not(mobile))]
pub async fn scan_adverts(window: std::time::Duration) -> Result<Vec<serde_json::Value>, String> {
    desktop::scan_adverts(window).await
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
