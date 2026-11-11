//! Replays a cold-chain anomaly through the endpoint reflex and the cell,
//! printing the decision and the full audit trail. Then shows safe degradation
//! when inference is unavailable.

use aetherion_cell::{Cell, Device, DeviceRegistry, DeviceStatus, Policy, Procedure};
use aetherion_event::{public_key_from_seed, ThresholdRule};
use aetherion_infer::{DeterministicInfer, UnavailableInfer};
use aetherion_reflex::{Endpoint, ReflexOutcome};

fn cold_chain_procedure() -> Procedure {
    Procedure {
        id: "cold-chain-high-temp".into(),
        title: "Cold-chain high temperature".into(),
        body: "If a refrigerated zone exceeds 4.0 °C, notify the operator and schedule inspection."
            .into(),
        rule: ThresholdRule {
            kind: "temperature".into(),
            above: 4.0,
        },
        allowed_action: "notify-operator".into(),
    }
}

fn policy() -> Policy {
    Policy {
        allowlisted_actions: vec!["notify-operator".into()],
    }
}

fn registry() -> DeviceRegistry {
    let mut r = DeviceRegistry::new();
    r.register(Device {
        device_id: "sensor-01".into(),
        public_key: public_key_from_seed([9u8; 32]),
        zones: vec!["cold-room-a".into()],
        kinds: vec![],
        status: DeviceStatus::Active,
    })
    .expect("register");
    r
}

fn main() {
    let endpoint = Endpoint::new("sensor-01", "cold-room-a", "thermo-v1", [9u8; 32]);
    let rule = ThresholdRule {
        kind: "temperature".into(),
        above: 4.0,
    };

    let readings = [3.9, 4.0, 4.1, 3.8, 4.5];
    let mut cell = Cell::new(vec![cold_chain_procedure()], policy(), DeterministicInfer, registry());

    let mut t = 1_700_000_000_000u64;
    println!("== replay: cold-chain sensor ==");
    for (i, value) in readings.iter().enumerate() {
        let observation = endpoint.observe("temperature", *value, 0.9, t);
        match endpoint.reflex(observation, &rule) {
            ReflexOutcome::ResolvedLocally => {
                println!("[{i}] {value:>4} °C -> resolved locally (not forwarded)");
            }
            ReflexOutcome::Forward(event) => {
                cell.set_clock(t);
                let decision = cell.process(&event);
                println!("[{i}] {value:>4} °C -> forwarded -> decision");
                println!(
                    "{}",
                    serde_json::to_string_pretty(&decision).expect("decision serializes")
                );
            }
        }
        t += 60_000;
    }

    println!("\n== audit trail ==");
    println!("{}", cell.audit_log().to_json_lines());

    println!("\n== safe degradation: inference unavailable ==");
    let mut down_cell = Cell::new(
        vec![cold_chain_procedure()],
        policy(),
        UnavailableInfer,
        registry(),
    );
    let observation = endpoint.observe("temperature", 4.5, 0.9, t);
    if let ReflexOutcome::Forward(event) = endpoint.reflex(observation, &rule) {
        down_cell.set_clock(t);
        let decision = down_cell.process(&event);
        println!(
            "{}",
            serde_json::to_string_pretty(&decision).expect("decision serializes")
        );
    }
}
