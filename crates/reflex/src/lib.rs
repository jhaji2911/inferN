//! Aetherion endpoint reflex brain: resolve low-risk conditions locally, and
//! forward anomalies as signed events. The MVP wraps this in a simulated sensor.

use aetherion_event::{public_key_from_seed, Observation, PrivacyClass, SignedEvent, ThresholdRule};

/// What the reflex decided to do with an observation.
#[derive(Debug, Clone, PartialEq)]
pub enum ReflexOutcome {
    /// Known low-risk condition: recorded locally, not forwarded.
    ResolvedLocally,
    /// Anomalous: forwarded to the cell as a signed event.
    Forward(SignedEvent),
}

/// A simulated endpoint. In production this is a sensor, handheld, or drone with
/// a hardware-backed key; here it is deterministic for the replay demo.
pub struct Endpoint {
    device_id: String,
    zone: String,
    model_version: String,
    seed: [u8; 32],
}

impl Endpoint {
    pub fn new(
        device_id: impl Into<String>,
        zone: impl Into<String>,
        model_version: impl Into<String>,
        seed: [u8; 32],
    ) -> Self {
        Self {
            device_id: device_id.into(),
            zone: zone.into(),
            model_version: model_version.into(),
            seed,
        }
    }

    /// Produce an observation from a raw reading.
    pub fn observe(
        &self,
        kind: &str,
        value: f64,
        confidence: f64,
        timestamp_unix_ms: u64,
    ) -> Observation {
        Observation {
            device_id: self.device_id.clone(),
            timestamp_unix_ms,
            zone: self.zone.clone(),
            kind: kind.to_string(),
            value,
            confidence,
            privacy: PrivacyClass::Sensitive,
            model_version: self.model_version.clone(),
        }
    }

    /// The hex-encoded public key for this endpoint, for enrollment.
    pub fn public_key_hex(&self) -> String {
        public_key_from_seed(self.seed)
    }

    /// The reflex brain: resolve known low-risk conditions locally, forward anomalies.
    pub fn reflex(&self, observation: Observation, rule: &ThresholdRule) -> ReflexOutcome {
        if rule.triggers(&observation) {
            ReflexOutcome::Forward(SignedEvent::from_seed(observation, self.seed))
        } else {
            ReflexOutcome::ResolvedLocally
        }
    }
}
