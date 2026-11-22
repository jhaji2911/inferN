//! End-to-end: equipment onboarded on one node. Controls obey their
//! permission, a driver collects what targets it, a numeric attribute feeds a
//! watch, and a paired node sees the device in its capabilities.

use aetherion_mesh::{
    device::{self, Attribute, CommandStatus, Control, Device, Feed, Kind, Permission, Target},
    node::NodeConfig,
    watch::Status,
    Node,
};
use serde_json::{json, Map, Value};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

static DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

async fn node(name: &str) -> Arc<Node> {
    let unique = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("amp-devices-{}-{}-{}", std::process::id(), name, unique));
    let mut cfg = NodeConfig::new(dir, name);
    cfg.discovery = false;
    cfg.port = 0;
    cfg.refresh_every = std::time::Duration::from_secs(600); // no background churn
    Node::start(cfg, vec![]).await.expect("start node")
}

fn module(id: &str) -> Device {
    device::modules().into_iter().find(|m| m.id == id).unwrap().device
}

fn values(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn controls_obey_their_permission() {
    let hub = node("hub").await;
    let vacuum = hub.add_device(module("robot-vacuum")).unwrap();

    // Allowed: runs at once.
    let start = hub.actuate(&vacuum.id, "cleaning", json!(true), "test", false).await.unwrap();
    assert_eq!(start.status, CommandStatus::Done, "{}", start.detail);
    let shown = hub.devices().list().into_iter().find(|d| d.device.id == vacuum.id).unwrap();
    assert_eq!(shown.values["status"].value, json!("Cleaning"));

    // Ask: waits for a person, then runs when approved.
    let avoid = hub.actuate(&vacuum.id, "avoid", json!("bedroom"), "automation", false).await.unwrap();
    assert_eq!(avoid.status, CommandStatus::Pending);
    assert_eq!(avoid.value, json!("Bedroom"), "choices are matched to the manifest's spelling");
    let approved = hub.decide_command(&avoid.id, true, "nurse").await.unwrap();
    assert_eq!(approved.status, CommandStatus::Done);
    assert_eq!(approved.decided_by.as_deref(), Some("nurse"));
    assert!(hub.decide_command(&avoid.id, true, "nurse").await.is_err(), "decided once");

    // Blocked: never runs, even when someone confirms.
    hub.set_device_permission(&vacuum.id, "dock", Permission::Blocked).unwrap();
    let dock = hub.actuate(&vacuum.id, "dock", Value::Null, "test", true).await.unwrap();
    assert_eq!(dock.status, CommandStatus::Denied);
    let shown = hub.devices().list().into_iter().find(|d| d.device.id == vacuum.id).unwrap();
    assert_eq!(shown.values["status"].value, json!("Cleaning"));

    // A value outside the manifest is refused before anything happens.
    assert!(hub.actuate(&vacuum.id, "mode", json!("Turbo"), "test", false).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_driver_registers_reports_and_collects_its_commands() {
    let hub = node("hub").await;
    let pump = hub
        .add_device(Device {
            name: "Coolant pump".into(),
            zone: "Line 2".into(),
            module: "acme-pump".into(),
            attributes: vec![Attribute { key: "flow".into(), label: "Flow".into(), kind: Kind::Number, unit: "l/min".into(), feed: Feed::Push, ..Default::default() }],
            controls: vec![Control { key: "run".into(), label: "Run".into(), kind: Kind::Bool, permission: Permission::Allowed, target: Target::Driver, ..Default::default() }],
            ..Default::default()
        })
        .unwrap();

    assert_eq!(hub.device_values(&pump.id, values(&[("flow", json!("12.5"))]), "acme driver").await.unwrap(), 1);
    assert!(hub.device_values(&pump.id, values(&[("pressure", json!(3))]), "acme driver").await.is_err(), "not in the manifest");

    let run = hub.actuate(&pump.id, "run", json!("on"), "test", false).await.unwrap();
    assert_eq!(run.status, CommandStatus::Queued);
    let collected = hub.devices().collect(&pump.id);
    assert_eq!(collected.len(), 1);
    assert_eq!(collected[0].value, json!(true));
    assert!(hub.devices().collect(&pump.id).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_attribute_feeds_a_watch_and_a_paired_node_sees_the_device() {
    let hub = node("hub").await;
    let phone = node("phone").await;
    let code = phone.open_pairing().code;
    hub.pair_blocking(&[format!("127.0.0.1:{}", phone.port())], &code).expect("pairing");

    let circuits = hub.add_device(module("room-circuits")).unwrap();
    let watch = hub.watch_attribute(&circuits.id, "load", Some(200.0), None).unwrap();
    assert_eq!(watch.unit(), "W");
    // Breach at once rather than after the default five minutes.
    hub.watches().put(aetherion_mesh::watch::Watch { sustain_minutes: 0, ..watch.clone() }, 0).unwrap();

    // Normal load, then every circuit drops: the watch alerts on the rules.
    hub.device_values(&circuits.id, values(&[("load", json!(1370))]), "meter").await.unwrap();
    hub.device_values(&circuits.id, values(&[("load", json!(0))]), "meter").await.unwrap();
    let view = hub.watches().list().into_iter().find(|w| w.watch.id == watch.id).unwrap();
    assert_eq!(view.assessment.unwrap().status, Status::Alert);

    // The phone learns what the hub can sense and do.
    phone.refresh_now().await;
    let snapshot = phone.snapshot();
    let peer = snapshot.peers.iter().find(|p| p.name == "hub").expect("hub is a peer");
    let shared = peer.devices.iter().find(|d| d.id == circuits.id).expect("device shared");
    assert_eq!(shared.attributes.iter().find(|a| a.key == "load").unwrap().value, Some(json!(0.0)));

    // Removing the device removes its watch.
    hub.remove_device(&circuits.id).unwrap();
    assert!(hub.watches().get(&watch.id).is_none());
}
