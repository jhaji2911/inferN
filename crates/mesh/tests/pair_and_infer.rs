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

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_runs_through_the_mesh_once_and_then_replays() {
    let calls = Arc::new(AtomicU64::new(0));
    let counter = calls.clone();
    let model: Arc<dyn Provider> = Arc::new(CallbackProvider::new(
        "nano",
        || ProviderInfo {
            id: "nano".into(), kind: "nano".into(), label: "nano".into(), models: vec!["nano-model".into()],
            locality: Locality::OnDevice, tier: 1, ready: true, detail: "test".into(), max_context_tokens: Some(8192), constraints: vec![], features: vec!["structured".into()],
        },
        move |req| {
            counter.fetch_add(1, Ordering::SeqCst);
            // The workflow demands greedy decoding and a schema; check both arrived.
            assert_eq!(req.temperature, Some(0.0));
            assert!(req.format.is_some() && req.seed.is_some());
            Ok(GenerateResponse {
                text: r#"{"corrective_actions":["Check door seals"],"log_entry":"Logged."}"#.into(),
                provider_id: "nano".into(), model: "nano-model".into(), latency_ms: 1,
            })
        },
    ));
    let desk = node("wf", vec![model]).await;
    desk.knowledge().put("Cold chain", "file", "cold.md", "Check the door seals when the cold room is warm.", "t").unwrap();
    let input = serde_json::json!({"temp_c": 6.5, "minutes_above_limit": 20, "product": "dairy"});

    let first = desk.run_workflow("cold-chain-triage", input.clone(), false).await.expect("run");
    assert_eq!(first.output["severity"], "warning");
    assert_eq!(first.output["corrective_actions"], serde_json::json!(["Check door seals"]));
    assert_eq!(first.output["sources"], serde_json::json!(["cold.md"]));
    assert!(!first.cached);

    let replay = desk.run_workflow("cold-chain-triage", input.clone(), false).await.expect("replay");
    assert!(replay.cached);
    assert_eq!((replay.output_hash.clone(), calls.load(Ordering::SeqCst)), (first.output_hash.clone(), 1));

    // Running again on purpose reproduces the same answer.
    let fresh = desk.run_workflow("cold-chain-triage", input, true).await.expect("fresh");
    assert!(!fresh.cached && fresh.output_hash == first.output_hash);
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // A reading inside the limit needs no model at all.
    let fine = desk.run_workflow("cold-chain-triage", serde_json::json!({"temp_c": 2}), false).await.unwrap();
    assert_eq!(fine.output["severity"], "ok");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert!(desk.run_workflow("cold-chain-triage", serde_json::json!({"temp_c": "hot"}), false).await.is_err());

    // The same node analyses its library through the document-abstract workflow.
    assert_eq!(desk.analyse_library(false), 1);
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
async fn a_model_must_prove_it_can_produce_checked_json_before_analysis_uses_it() {
    let good = Arc::new(AtomicU64::new(0));
    let bad = Arc::new(AtomicU64::new(0));
    let capable = plain_provider("capable", vec![], r#"{"category":"leak","count":2,"summary":"Seals torn, oil leak."}"#, good.clone());
    let chatty = plain_provider("chatty", vec![], "Sure! There are two torn seals and an oil leak.", bad.clone());
    let wrong = plain_provider("wrong", vec![], r#"{"category":"leak","count":7,"summary":"x"}"#, Arc::new(AtomicU64::new(0)));
    let handheld = node("handheld", vec![capable, chatty, wrong]).await;

    // Nothing has been proven yet, so none of them is trusted with a schema.
    assert!(handheld.local_infos().iter().all(|i| !i.features.iter().any(|f| f == "structured")));
    let analysis = handheld.run_workflow("document-abstract", serde_json::json!({"title": "t", "text": "x"}), false).await;
    assert!(analysis.unwrap_err().contains("fixed format"), "an unproven model is refused");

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
async fn a_phone_hands_analysis_to_a_paired_device_whose_model_is_capable() {
    let phone_calls = Arc::new(AtomicU64::new(0));
    let desk_calls = Arc::new(AtomicU64::new(0));
    let weak = plain_provider("nano", vec![], "not json at all", phone_calls.clone());
    let strong = plain_provider("ollama", vec!["structured".into()], r#"{"summary":"Keeps the cooler cold.","topics":["cooling"],"terms":[],"questions":["How is it kept cold?"]}"#, desk_calls.clone());
    let phone = node("handheld-2", vec![weak]).await;
    let desk = node("desk-2", vec![strong]).await;
    let code = desk.open_pairing().code;
    phone.pair_blocking(&[format!("127.0.0.1:{}", desk.port())], &code).expect("pair");
    desk.refresh_now().await;
    phone.refresh_now().await;
    phone.knowledge().put("Cooler", "note", "note", "The cooler is kept cold by a compressor.", "phone").unwrap();

    assert_eq!(phone.analyse_library(false), 1);
    // The analysis finishes in the background; wait for it.
    for _ in 0..100 {
        if !phone.analysis_status().running {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let status = phone.analysis_status();
    assert_eq!((status.done, status.failed), (1, 0), "{status:?}");
    assert_eq!(desk_calls.load(Ordering::SeqCst), 1, "the desk's model did the work");
    assert_eq!(phone_calls.load(Ordering::SeqCst), 0, "the phone's own model was never asked");
    let analysed = phone.knowledge().list().remove(0).abstraction.expect("analysis stored");
    assert!(analysed.model.contains("desk-2"), "{}", analysed.model);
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
async fn a_watch_alerts_paired_devices_and_one_acknowledgement_clears_it_everywhere() {
    use aetherion_mesh::watch::{Status, Watch};
    let watcher = node("watcher", vec![]).await;
    let nurse = node("nurse", vec![]).await;
    let code = nurse.open_pairing().code;
    watcher.pair_blocking(&[format!("127.0.0.1:{}", nurse.port())], &code).expect("pairing");
    watcher.refresh_now().await;
    nurse.refresh_now().await;

    let fridge = watcher
        .watches()
        .put(Watch { name: "Vaccine fridge".into(), zone: "Store room".into(), max: Some(8.0), min: Some(2.0), sustain_minutes: 0, workflow: None, ..Watch::default() }, 0)
        .unwrap();

    // Normal: the rules stop it, nothing else runs.
    let normal = watcher.watch_value(&fridge.id, 4.5, 1.0, "test").await.unwrap();
    assert_eq!(normal.status, Status::Normal);
    assert_eq!(normal.steps.len(), 2, "{:?}", normal.steps);

    // Out of range: no model here, no workflow, so it alerts on the rules.
    let breach = watcher.watch_value(&fridge.id, 9.2, 1.0, "test").await.unwrap();
    assert_eq!(breach.status, Status::Alert, "{:?}", breach.steps);
    let people = breach.steps.iter().find(|s| s.level == 4).expect("people step");
    assert!(people.detail.contains("1 paired device"), "{}", people.detail);
    let alert_id = breach.alert_id.clone().expect("alert id");
    assert!(nurse.watches().alerts().iter().any(|a| a.id == alert_id && a.acked_at.is_none()));

    // The nurse acknowledges on their device; the watcher hears it.
    nurse.ack_alert(&alert_id).expect("ack");
    let mut cleared = false;
    for _ in 0..40 {
        if watcher.watches().alerts().iter().any(|a| a.id == alert_id && a.acked_by.as_deref() == Some("nurse")) {
            cleared = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(cleared, "the watcher should learn of the acknowledgement");

    // The nurse's device sees what the watcher is watching, and its value.
    nurse.refresh_now().await;
    let seen = nurse.snapshot().peers.into_iter().find(|p| p.node_id == watcher.id()).expect("watcher peer").watches;
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].name, "Vaccine fridge");
    assert_eq!(seen[0].value, Some(9.2));
    assert_eq!(seen[0].status, Some(Status::Alert));

    // Still warm, but someone is on it: no second alert.
    let after = watcher.watch_value(&fridge.id, 9.4, 1.0, "test").await.unwrap();
    assert_eq!(after.status, Status::Alert);
    assert!(after.alert_id.is_none());
    assert_eq!(watcher.watches().alerts().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn watches_read_network_and_bluetooth_sensors() {
    use aetherion_mesh::sensors::{bthome_payload, Advert};
    use aetherion_mesh::watch::{Source, Status, Watch};
    use std::io::{BufRead, BufReader, Write};

    // A stand-in Home Assistant: answers only with the right token.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut authorized = false;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                authorized |= line.to_ascii_lowercase().starts_with("authorization: bearer ha-token");
            }
            let (status, body) = if authorized { ("200 OK", r#"{"entity_id":"sensor.fridge","state":"9.4","attributes":{"unit_of_measurement":"°C"}}"#) } else { ("401 Unauthorized", "{}") };
            let mut out = stream;
            let _ = write!(out, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });

    let node = node("site", vec![]).await;
    let url = format!("http://127.0.0.1:{port}/api/states/sensor.fridge");
    let fridge = node
        .watches()
        .put(Watch { name: "Fridge".into(), max: Some(8.0), sustain_minutes: 0, workflow: None, source: Source::Http { url, path: "state".into(), token: Some("ha-token".into()) }, ..Watch::default() }, 0)
        .unwrap();
    node.check_watches();
    let mut read = None;
    for _ in 0..60 {
        if let Some(latest) = node.watches().list().into_iter().find(|w| w.watch.id == fridge.id).and_then(|w| w.latest) {
            read = Some(latest);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let read = read.expect("a network reading");
    assert_eq!(read.value, Some(9.4));
    assert!(read.source.starts_with("network · 127.0.0.1"), "{}", read.source);
    let view = node.watches().list().into_iter().find(|w| w.watch.id == fridge.id).unwrap();
    assert_eq!(view.assessment.unwrap().status, Status::Alert, "9.4 °C over an 8 °C limit");

    // A Bluetooth thermometer broadcasting BTHome.
    let probe = node
        .watches()
        .put(Watch { name: "Freezer".into(), min: Some(-25.0), max: Some(-15.0), source: Source::Ble { sensor: "AA:BB:CC".into(), label: None }, ..Watch::default() }, 0)
        .unwrap();
    assert!(node.watches().wants_ble_scan(0));
    let payload: String = bthome_payload(-18.5, 90, 1).iter().map(|b| format!("{b:02x}")).collect();
    let advert = Advert {
        id: "AA:BB:CC".into(),
        name: Some("probe".into()),
        rssi: Some(-58),
        service_data: [("0000fcd2-0000-1000-8000-00805f9b34fb".to_string(), payload)].into_iter().collect(),
        ..Advert::default()
    };
    let noise = Advert { id: "other".into(), ..Advert::default() };
    assert_eq!(node.ingest_adverts(vec![advert, noise]).await, 1);
    let view = node.watches().list().into_iter().find(|w| w.watch.id == probe.id).unwrap();
    assert_eq!(view.latest.as_ref().and_then(|r| r.value), Some(-18.5));
    assert_eq!(view.assessment.unwrap().status, Status::Normal);
    // The same sensor under a new address (a phone restarting its broadcast) is found by name.
    let named = node
        .watches()
        .put(Watch { name: "By name".into(), interval_s: 5, source: Source::Ble { sensor: "old-address".into(), label: Some("probe".into()) }, ..Watch::default() }, 0)
        .unwrap();
    let payload: String = bthome_payload(5.5, 90, 2).iter().map(|b| format!("{b:02x}")).collect();
    let moved = Advert { id: "new-address".into(), name: Some("probe ".into()), service_data: [("0000fcd2-0000-1000-8000-00805f9b34fb".to_string(), payload)].into_iter().collect(), ..Advert::default() };
    node.ingest_adverts(vec![moved]).await;
    let view = node.watches().list().into_iter().find(|w| w.watch.id == named.id).unwrap();
    assert_eq!(view.latest.and_then(|r| r.value), Some(5.5));

    let nearby = node.watches().nearby_sensors(aetherion_mesh::util::now_ms());
    assert_eq!(nearby.len(), 2, "the old and the new address");
    assert!(nearby.iter().all(|(r, _)| r.format == "bthome"));
}
