//! The Aetherion event contract: structured, signed observations.
//!
//! Devices submit structured evidence, not unconstrained prose. Every
//! observation carries identity, time, zone, kind, a calibrated confidence, a
//! privacy classification, and provenance (model/version), and is signed with
//! the device's Ed25519 key.
//!
//! The signature covers a **canonical message** (see [`Observation::canonical_message`]),
//! not the JSON serialization, so that any language — Rust, Kotlin, C — can sign
//! and verify identically. The canonical form is eight newline-separated fields,
//! with floats formatted shortest-round-trip (Rust `ryu`, Java `Double.toString`).

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

/// Privacy classification for an observation. Governs where it may be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrivacyClass {
    Public,
    Internal,
    Sensitive,
    Restricted,
}

impl PrivacyClass {
    fn as_str(&self) -> &'static str {
        match self {
            PrivacyClass::Public => "Public",
            PrivacyClass::Internal => "Internal",
            PrivacyClass::Sensitive => "Sensitive",
            PrivacyClass::Restricted => "Restricted",
        }
    }
}

/// A single structured observation from an endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    /// Stable device identifier.
    pub device_id: String,
    /// Unix epoch milliseconds.
    pub timestamp_unix_ms: u64,
    /// Logical zone or location.
    pub zone: String,
    /// Observation type, e.g. "temperature", "vibration".
    pub kind: String,
    /// Numeric reading.
    pub value: f64,
    /// Calibration / confidence score in 0.0..=1.0.
    pub confidence: f64,
    /// Privacy classification.
    pub privacy: PrivacyClass,
    /// Provenance: the model/version that produced this reading.
    pub model_version: String,
}

impl Observation {
    /// A stable, human-readable identifier for this observation.
    pub fn id(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.device_id, self.timestamp_unix_ms, self.kind, self.zone
        )
    }

    /// The canonical byte string that is signed. Eight newline-separated fields:
    ///
    /// ```text
    /// device_id
    /// timestamp_unix_ms
    /// zone
    /// kind
    /// value
    /// confidence
    /// privacy
    /// model_version
    /// ```
    ///
    /// `value` and `confidence` are formatted shortest-round-trip so that Rust's
    /// `ryu` and Java/Kotlin's `Double.toString` produce identical bytes for the
    /// ordinary sensor values used here. This is the cross-language signing contract.
    pub fn canonical_message(&self) -> String {
        let mut buf = ryu::Buffer::new();
        let mut s = String::new();
        s.push_str(&self.device_id);
        s.push('\n');
        s.push_str(&self.timestamp_unix_ms.to_string());
        s.push('\n');
        s.push_str(&self.zone);
        s.push('\n');
        s.push_str(&self.kind);
        s.push('\n');
        s.push_str(buf.format(self.value));
        s.push('\n');
        s.push_str(buf.format(self.confidence));
        s.push('\n');
        s.push_str(self.privacy.as_str());
        s.push('\n');
        s.push_str(&self.model_version);
        s
    }
}

/// A deterministic threshold rule: triggers when `kind` matches and `value`
/// exceeds `above`. The MVP uses a single "above" rule; richer rules belong to a
/// policy/rules engine, not the event contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThresholdRule {
    pub kind: String,
    pub above: f64,
}

impl ThresholdRule {
    pub fn triggers(&self, obs: &Observation) -> bool {
        obs.kind == self.kind && obs.value > self.above
    }
}

/// A signed event: an observation plus the device's public key and signature.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignedEvent {
    pub observation: Observation,
    /// Device public key, hex-encoded (32 bytes).
    pub public_key: String,
    /// Ed25519 signature over the canonical message, hex-encoded (64 bytes).
    pub signature: String,
}

impl SignedEvent {
    /// Sign an observation with the device's signing key.
    pub fn sign(observation: Observation, signing_key: &SigningKey) -> Self {
        let signature = signing_key.sign(observation.canonical_message().as_bytes());
        Self {
            observation,
            public_key: hex::encode(signing_key.verifying_key().to_bytes()),
            signature: hex::encode(signature.to_bytes()),
        }
    }

    /// Sign an observation using a deterministic key derived from a seed.
    /// Convenient for simulations and tests; production devices hold real keys.
    pub fn from_seed(observation: Observation, seed: [u8; 32]) -> Self {
        let signing_key = SigningKey::from_bytes(&seed);
        Self::sign(observation, &signing_key)
    }

    /// Verify the event's signature against its embedded public key.
    pub fn verify(&self) -> bool {
        let pk_bytes = hex::decode(&self.public_key).ok().filter(|b| b.len() == 32);
        let sig_bytes = hex::decode(&self.signature).ok().filter(|b| b.len() == 64);
        let (Some(pk_bytes), Some(sig_bytes)) = (pk_bytes, sig_bytes) else {
            return false;
        };
        let pk: [u8; 32] = pk_bytes.try_into().expect("length checked above");
        let sig: [u8; 64] = sig_bytes.try_into().expect("length checked above");
        let Ok(vk) = VerifyingKey::from_bytes(&pk) else {
            return false;
        };
        let signature = Signature::from_bytes(&sig);
        vk.verify(self.observation.canonical_message().as_bytes(), &signature)
            .is_ok()
    }
}

/// Derive the hex-encoded public key for a deterministic seed. Used by endpoints
/// to advertise their key and by the operator to enroll a device into the cell.
pub fn public_key_from_seed(seed: [u8; 32]) -> String {
    let signing_key = SigningKey::from_bytes(&seed);
    hex::encode(signing_key.verifying_key().to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(value: f64) -> Observation {
        Observation {
            device_id: "sensor-01".into(),
            timestamp_unix_ms: 1,
            zone: "cold-room-a".into(),
            kind: "temperature".into(),
            value,
            confidence: 0.9,
            privacy: PrivacyClass::Sensitive,
            model_version: "thermo-v1".into(),
        }
    }

    #[test]
    fn roundtrip_sign_and_verify() {
        let event = SignedEvent::from_seed(obs(4.5), [7u8; 32]);
        assert!(event.verify());
    }

    #[test]
    fn tampered_event_fails_verification() {
        let mut event = SignedEvent::from_seed(obs(4.5), [7u8; 32]);
        event.observation.value = 99.0;
        assert!(!event.verify());
    }

    #[test]
    fn threshold_rule_triggers_above_only() {
        let rule = ThresholdRule {
            kind: "temperature".into(),
            above: 4.0,
        };
        assert!(!rule.triggers(&obs(4.0)));
        assert!(rule.triggers(&obs(4.5)));
    }

    #[test]
    fn canonical_message_is_stable() {
        // Locks the cross-language signing contract. Kotlin must produce the
        // same string.
        assert_eq!(
            obs(4.5).canonical_message(),
            "sensor-01\n1\ncold-room-a\ntemperature\n4.5\n0.9\nSensitive\nthermo-v1"
        );
    }
}
