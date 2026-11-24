//! Webhooks end to end: a local receiver gets signed events for an alert's
//! life (raised, unanswered, answered), and a paired device is followed up.

use aetherion_mesh::{
    hooks::{self, Hook},
    node::NodeConfig,
    watch::{Source, Watch},
    Node,
};
use axum::{body::Bytes, extract::State, http::HeaderMap, routing::post, Router};
use std::sync::{atomic::{AtomicU64, Ordering}, Arc, Mutex};
use std::time::Duration;

static N: AtomicU64 = AtomicU64::new(0);

type Got = Arc<Mutex<Vec<(String, String, String)>>>; // (event, signature, body)

async fn receiver() -> (String, Got) {
    let got: Got = Arc::default();
    let app = Router::new()
        .route("/hook", post(|State(got): State<Got>, headers: HeaderMap, body: Bytes| async move {
            let h = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
            got.lock().unwrap().push((h("x-infern-event"), h("x-infern-signature"), String::from_utf8_lossy(&body).into()));
            "ok"
        }))
        .with_state(got.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, got)
}

async fn node(name: &str, escalate_after: Duration) -> Arc<Node> {
    let dir = std::env::temp_dir().join(format!("amp-test-{}-{name}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let mut cfg = NodeConfig::new(dir, name);
    cfg.discovery = false;
    cfg.port = 0;
    cfg.refresh_every = Duration::from_secs(600);
    cfg.escalate_after = escalate_after;
    Node::start(cfg, vec![]).await.expect("start node")
}

async fn wait_for(got: &Got, kind: &str) -> (String, String) {
    for _ in 0..100 {
        if let Some((_, sig, body)) = got.lock().unwrap().iter().find(|(k, _, _)| k == kind) {
            return (sig.clone(), body.clone());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no {kind} delivered; got {:?}", got.lock().unwrap().iter().map(|g| g.0.clone()).collect::<Vec<_>>());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_alert_reaches_webhooks_and_paired_devices() {
    let (url, got) = receiver().await;
    let hub = node("hub", Duration::from_millis(300)).await;
    let phone = node("phone", Duration::from_secs(600)).await;
    let code = hub.open_pairing().code;
    phone.pair_blocking(&[format!("127.0.0.1:{}", hub.port())], &code).expect("pair");
    hub.refresh_now().await;

    let made = hub.hooks().put(Hook {
        name: "n8n".into(), url: url.clone(), enabled: true,
        events: ["alert.raised", "alert.unacknowledged", "alert.acknowledged"].iter().map(|s| s.to_string()).collect(),
        ..Hook::default()
    }, 1).unwrap();

    let watch = hub.watches().put(Watch {
        name: "Freezer".into(), min: None, max: Some(-18.0), sustain_minutes: 0, workflow: None, source: Source::Push, ..Watch::default()
    }, 1).unwrap();
    hub.watch_value(&watch.id, -9.0, 1.0, "sensor").await.expect("reading");

    // Raised: signed with the hook's secret.
    let (signature, body) = wait_for(&got, "alert.raised").await;
    assert!(hooks::verify(&made.secret, &signature, &body), "signature must verify");
    assert!(body.contains("Freezer"));

    // The paired phone has it, and the hub knows.
    let alert = hub.watches().alerts().into_iter().find(|a| a.watch_id == watch.id).unwrap();
    assert!(phone.watches().alerts().iter().any(|a| a.id == alert.id), "the phone got the alert");
    assert_eq!(alert.delivered_to, vec![phone.id().to_string()]);

    // Nobody answers in time: it goes out again as unanswered, once.
    tokio::time::sleep(Duration::from_millis(400)).await;
    let worker = hub.clone();
    tokio::task::spawn_blocking(move || { worker.follow_up_alerts(); worker.follow_up_alerts(); }).await.unwrap();
    let (_, body) = wait_for(&got, "alert.unacknowledged").await;
    assert!(body.contains("open_minutes"));
    assert_eq!(got.lock().unwrap().iter().filter(|g| g.0 == "alert.unacknowledged").count(), 1);

    // Answered on the phone: the hub hears it and tells the webhook.
    phone.ack_alert(&alert.id).expect("ack");
    let (_, body) = wait_for(&got, "alert.acknowledged").await;
    assert!(body.contains("\"acked_by\":\"phone\""), "{body}");
    assert!(hub.watches().alerts().iter().any(|a| a.id == alert.id && a.acked_at.is_some()));

    // A test send lands and is logged.
    let worker = hub.clone();
    let id = made.id.clone();
    let delivery = tokio::task::spawn_blocking(move || worker.test_hook(&id)).await.unwrap().unwrap();
    assert_eq!(delivery.status, "delivered");
    assert!(hub.hooks().deliveries().iter().any(|d| d.event == "alert.raised" && d.status == "delivered"));
}
