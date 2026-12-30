//! Aetherion cell: HTTP server with durable state, plus an embedded mesh node.
//!
//! A library so it can run inside the desktop app (started and stopped with a
//! switch) as well as from the `aetherion-server` binary.
//!
//! It nests the mesh control API under `/mesh`. The mesh peer protocol listens
//! on its own port, advertised via mDNS.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use aetherion_mesh::{local_only, node::control_router, Node, NodeConfig, OllamaProvider, Provider};
use axum::{routing::get, Json, Router};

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

/// What the owner calls this computer, as other devices should show it.
pub fn computer_name() -> String {
    let run = |program: &str, args: &[&str]| {
        let output = std::process::Command::new(program).args(args).output().ok()?;
        let name = String::from_utf8(output.stdout).ok()?.trim().to_string();
        (output.status.success() && !name.is_empty()).then_some(name)
    };
    let name = if cfg!(target_os = "macos") {
        run("/usr/sbin/scutil", &["--get", "ComputerName"])
    } else {
        run("hostname", &[])
    };
    name.unwrap_or_else(|| "Computer".into())
}

#[derive(Debug, Clone)]
pub struct CellConfig {
    pub data_dir: PathBuf,
    /// Where the cell's HTTP API listens (the mesh peer port is separate).
    pub addr: String,
    pub name: String,
}

impl CellConfig {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            addr: DEFAULT_ADDR.into(),
            name: computer_name(),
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
    let providers: Vec<Arc<dyn Provider>> = vec![Arc::new(OllamaProvider::from_env())];
    let node = Node::start(NodeConfig::new(dir.join("mesh"), config.name.clone()), providers).await?;
    // The library used to be one file owned by the cell; it now lives in the
    // node's replicated store.
    let imported = node.knowledge().import_legacy(&dir.join("knowledge").join("sources.json"), node.name());
    if imported > 0 {
        println!("Imported {imported} source(s) into the replicated library");
    }

    let app = Router::new()
        .route("/health", get(health))
        .nest("/mesh", control_router())
        // Same library API as /mesh/knowledge, kept at the short path for scripts.
        .nest("/knowledge", aetherion_mesh::knowledge_api::router())
        // CORS sits outside so the app's preflight requests are answered.
        .layer(axum::middleware::from_fn_with_state(!addr.ip().is_loopback(), local_only::guard))
        .layer(local_only::cors())
        .with_state(node.clone());

    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    Ok(RunningCell { node, addr, data_dir: dir, server })
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}
