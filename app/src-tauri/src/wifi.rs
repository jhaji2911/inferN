//! Joining a phone's offline hotspot from the desktop (macOS).
//!
//! The phone sends its hotspot's name and password over Bluetooth with its
//! pairing details. One tap here moves this Mac's Wi-Fi onto that hotspot so
//! the two can reach each other with no router and no internet. Leaving forgets
//! the hotspot and turns Wi-Fi off and on, so macOS rejoins the usual network.
//!
//! While joined, this Mac has no internet through Wi-Fi: the hotspot has none.

use std::{
    net::{SocketAddr, TcpStream},
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

static JOINED: Mutex<Option<String>> = Mutex::new(None);

/// The Wi-Fi interface, usually en0.
fn wifi_device() -> Result<String, String> {
    let out = Command::new("networksetup").arg("-listallhardwareports").output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.trim() == "Hardware Port: Wi-Fi" || line.trim() == "Hardware Port: AirPort" {
            if let Some(device) = lines.next().and_then(|l| l.trim().strip_prefix("Device: ")) {
                return Ok(device.trim().to_string());
            }
        }
    }
    Err("This Mac has no Wi-Fi interface.".into())
}

fn reachable(addrs: &[String]) -> bool {
    addrs.iter().filter_map(|a| a.parse::<SocketAddr>().ok()).any(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(400)).is_ok())
}

/// Join `ssid`, then wait until one of `expect` (the phone's mesh addresses)
/// answers. Blocking; takes a few seconds.
pub fn join(ssid: &str, passphrase: &str, expect: &[String]) -> Result<(), String> {
    if ssid.is_empty() {
        return Err("The device did not send a hotspot name.".into());
    }
    if reachable(expect) {
        return Ok(()); // Already on it, or reachable another way.
    }
    let device = wifi_device()?;
    let mut last = String::new();
    // A hotspot that just started may not be in the Mac's scan list yet.
    for attempt in 0..4 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2));
        }
        let mut command = Command::new("networksetup");
        command.args(["-setairportnetwork", &device, ssid]);
        if !passphrase.is_empty() {
            command.arg(passphrase);
        }
        let out = command.output().map_err(|e| e.to_string())?;
        // networksetup prints nothing on success and a sentence on failure.
        last = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_string();
        if out.status.success() && last.is_empty() {
            break;
        }
    }
    if !last.is_empty() {
        return Err(format!("macOS could not join {ssid}: {last}"));
    }
    *JOINED.lock().unwrap_or_else(|p| p.into_inner()) = Some(ssid.to_string());
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if expect.is_empty() || reachable(expect) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err(format!("Joined {ssid}, but the device did not answer on it yet. Check that its app is open."))
}

/// Leave the hotspot this app joined and let macOS rejoin its usual network.
pub fn leave() -> Result<(), String> {
    let Some(ssid) = JOINED.lock().unwrap_or_else(|p| p.into_inner()).take() else { return Ok(()) };
    let device = wifi_device()?;
    // Forget it, so the Mac does not rejoin a network with no internet later.
    // This can need an administrator; if it is refused the entry just stays.
    let _ = Command::new("networksetup").args(["-removepreferredwirelessnetwork", &device, &ssid]).output();
    let _ = Command::new("networksetup").args(["-setairportpower", &device, "off"]).output();
    std::thread::sleep(Duration::from_millis(800));
    Command::new("networksetup").args(["-setairportpower", &device, "on"]).output().map_err(|e| e.to_string())?;
    Ok(())
}

/// The hotspot this app joined, if any.
pub fn joined() -> Option<String> {
    JOINED.lock().unwrap_or_else(|p| p.into_inner()).clone()
}
