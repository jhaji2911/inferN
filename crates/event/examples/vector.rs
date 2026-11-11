//! Prints a fixed test vector: canonical message, public key, and signature for
//! a known observation and seed. Used to validate cross-language signing (e.g.,
//! the Android client must reproduce the same canonical message and signature).
//!
//! Run: cargo run -p aetherion-event --example vector

use aetherion_event::{Observation, PrivacyClass, SignedEvent};

fn main() {
    let obs = Observation {
        device_id: "sensor-01".into(),
        timestamp_unix_ms: 1,
        zone: "cold-room-a".into(),
        kind: "temperature".into(),
        value: 4.5,
        confidence: 0.9,
        privacy: PrivacyClass::Sensitive,
        model_version: "thermo-v1".into(),
    };
    let event = SignedEvent::from_seed(obs, [7u8; 32]);

    println!("canonical:  {}", event.observation.canonical_message());
    println!("public_key: {}", event.public_key);
    println!("signature:  {}", event.signature);
    println!("verify:     {}", event.verify());
}
