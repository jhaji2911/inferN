//! Standalone AMP node: runs a node with local providers and serves both the
//! peer protocol and the control API on one port.

use aetherion_mesh::{Node, NodeConfig, OllamaProvider, OpenCodeProvider, Provider};
use std::{path::PathBuf, sync::Arc};

#[tokio::main]
async fn main() {
    let name = std::env::args().nth(1).unwrap_or_else(|| "aetherion".into());
    let data_dir = std::env::var("AETHERION_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("./node-data"));
    let port: u16 = std::env::var("AETHERION_MESH_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(7777);

    let mut cfg = NodeConfig::new(data_dir, name);
    cfg.port = port;

    let mut providers: Vec<Arc<dyn Provider>> = Vec::new();
    providers.push(Arc::new(OllamaProvider::from_env()));
    if let Some(opencode) = OpenCodeProvider::discover(&std::env::current_dir().unwrap_or_default()) {
        providers.push(Arc::new(opencode));
    }

    match Node::start(cfg, providers).await {
        Ok(node) => {
            println!(
                "Aetherion mesh node {} listening on :{} (control API at /state)",
                &node.id()[..8],
                node.port()
            );
            tokio::signal::ctrl_c().await.ok();
        }
        Err(e) => {
            eprintln!("failed to start node: {e}");
            std::process::exit(1);
        }
    }
}
