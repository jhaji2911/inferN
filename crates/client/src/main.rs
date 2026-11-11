//! Reference endpoint client. Signs a temperature observation and POSTs it to a
//! running cell server, then prints the decision. This is the same role the
//! Android app plays.
//!
//! The device must first be enrolled by the operator:
//!   cargo run -p aetherion-client -- pubkey   # print this device's public key
//!   curl -X POST http://<host>:8080/enroll -H 'Content-Type: application/json' \
//!     -d '{"device_id":"ref-client","public_key":"<hex>","zones":["cold-room-a"],"kinds":[],"status":"Active"}'
//!
//! Usage: cargo run -p aetherion-client -- [base_url] [value]

use aetherion_event::{public_key_from_seed, Observation, PrivacyClass, SignedEvent};
use std::time::{SystemTime, UNIX_EPOCH};

const SEED: [u8; 32] = [42u8; 32];

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_millis() as u64
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.get(1).map(|s| s.as_str()) == Some("pubkey") {
        println!("{}", public_key_from_seed(SEED));
        return;
    }

    let base_url = args
        .get(1)
        .map(|s| s.as_str())
        .unwrap_or("http://127.0.0.1:8080")
        .trim_end_matches('/');
    let value: f64 = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(4.5);

    let observation = Observation {
        device_id: "ref-client".into(),
        timestamp_unix_ms: now_ms(),
        zone: "cold-room-a".into(),
        kind: "temperature".into(),
        value,
        confidence: 0.9,
        privacy: PrivacyClass::Sensitive,
        model_version: "aetherion-client-v1".into(),
    };
    let event = SignedEvent::from_seed(observation, SEED);

    let url = format!("{base_url}/ingest");
    match ureq::post(&url).send_json(&event) {
        Ok(resp) => {
            let decision: serde_json::Value = resp.into_json().expect("decision as JSON");
            println!("{}", serde_json::to_string_pretty(&decision).expect("pretty"));
        }
        Err(e) => {
            eprintln!("request failed: {e}");
            std::process::exit(1);
        }
    }
}
