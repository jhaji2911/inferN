//! The Aetherion server inside the desktop app.
//!
//! A switch starts the cell (HTTP API on port 8080), its mesh node (peer port
//! 7777, mDNS) and, if it is installed but not running, Ollama. Switching off
//! stops all three. With "Start Ollama with the server" on, that includes the
//! Ollama the cell was using even if something else started it, and the model
//! processes Ollama spawned, so no model is left holding memory. No scripts,
//! no terminal. Settings live in the app's config folder.

use serde::{Deserialize, Serialize};
use std::{
    net::{SocketAddr, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, Manager, Runtime};

const OLLAMA_ADDR: &str = "127.0.0.1:11434";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Start the server when the app opens.
    pub autostart: bool,
    /// Start Ollama with the server if it is installed and not running.
    pub manage_ollama: bool,
    /// Where the cell keeps its identity, pairings, library and audit trail.
    pub data_dir: Option<String>,
    pub port: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self { autostart: false, manage_ollama: true, data_dir: None, port: 8080 }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// stopped, starting, running, stopping, external (another process owns the port) or error.
    pub state: String,
    pub error: Option<String>,
    /// Addresses other devices on the network can use.
    pub urls: Vec<String>,
    pub mesh_port: Option<u16>,
    pub node_name: Option<String>,
    pub data_dir: String,
    /// running, started (by this app), not running, not installed, or off.
    pub ollama: String,
    pub since: Option<u64>,
    pub settings: Settings,
}

#[derive(Default)]
struct Inner {
    cell: Option<aetherion_server::RunningCell>,
    ollama: Option<Child>,
    phase: Option<&'static str>,
    error: Option<String>,
    since: Option<u64>,
}

#[derive(Default)]
pub struct Server {
    inner: Mutex<Inner>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn listening(addr: &str) -> bool {
    addr.parse::<SocketAddr>().ok().map_or(false, |addr| TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok())
}

fn settings_path<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join("server.json"))
}

pub fn load_settings<R: Runtime>(app: &AppHandle<R>) -> Settings {
    settings_path(app)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_settings<R: Runtime>(app: &AppHandle<R>, settings: &Settings) -> Result<(), String> {
    let path = settings_path(app).ok_or("no config folder for this app")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

fn data_dir<R: Runtime>(app: &AppHandle<R>, settings: &Settings) -> PathBuf {
    settings
        .data_dir
        .as_ref()
        .filter(|dir| !dir.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| app.path().app_data_dir().ok().map(|dir| dir.join("cell")))
        .unwrap_or_else(|| PathBuf::from("data"))
}

/// Apps opened from Finder get a minimal PATH, so look in the usual places.
fn find_ollama() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::env::var_os("AETHERION_OLLAMA_BIN").map(PathBuf::from).into_iter().collect();
    candidates.extend(
        ["/opt/homebrew/bin/ollama", "/usr/local/bin/ollama", "/Applications/Ollama.app/Contents/Resources/ollama"].map(PathBuf::from),
    );
    if let Some(paths) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&paths).map(|dir| dir.join("ollama")));
    }
    candidates.into_iter().find(|path| path.is_file())
}

impl Server {
    pub fn status<R: Runtime>(&self, app: &AppHandle<R>) -> Status {
        let settings = load_settings(app);
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let cell = inner.cell.as_ref();
        let state = match (inner.phase, cell) {
            (Some(phase), _) => phase.to_string(),
            (None, Some(_)) => "running".into(),
            (None, None) if listening(&format!("127.0.0.1:{}", settings.port)) => "external".into(),
            (None, None) if inner.error.is_some() => "error".into(),
            _ => "stopped".into(),
        };
        let urls = cell
            .map(|cell| {
                let mut hosts: Vec<String> = cell.node.local_addrs().into_iter().filter_map(|a| a.rsplit_once(':').map(|(ip, _)| ip.to_string())).collect();
                hosts.dedup();
                hosts.into_iter().map(|ip| format!("http://{ip}:{}", cell.addr.port())).collect()
            })
            .unwrap_or_default();
        let ollama = if !settings.manage_ollama && inner.ollama.is_none() {
            "off"
        } else if inner.ollama.is_some() {
            "started"
        } else if listening(OLLAMA_ADDR) {
            "running"
        } else if find_ollama().is_some() {
            "not running"
        } else {
            "not installed"
        };
        Status {
            state,
            error: inner.error.clone(),
            urls,
            mesh_port: cell.map(|cell| cell.node.port()),
            node_name: cell.map(|cell| cell.node.name().to_string()),
            data_dir: data_dir(app, &settings).display().to_string(),
            ollama: ollama.into(),
            since: inner.since,
            settings,
        }
    }

    pub async fn start<R: Runtime>(&self, app: &AppHandle<R>) -> Status {
        let settings = load_settings(app);
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if inner.cell.is_some() || inner.phase.is_some() {
                drop(inner);
                return self.status(app);
            }
            inner.phase = Some("starting");
            inner.error = None;
        }
        // Ollama first, so the cell sees its models the moment it starts.
        let mut ollama_child = None;
        let mut warning = None;
        if settings.manage_ollama && !listening(OLLAMA_ADDR) {
            match find_ollama() {
                Some(bin) => {
                    let log = data_dir(app, &settings).join("ollama.log");
                    let _ = std::fs::create_dir_all(log.parent().unwrap_or(&log));
                    let output = std::fs::File::create(&log).ok();
                    let mut command = Command::new(bin);
                    command.arg("serve").env("OLLAMA_FLASH_ATTENTION", "1").env("OLLAMA_KV_CACHE_TYPE", "q8_0").stdin(Stdio::null());
                    // Its own process group, so stopping it reaches the model
                    // processes it starts as well.
                    #[cfg(unix)]
                    std::os::unix::process::CommandExt::process_group(&mut command, 0);
                    match output.as_ref().and_then(|file| Some((file.try_clone().ok()?, file.try_clone().ok()?))) {
                        Some((out, err)) => command.stdout(out).stderr(err),
                        None => command.stdout(Stdio::null()).stderr(Stdio::null()),
                    };
                    match command.spawn() {
                        Ok(child) => {
                            ollama_child = Some(child);
                            for _ in 0..80 {
                                if listening(OLLAMA_ADDR) {
                                    break;
                                }
                                tokio::time::sleep(Duration::from_millis(250)).await;
                            }
                            if !listening(OLLAMA_ADDR) {
                                warning = Some(format!("Ollama did not come up; see {}", log.display()));
                            }
                        }
                        Err(e) => warning = Some(format!("Could not start Ollama: {e}")),
                    }
                }
                None => warning = Some("Ollama is not installed, so this device has no local model. Paired devices can still answer.".into()),
            }
        }

        let mut config = aetherion_server::CellConfig::new(data_dir(app, &settings));
        config.addr = format!("127.0.0.1:{}", settings.port);
        config.workdir = dirs_home().unwrap_or_else(|| config.data_dir.clone());
        let result = aetherion_server::start(config).await;

        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.phase = None;
        match result {
            Ok(cell) => {
                spawn_sensor_scanner(std::sync::Arc::downgrade(&cell.node));
                inner.cell = Some(cell);
                inner.ollama = ollama_child;
                inner.since = Some(now_ms());
                inner.error = warning;
            }
            Err(error) => {
                // Do not leave an Ollama running that only this start needed.
                if let Some(child) = ollama_child {
                    ollama::stop_child(child);
                }
                inner.error = Some(error);
            }
        }
        drop(inner);
        self.status(app)
    }

    /// Stop the cell, its node and Ollama. Safe to call twice. Blocks for up to
    /// a few seconds while Ollama unloads its model.
    pub fn stop<R: Runtime>(&self, app: &AppHandle<R>) {
        let settings = load_settings(app);
        let (was_running, child) = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let was_running = inner.cell.is_some();
            if let Some(cell) = inner.cell.take() {
                cell.stop();
            }
            inner.since = None;
            inner.error = None;
            (was_running, inner.ollama.take())
        };
        if let Some(child) = child {
            ollama::stop_child(child);
        }
        if settings.manage_ollama && (was_running || listening(OLLAMA_ADDR)) {
            ollama::stop_serving(OLLAMA_ADDR);
        }
    }

    pub fn update_settings<R: Runtime>(&self, app: &AppHandle<R>, settings: Settings) -> Result<Status, String> {
        let running = self.inner.lock().unwrap_or_else(|p| p.into_inner()).cell.is_some();
        let current = load_settings(app);
        if running && (current.data_dir != settings.data_dir || current.port != settings.port) {
            return Err("Switch the server off before changing its data folder or port.".into());
        }
        if settings.port < 1024 {
            return Err("Use a port of 1024 or above.".into());
        }
        save_settings(app, &settings)?;
        Ok(self.status(app))
    }
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Stopping Ollama properly. `ollama serve` runs each loaded model in a
/// separate process; killing serve outright orphans those, and they keep the
/// model in memory. So: ask politely, wait, then force, for the whole group.
#[cfg(unix)]
mod ollama {
    use super::listening;
    use std::{process::{Child, Command, Stdio}, thread::sleep, time::{Duration, Instant}};

    const GRACE: Duration = Duration::from_secs(5);

    fn kill(signal: &str, target: &str) {
        let _ = Command::new("kill").args([signal, "--", target]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }

    /// (pid, parent pid, command line) for every process.
    fn processes() -> Vec<(u32, u32, String)> {
        let Ok(out) = Command::new("ps").args(["-axo", "pid=,ppid=,command="]).output() else { return Vec::new() };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let pid = parts.next()?.parse().ok()?;
                let ppid = parts.next()?.parse().ok()?;
                Some((pid, ppid, parts.collect::<Vec<_>>().join(" ")))
            })
            .collect()
    }

    fn is_model_process(command: &str) -> bool {
        command.contains("/lib/ollama/llama-server") || command.contains("ollama runner")
    }

    fn alive(pid: u32) -> bool {
        Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().map_or(false, |s| s.success())
    }

    fn wait_gone(pids: &[u32]) -> bool {
        let deadline = Instant::now() + GRACE;
        while Instant::now() < deadline {
            if pids.iter().all(|&pid| !alive(pid)) {
                return true;
            }
            sleep(Duration::from_millis(100));
        }
        false
    }

    /// Stop an Ollama this app started (it leads its own process group).
    pub fn stop_child(mut child: Child) {
        let group = format!("-{}", child.id());
        kill("-TERM", &group);
        let deadline = Instant::now() + GRACE;
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break;
            }
            sleep(Duration::from_millis(100));
        }
        // Whatever is left in the group, serve or its model processes.
        kill("-KILL", &group);
        let _ = child.wait();
        sweep_orphans();
    }

    /// Stop whichever Ollama is serving `addr`, however it was started, and
    /// the Ollama menu-bar app if it owns it (it would start serve again).
    pub fn stop_serving(addr: &str) {
        let port = addr.rsplit(':').next().unwrap_or("11434");
        let owners: Vec<u32> = Command::new("lsof")
            .args(["-nP", "-t", &format!("-iTCP:{port}"), "-sTCP:LISTEN"])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect())
            .unwrap_or_default();
        let all = processes();
        let mut targets: Vec<u32> = Vec::new();
        for &pid in &owners {
            let Some((_, ppid, command)) = all.iter().find(|(p, _, _)| *p == pid) else { continue };
            // Only stop Ollama; never whatever else might own the port.
            if !command.contains("ollama") {
                continue;
            }
            targets.push(pid);
            targets.extend(all.iter().filter(|(_, parent, c)| *parent == pid && is_model_process(c)).map(|(p, _, _)| *p));
            if let Some((app, _, _)) = all.iter().find(|(p, _, c)| p == ppid && c.contains("Ollama.app/Contents/MacOS")) {
                targets.push(*app);
            }
        }
        if !targets.is_empty() {
            for pid in &targets {
                kill("-TERM", &pid.to_string());
            }
            if !wait_gone(&targets) {
                for pid in &targets {
                    kill("-KILL", &pid.to_string());
                }
            }
            for _ in 0..30 {
                if !listening(addr) {
                    break;
                }
                sleep(Duration::from_millis(100));
            }
        }
        sweep_orphans();
    }

    /// Model processes whose Ollama is gone hold memory and serve nobody.
    fn sweep_orphans() {
        let orphans: Vec<u32> = processes().into_iter().filter(|(_, ppid, c)| *ppid == 1 && is_model_process(c)).map(|(p, _, _)| p).collect();
        if orphans.is_empty() {
            return;
        }
        for pid in &orphans {
            kill("-TERM", &pid.to_string());
        }
        if !wait_gone(&orphans) {
            for pid in &orphans {
                kill("-KILL", &pid.to_string());
            }
        }
    }
}

#[cfg(not(unix))]
mod ollama {
    pub fn stop_child(mut child: std::process::Child) {
        let _ = child.kill();
        let _ = child.wait();
    }
    pub fn stop_serving(_addr: &str) {}
}

/// Listens for Bluetooth thermometers while a watch reads one, or while
/// someone is choosing a sensor, and hands what it hears to the node. Ends
/// when the node stops.
fn spawn_sensor_scanner(node: std::sync::Weak<aetherion_mesh::node::Node>) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let Some(n) = node.upgrade() else { break };
            if n.is_stopped() {
                break;
            }
            if !n.watches().wants_ble_scan(aetherion_mesh::util::now_ms()) {
                continue;
            }
            drop(n);
            let heard = aetherion_device::scan_adverts(Duration::from_secs(5)).await;
            let Some(n) = node.upgrade() else { break };
            if let Ok(list) = heard {
                let adverts: Vec<aetherion_mesh::sensors::Advert> = list.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect();
                n.ingest_adverts(adverts).await;
            }
        }
    });
}
