//! Run limit extraction on real manuals with the local Ollama model.
//!
//!   cargo run -p aetherion-mesh --example limits_eval -- manual.pdf ...
use aetherion_mesh::{ingest, Node, NodeConfig, OllamaProvider, Provider};
use std::{sync::Arc, time::Instant};

#[tokio::main]
async fn main() {
    let dir = std::env::temp_dir().join(format!("limits-eval-{}", std::process::id()));
    let mut cfg = NodeConfig::new(dir, "eval");
    cfg.discovery = false;
    cfg.port = 0;
    let ollama: Arc<dyn Provider> = Arc::new(OllamaProvider::from_env());
    let node = Node::start(cfg, vec![ollama]).await.expect("start node");

    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).expect("read");
        let text = ingest::tidy(&ingest::document_text(&path, &bytes).expect("extract"));
        let name = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().to_string();
        let source = node.knowledge().put(&name, "file", &name, &text, "eval").expect("store");
        let started = Instant::now();
        let excerpts = aetherion_mesh::limits::excerpts(&text).len();
        match node.suggest_limits(&source.id).await {
            Ok(limits) => {
                println!("=== {name}: {excerpts} excerpts, {} limits, {:.1}s", limits.len(), started.elapsed().as_secs_f32());
                for l in limits {
                    let show = |v: Option<f64>| v.map_or("—".into(), |v| format!("{v}"));
                    let unit = if l.kind == "humidity" { "%" } else { "°C" };
                    println!("  {:<28} {:>6} .. {:<6} {unit:<3} « {} »", l.subject, show(l.min), show(l.max), l.basis.quote.chars().take(90).collect::<String>());
                }
            }
            Err(e) => println!("=== {name}: failed: {e}"),
        }
    }
    drop(node);
}
