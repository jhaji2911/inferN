//! Aetherion cell: HTTP server with durable state, plus an embedded mesh node.
//!
//! A library so it can run inside the desktop app (started and stopped with a
//! switch) as well as from the `aetherion-server` binary.
//!
//! The cell serves the device/audit API, and nests the mesh control API under
//! `/mesh` so one process exposes both the operational picture and shared
//! inference. The mesh peer protocol listens on its own port, advertised via
//! mDNS.

use std::fs;
use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use aetherion_cell::{AuditLog, Cell, Decision, Device, DeviceRegistry, Policy, Procedure};
use aetherion_event::{SignedEvent, ThresholdRule};
use aetherion_infer::DeterministicInfer;
use aetherion_mesh::{local_only, node::control_router, Node, NodeConfig, OllamaProvider, OpenCodeProvider, Provider};
use axum::http::StatusCode;
use axum::{
    extract::{FromRef, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_millis() as u64
}

/// The data directory from `AETHERION_DATA_DIR`, or `./data`.
pub fn data_dir_from_env() -> PathBuf {
    std::env::var("AETHERION_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data"))
}

/// This machine only. The API has no login, so opening it to the network is an
/// explicit choice (`AETHERION_ADDR=0.0.0.0:8080`). Paired devices don't need
/// it: they use the sealed mesh port.
pub const DEFAULT_ADDR: &str = "127.0.0.1:8080";

#[derive(Debug, Clone)]
pub struct CellConfig {
    pub data_dir: PathBuf,
    /// Where the cell's HTTP API listens (the mesh peer port is separate).
    pub addr: String,
    pub name: String,
    /// Where to look for an OpenCode project; also the working directory hint.
    pub workdir: PathBuf,
}

impl CellConfig {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            addr: DEFAULT_ADDR.into(),
            name: "aetherion-cell".into(),
            workdir: std::env::current_dir().unwrap_or_default(),
        }
    }
}

/// A running cell. Dropping it does not stop it; call `stop`.
pub struct RunningCell {
    pub node: Arc<Node>,
    pub addr: SocketAddr,
    pub data_dir: PathBuf,
    server: tokio::task::JoinHandle<()>,
}

impl RunningCell {
    /// Close both ports and stop the mesh node. Open event streams end, so
    /// every client sees the server go away.
    pub fn stop(self) {
        self.server.abort();
        self.node.shutdown();
    }
}

fn atomic_write(path: &PathBuf, contents: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, contents)?;
    fs::rename(&tmp, path)
}

fn load_registry(path: &PathBuf) -> DeviceRegistry {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn load_audit(path: &PathBuf) -> AuditLog {
    fs::read_to_string(path)
        .ok()
        .map(|s| AuditLog::from_json_lines(&s))
        .unwrap_or_default()
}

fn build_cell(registry: DeviceRegistry, audit: AuditLog) -> Cell<DeterministicInfer> {
    let procedure = Procedure {
        id: "cold-chain-high-temp".into(),
        title: "Cold-chain high temperature".into(),
        body: "If a refrigerated zone exceeds 4.0 °C, notify the operator and schedule inspection."
            .into(),
        rule: ThresholdRule {
            kind: "temperature".into(),
            above: 4.0,
        },
        allowed_action: "notify-operator".into(),
    };
    let policy = Policy {
        allowlisted_actions: vec!["notify-operator".into()],
    };
    let mut cell = Cell::new(vec![procedure], policy, DeterministicInfer, registry);
    cell.restore_audit(audit);
    cell
}

#[derive(Clone)]
struct AppState {
    cell: Arc<Mutex<Cell<DeterministicInfer>>>,
    persisted_audit: Arc<Mutex<usize>>,
    registry_path: PathBuf,
    audit_path: PathBuf,
    node: Arc<Node>,
}

impl FromRef<AppState> for Arc<Node> {
    fn from_ref(state: &AppState) -> Self {
        state.node.clone()
    }
}


#[derive(Deserialize)]
struct RevokeReq {
    device_id: String,
}

/// Start the cell and its mesh node. Fails, without starting anything, if the
/// cell's port is already taken.
pub async fn start(config: CellConfig) -> Result<RunningCell, String> {
    let dir = config.data_dir.clone();
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create the data folder {}: {e}", dir.display()))?;
    // Bind first: if another cell already owns the port, stop before touching
    // the mesh port or the data.
    let listener = tokio::net::TcpListener::bind(&config.addr).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            format!("{} is already in use; another Aetherion server is probably running", config.addr)
        } else {
            format!("cannot listen on {}: {e}", config.addr)
        }
    })?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let registry_path = dir.join("devices.json");
    let audit_path = dir.join("audit.jsonl");

    let registry = load_registry(&registry_path);
    let audit_log = load_audit(&audit_path);
    let persisted = audit_log.entries.len();

    let cell = Arc::new(Mutex::new(build_cell(registry, audit_log)));

    let mut providers: Vec<Arc<dyn Provider>> = vec![Arc::new(OllamaProvider::from_env())];
    if let Some(opencode) = OpenCodeProvider::discover(&config.workdir) {
        providers.push(Arc::new(opencode));
    }
    let node = Node::start(NodeConfig::new(dir.join("mesh"), config.name.clone()), providers).await?;
    // The library used to be one file owned by the cell; it now lives in the
    // node's replicated store.
    let imported = node.knowledge().import_legacy(&dir.join("knowledge").join("sources.json"), node.name());
    if imported > 0 {
        println!("Imported {imported} source(s) into the replicated library");
    }

    let state = AppState {
        cell,
        persisted_audit: Arc::new(Mutex::new(persisted)),
        registry_path,
        audit_path,
        node: node.clone(),
    };

    let app = Router::new()
        .route("/health", get(health))
        .route("/ingest", post(ingest))
        .route("/audit", get(audit))
        .route("/enroll", post(enroll))
        .route("/revoke", post(revoke))
        .route("/devices", get(devices))
        .nest("/mesh", control_router())
        // Same library API as /mesh/knowledge, kept at the short path for scripts.
        .nest("/knowledge", aetherion_mesh::knowledge_api::router())
        // CORS sits outside so the app's preflight requests are answered.
        .layer(axum::middleware::from_fn_with_state(!addr.ip().is_loopback(), local_only::guard))
        .layer(local_only::cors())
        .with_state(state);

    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    Ok(RunningCell { node, addr, data_dir: dir, server })
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

async fn ingest(
    State(state): State<AppState>,
    Json(event): Json<SignedEvent>,
) -> Json<Decision> {
    let mut cell = state.cell.lock().expect("cell lock");
    cell.set_clock(now_ms());
    let decision = cell.process(&event);

    // Persist any new audit entries.
    let mut persisted = state.persisted_audit.lock().expect("persisted lock");
    let entries = &cell.audit_log().entries;
    if entries.len() > *persisted {
        let lines: Vec<String> = entries[*persisted..]
            .iter()
            .map(|e| serde_json::to_string(e).expect("serialize audit entry"))
            .collect();
        let mut text = lines.join("\n");
        text.push('\n');
        if let Some(parent) = state.audit_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&state.audit_path)
        {
            let _ = f.write_all(text.as_bytes());
        }
        *persisted = entries.len();
    }
    Json(decision)
}

async fn audit(State(state): State<AppState>) -> String {
    state.cell.lock().expect("cell lock").audit_log().to_json_lines()
}

async fn devices(State(state): State<AppState>) -> Json<Vec<Device>> {
    Json(state.cell.lock().expect("cell lock").devices().to_vec())
}

async fn enroll(
    State(state): State<AppState>,
    Json(device): Json<Device>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let mut cell = state.cell.lock().expect("cell lock");
    cell.register_device(device)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let json = serde_json::to_string_pretty(cell.devices()).expect("serialize registry");
    atomic_write(&state.registry_path, &json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "status": "enrolled" })))
}

async fn revoke(
    State(state): State<AppState>,
    Json(req): Json<RevokeReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let mut cell = state.cell.lock().expect("cell lock");
    cell.revoke_device(&req.device_id)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let json = serde_json::to_string_pretty(cell.devices()).expect("serialize registry");
    atomic_write(&state.registry_path, &json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "status": "revoked" })))
}
