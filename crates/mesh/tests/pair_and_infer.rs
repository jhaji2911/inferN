//! End-to-end: two nodes pair over a one-time code, exchange capabilities over
//! the sealed channel, and share inference while the privacy policy is enforced.

use aetherion_mesh::{
    node::{AccessoryHello, InferRequest, NodeConfig},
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
            constraints: vec![], features: vec!["structured".into()],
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
        reasoning: false,
        privacy,
        strategy: Strategy::LocalFirst,
        retrieve: true,
        query: None,
        system: None,
        format: None,
        temperature: None,
        seed: None,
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
    assert!(err.message.contains("No model can answer this"), "got: {}", err.message);
}

/// The phone has its own small model; choosing the laptop or the laptop's model
/// must reach the laptop and never be answered by the phone instead.
#[tokio::test(flavor = "multi_thread")]
async fn phone_can_reach_the_laptops_model() {
    let nano: Arc<dyn Provider> = Arc::new(echo_provider("nano", Locality::OnDevice, 1));
    let ollama: Arc<dyn Provider> = Arc::new(echo_provider("ollama", Locality::OnDevice, 2));
    let laptop = node("laptop", vec![ollama]).await;
    let phone = node("phone", vec![nano]).await;

    let code = laptop.open_pairing().code;
    phone.pair_blocking(&[format!("127.0.0.1:{}", laptop.port())], &code).expect("pair");
    phone.refresh_now().await;

    let mut by_node = request(Privacy::Mesh);
    by_node.strategy = Strategy::Specific(laptop.id().to_string());
    let outcome = phone.infer(by_node).await.expect("run on the laptop");
    assert_eq!(outcome.served_by.provider_id, "ollama");

    // The same choice as the app's chat screen sends it.
    let from_ui: InferRequest = serde_json::from_value(serde_json::json!({
        "prompt": "hello", "privacy": "mesh", "strategy": { "specific": laptop.id() },
    }))
    .expect("parse");
    let outcome = phone.infer(from_ui).await.expect("run on the laptop from the UI");
    assert_eq!(outcome.served_by.provider_id, "ollama");

    let mut by_model = request(Privacy::Mesh);
    by_model.model = Some("ollama-model".into());
    let outcome = phone.infer(by_model).await.expect("the laptop's model");
    assert_eq!(outcome.served_by.provider_id, "ollama");

    let outcome = phone.infer(request(Privacy::Mesh)).await.expect("automatic");
    assert_eq!(outcome.served_by.provider_id, "nano", "automatic stays local first");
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

#[tokio::test(flavor = "multi_thread")]
async fn paired_nodes_replicate_the_source_library_and_ground_inference() {
    let nano: Arc<dyn Provider> = Arc::new(CallbackProvider::new(
        "nano",
        || ProviderInfo {
            id: "nano".into(),
            kind: "nano".into(),
            label: "nano".into(),
            models: vec!["nano-model".into()],
            locality: Locality::OnDevice,
            tier: 1,
            ready: true,
            detail: "test".into(),
            max_context_tokens: Some(4096),
            constraints: vec![], features: vec!["structured".into()],
        },
        // Echo the retrieved citations so the test can see what grounded the answer.
        |req| {
            Ok(GenerateResponse {
                text: req.context.iter().map(|c| c.title.clone()).collect::<Vec<_>>().join("|"),
                provider_id: "nano".into(),
                model: "nano-model".into(),
                latency_ms: 1,
            })
        },
    ));
    let phone = node("phone", vec![nano]).await;
    let desk = node("desk", vec![]).await;
    let code = phone.open_pairing().code;
    desk.pair_blocking(&[format!("127.0.0.1:{}", phone.port())], &code).expect("pair");
    // The responder learns the initiator's address from the pairing request.
    desk.refresh_now().await;
    phone.refresh_now().await;

    // Ingest on the desk; the next refresh on the phone pulls it.
    let manual = desk.knowledge().put("Cold chain", "file", "cold-chain.md", "If the cold room exceeds 4 °C, inspect the compressor.", "desk").unwrap();
    phone.knowledge().put("Valves", "note", "note", "Check irrigation valves weekly.", "phone").unwrap();
    phone.refresh_now().await;
    desk.refresh_now().await;
    assert_eq!(phone.knowledge().digest(), desk.knowledge().digest());
    assert_eq!(phone.knowledge().list().len(), 2);

    // A question asked on the desk is answered by the phone's model, grounded
    // in a passage retrieved from the desk's own replica.
    let outcome = desk.infer(request(Privacy::Mesh)).await;
    assert!(outcome.is_ok());
    let mut grounded = request(Privacy::Mesh);
    grounded.prompt = "What should I inspect when the cold room is too warm?".into();
    let outcome = desk.infer(grounded.clone()).await.expect("served by the phone");
    assert_eq!(outcome.text, "cold-chain.md");
    grounded.retrieve = false;
    assert_eq!(desk.infer(grounded).await.expect("served").text, "");

    // A deletion on the phone removes the source from the desk too.
    assert!(phone.knowledge().remove(&manual.id).unwrap());
    desk.refresh_now().await;
    assert!(desk.knowledge().get(&manual.id).is_none());
    assert_eq!(phone.knowledge().digest(), desk.knowledge().digest());
    let snapshot = desk.snapshot();
    assert_eq!(snapshot.knowledge.sources, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn tapping_a_device_shows_its_code_there_and_the_code_pairs_them() {
    let a = node("tap-a", vec![]).await;
    let b = node("tap-b", vec![]).await;
    let addrs = vec![format!("127.0.0.1:{}", b.port())];
    assert!(b.snapshot().me.pairing.is_none());

    let asker = a.clone();
    let target = addrs.clone();
    let (name, id) = tokio::task::spawn_blocking(move || asker.request_pairing_blocking(&target)).await.unwrap().expect("request");
    assert_eq!((name.as_str(), id.as_str()), ("tap-b", b.id()));

    // The code is shown on the tapped device, along with who is asking.
    let shown = b.snapshot();
    let code = shown.me.pairing.expect("window opened by the request").code;
    assert_eq!(shown.pair_requests.len(), 1);
    assert_eq!(shown.pair_requests[0].name, "tap-a");
    // A second tap straight away is refused, so a neighbour cannot spam it.
    let again = a.clone();
    let target = addrs.clone();
    assert!(tokio::task::spawn_blocking(move || again.request_pairing_blocking(&target)).await.unwrap().is_err());

    a.pair_blocking(&addrs, &code).expect("pairs with the displayed code");
    assert!(b.snapshot().pair_requests.is_empty());
    assert!(b.snapshot().me.pairing.is_none());
}

fn plain_provider(id: &'static str, features: Vec<String>, answer: &'static str, calls: Arc<AtomicU64>) -> Arc<dyn Provider> {
    Arc::new(CallbackProvider::new(
        id,
        move || ProviderInfo {
            id: id.into(), kind: id.into(), label: id.into(), models: vec![format!("{id}-model")], locality: Locality::OnDevice,
            tier: 1, ready: true, detail: "test".into(), max_context_tokens: Some(8192), constraints: vec![], features: features.clone(),
        },
        move |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(GenerateResponse { text: answer.into(), provider_id: id.into(), model: format!("{id}-model"), latency_ms: 1 })
        },
    ))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_must_prove_it_can_produce_checked_json() {
    let good = Arc::new(AtomicU64::new(0));
    let bad = Arc::new(AtomicU64::new(0));
    let capable = plain_provider("capable", vec![], r#"{"category":"leak","count":2,"summary":"Seals torn, oil leak."}"#, good.clone());
    let chatty = plain_provider("chatty", vec![], "Sure! There are two torn seals and an oil leak.", bad.clone());
    let wrong = plain_provider("wrong", vec![], r#"{"category":"leak","count":7,"summary":"x"}"#, Arc::new(AtomicU64::new(0)));
    let handheld = node("handheld", vec![capable, chatty, wrong]).await;

    // Nothing has been proven yet, so none of them is trusted with a schema.
    assert!(handheld.local_infos().iter().all(|i| !i.features.iter().any(|f| f == "structured")));
    handheld.verify_pending();
    let by_id = |id: &str| handheld.checks().into_iter().find(|c| c.provider_id == id).unwrap();
    assert!(by_id("capable").structured && by_id("capable").definitive);
    assert!(!by_id("chatty").structured && !by_id("chatty").detail.is_empty());
    assert!(!by_id("wrong").structured && by_id("wrong").detail.contains("counted 7"));
    assert_eq!(bad.load(Ordering::SeqCst), 3, "a failing model gets three tries, no more");

    let infos = handheld.local_infos();
    let has = |id: &str| infos.iter().find(|i| i.id == id).unwrap().features.iter().any(|f| f == "structured");
    assert!(has("capable") && !has("chatty") && !has("wrong"));
    assert!(infos.iter().find(|i| i.id == "chatty").unwrap().constraints.iter().any(|c| c.contains("failed the JSON check")));
    // Checked once is enough; the next sweep does not ask again.
    handheld.verify_pending();
    assert_eq!(good.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paired_device_is_reached_again_at_a_new_address() {
    let b = node("b", vec![]).await;
    let a = node("a", vec![]).await;
    let code = b.open_pairing().code;
    a.pair_blocking(&[format!("127.0.0.1:{}", b.port())], &code).expect("pairing");

    // Like a phone that started its own hotspot: a dead address first, then the
    // working one. The device answers at the working one and stays paired.
    let (a2, b_id, port) = (a.clone(), b.id().to_string(), b.port());
    let online = tokio::task::spawn_blocking(move || a2.add_peer_addrs(&b_id, &["127.0.0.1:1".into(), format!("127.0.0.1:{port}")]))
        .await
        .unwrap()
        .expect("known device");
    assert!(online);

    let a3 = a.clone();
    let unknown = tokio::task::spawn_blocking(move || a3.add_peer_addrs("not-a-peer", &["127.0.0.1:9".into()])).await.unwrap();
    assert!(unknown.is_err());
    let (a4, b_id) = (a.clone(), b.id().to_string());
    let garbage = tokio::task::spawn_blocking(move || a4.add_peer_addrs(&b_id, &["hello".into()])).await.unwrap();
    assert!(garbage.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renamed_device_and_its_watch_show_up_on_paired_devices() {
    let start = |dir: std::path::PathBuf, name: &'static str| async move {
        let mut cfg = NodeConfig::new(dir, name);
        cfg.discovery = false;
        cfg.port = 0;
        cfg.refresh_every = std::time::Duration::from_secs(600);
        Node::start(cfg, vec![]).await.expect("start node")
    };
    let dir = std::env::temp_dir().join(format!("amp-test-{}-renamed", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let phone = start(dir.clone(), "phone").await;
    let mac = node("mac", vec![]).await;
    let code = phone.open_pairing().code;
    mac.pair_blocking(&[format!("127.0.0.1:{}", phone.port())], &code).expect("pair");
    assert_eq!(mac.snapshot().peers[0].name, "phone");

    phone.shutdown();
    let phone = start(dir, "Asha's Pixel").await;
    phone.accessory_seen(AccessoryHello { id: "w1".into(), name: "Amazfit Active 2".into(), kind: "watch".into() });
    phone.accessory_seen(AccessoryHello { id: "w1".into(), name: "Amazfit Active 2".into(), kind: "watch".into() });
    let (m, id, port) = (mac.clone(), phone.id().to_string(), phone.port());
    let online = tokio::task::spawn_blocking(move || m.add_peer_addrs(&id, &[format!("127.0.0.1:{port}")])).await.unwrap();
    assert!(online.expect("known device"));

    let seen = mac.snapshot();
    assert_eq!(seen.peers[0].name, "Asha's Pixel");
    assert_eq!(seen.peers[0].platform, std::env::consts::OS);
    assert_eq!(seen.accessories.len(), 1, "one watch, however often it says hello");
    assert_eq!((seen.accessories[0].accessory.name.as_str(), seen.accessories[0].via.as_str()), ("Amazfit Active 2", "Asha's Pixel"));
    let json = serde_json::to_value(&seen).unwrap();
    assert_eq!(json["accessories"][0]["name"], "Amazfit Active 2", "flat, as the app reads it");
}
