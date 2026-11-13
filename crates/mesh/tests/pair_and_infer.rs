//! End-to-end: two nodes pair over a one-time code, exchange capabilities over
//! the sealed channel, and share inference while the privacy policy is enforced.

use aetherion_mesh::{
    node::{InferRequest, NodeConfig},
    protocol::{GenerateResponse, Locality, Privacy, ProviderInfo},
    CallbackProvider, Node, Provider, Strategy,
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

static DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

fn echo_provider(id: &'static str, locality: Locality, tier: u8) -> CallbackProvider {
    CallbackProvider::new(
        id,
        move || ProviderInfo {
            id: id.into(),
            kind: id.into(),
            label: id.into(),
            models: vec![format!("{id}-model")],
            locality,
            tier,
            ready: true,
            detail: "test".into(),
            max_context_tokens: Some(4096),
            constraints: vec![],
        },
        move |req| {
            Ok(GenerateResponse {
                text: format!("echo({id}):{}", req.prompt),
                provider_id: id.into(),
                model: format!("{id}-model"),
                latency_ms: 1,
            })
        },
    )
}

async fn node(name: &str, providers: Vec<Arc<dyn Provider>>) -> Arc<Node> {
    let unique = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "amp-test-{}-{}-{}",
        std::process::id(),
        name,
        unique
    ));
    let mut cfg = NodeConfig::new(dir, name);
    cfg.discovery = false;
    cfg.port = 0;
    cfg.refresh_every = std::time::Duration::from_secs(600); // no background churn
    Node::start(cfg, providers).await.expect("start node")
}

fn request(privacy: Privacy) -> InferRequest {
    InferRequest {
        prompt: "hello".into(),
        context: vec![],
        model: None,
        max_output_tokens: None,
        privacy,
        strategy: Strategy::LocalFirst,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_nodes_pair_and_share_inference() {
    let nano: Arc<dyn Provider> = Arc::new(echo_provider("nano", Locality::OnDevice, 1));
    let b = node("b", vec![nano]).await;
    let a = node("a", vec![]).await;

    let code = b.open_pairing().code;
    let peer = a
        .pair_blocking(&[format!("127.0.0.1:{}", b.port())], &code)
        .expect("pairing should succeed");
    assert_eq!(peer.node_id, b.id());

    a.refresh_now().await;

    // privacy=Mesh reaches the peer's on-device provider.
    let outcome = a.infer(request(Privacy::Mesh)).await.expect("mesh inference");
    assert_eq!(outcome.served_by.provider_id, "nano");
    assert!(outcome.served_by.remote);
    assert!(outcome.text.contains("echo(nano)"));

    // privacy=Device must not leave this device.
    let err = a
        .infer(request(Privacy::Device))
        .await
        .expect_err("device privacy must not use a peer");
    assert!(err.message.contains("No eligible provider"), "got: {}", err.message);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_code_cannot_pair() {
    let nano: Arc<dyn Provider> = Arc::new(echo_provider("nano", Locality::OnDevice, 1));
    let b = node("b", vec![nano]).await;
    let a = node("a", vec![]).await;

    b.open_pairing();
    let err = a
        .pair_blocking(&[format!("127.0.0.1:{}", b.port())], "000000")
        .unwrap_err();
    assert!(err.contains("rejected"), "got: {err}");
    // Neither side should trust the other.
    assert!(a.snapshot().peers.is_empty());
    assert!(b.snapshot().peers.is_empty());
}
