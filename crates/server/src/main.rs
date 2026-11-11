//! Aetherion cell HTTP server with durable state: the device allowlist and the
//! audit log persist to disk, and endpoints support operator enrollment and
//! revocation. For the proof this is plain HTTP; production moves to mTLS.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use aetherion_cell::{AuditLog, Cell, Decision, Device, DeviceRegistry, Policy, Procedure};
use aetherion_event::{SignedEvent, ThresholdRule};
use aetherion_infer::DeterministicInfer;
use axum::http::StatusCode;
use axum::{
    extract::State,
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

fn data_dir() -> PathBuf {
    std::env::var("AETHERION_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data"))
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

struct AppState {
    cell: Mutex<Cell<DeterministicInfer>>,
    persisted_audit: Mutex<usize>,
    registry_path: PathBuf,
    audit_path: PathBuf,
}

type Shared = Arc<AppState>;

#[derive(Deserialize)]
struct RevokeReq {
    device_id: String,
}

#[tokio::main]
async fn main() {
    let dir = data_dir();
    let registry_path = dir.join("devices.json");
    let audit_path = dir.join("audit.jsonl");

    let registry = load_registry(&registry_path);
    let audit_log = load_audit(&audit_path);
    let persisted = audit_log.entries.len();

    let state: Shared = Arc::new(AppState {
        cell: Mutex::new(build_cell(registry, audit_log)),
        persisted_audit: Mutex::new(persisted),
        registry_path,
        audit_path,
    });

    let app = Router::new()
        .route("/health", get(health))
        .route("/ingest", post(ingest))
        .route("/audit", get(audit))
        .route("/enroll", post(enroll))
        .route("/revoke", post(revoke))
        .route("/devices", get(devices))
        .layer(tower_http::cors::CorsLayer::permissive())
        .with_state(state);

    let addr = std::env::var("AETHERION_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("bind {addr}: {e}"));
    println!(
        "Aetherion cell listening on http://{addr} (data dir: {})",
        dir.display()
    );
    axum::serve(listener, app).await.expect("serve");
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

async fn ingest(
    State(state): State<Shared>,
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

async fn audit(State(state): State<Shared>) -> String {
    state.cell.lock().expect("cell lock").audit_log().to_json_lines()
}

async fn devices(State(state): State<Shared>) -> Json<Vec<Device>> {
    Json(state.cell.lock().expect("cell lock").devices().to_vec())
}

async fn enroll(
    State(state): State<Shared>,
    Json(device): Json<Device>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let mut cell = state.cell.lock().expect("cell lock");
    cell.register_device(device)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let json = serde_json::to_string_pretty(cell.devices()).expect("serialize registry");
    atomic_write(&state.registry_path, &json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "status": "enrolled" })))
}

async fn revoke(
    State(state): State<Shared>,
    Json(req): Json<RevokeReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let mut cell = state.cell.lock().expect("cell lock");
    cell.revoke_device(&req.device_id)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let json = serde_json::to_string_pretty(cell.devices()).expect("serialize registry");
    atomic_write(&state.registry_path, &json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "status": "revoked" })))
}
