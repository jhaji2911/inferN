//! The Aetherion local intelligence cell: the decision ladder that turns a
//! signed, *authorized* observation into an auditable, policy-gated
//! recommendation or a safe escalation/abstention.

use aetherion_event::{SignedEvent, ThresholdRule};
use aetherion_infer::{Action, Inference, InferenceRequest};
use serde::{Deserialize, Serialize};

/// A site-specific procedure with a deterministic trigger rule and the
/// allowlisted action it authorizes.
#[derive(Debug, Clone)]
pub struct Procedure {
    pub id: String,
    pub title: String,
    pub body: String,
    pub rule: ThresholdRule,
    pub allowed_action: String,
}

/// The policy gate: which actions the cell may autonomously recommend.
#[derive(Debug, Clone)]
pub struct Policy {
    pub allowlisted_actions: Vec<String>,
}

impl Policy {
    pub fn is_allowed(&self, action: &str) -> bool {
        self.allowlisted_actions.iter().any(|a| a == action)
    }
}

/// One immutable audit entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub timestamp_unix_ms: u64,
    pub event_id: String,
    pub stage: String,
    pub message: String,
}

/// Append-only audit log.
#[derive(Debug, Default, Clone)]
pub struct AuditLog {
    pub entries: Vec<AuditEntry>,
}

impl AuditLog {
    pub fn record(&mut self, now: u64, event_id: &str, stage: &str, message: impl Into<String>) {
        self.entries.push(AuditEntry {
            timestamp_unix_ms: now,
            event_id: event_id.to_string(),
            stage: stage.to_string(),
            message: message.into(),
        });
    }

    /// Render the log as newline-delimited JSON.
    pub fn to_json_lines(&self) -> String {
        self.entries
            .iter()
            .map(|e| serde_json::to_string(e).expect("audit entry serializes"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Rehydrate a log from newline-delimited JSON.
    pub fn from_json_lines(s: &str) -> Self {
        let entries = s
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .filter_map(|l| serde_json::from_str::<AuditEntry>(l).ok())
            .collect();
        Self { entries }
    }
}

/// The outcome of the decision ladder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DecisionKind {
    /// An allowlisted action the cell may autonomously recommend.
    Recommend(String),
    /// Needs human approval or an allowed cloud consultation.
    Escalate,
    /// Cannot decide safely; take no action.
    Abstain,
    /// The event failed verification or authorization and was rejected.
    Reject,
}

/// A full decision with provenance and confidence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Decision {
    pub kind: DecisionKind,
    pub summary: String,
    pub confidence: f64,
    pub citations: Vec<String>,
    pub model: String,
}

/// Whether a device may currently submit events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceStatus {
    Active,
    Revoked,
}

/// An authorized device: a public key bound to an identity and permissions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub device_id: String,
    /// Hex-encoded Ed25519 public key (32 bytes).
    pub public_key: String,
    /// Zones this device may report from. Empty means all zones.
    pub zones: Vec<String>,
    /// Observation kinds this device may report. Empty means all kinds.
    pub kinds: Vec<String>,
    pub status: DeviceStatus,
}

/// The device allowlist. A key is only trusted if it is enrolled here, and the
/// `device_id` in an event must match the identity bound to that key.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceRegistry {
    devices: Vec<Device>,
}

impl DeviceRegistry {
    pub fn new() -> Self {
        Self { devices: Vec::new() }
    }

    pub fn register(&mut self, device: Device) -> Result<(), String> {
        if let Some(existing) = self
            .devices
            .iter()
            .find(|d| d.public_key == device.public_key && d.device_id != device.device_id)
        {
            return Err(format!(
                "public key already bound to device '{}'",
                existing.device_id
            ));
        }
        if let Some(slot) = self.devices.iter_mut().find(|d| d.device_id == device.device_id) {
            *slot = device;
        } else {
            self.devices.push(device);
        }
        Ok(())
    }

    pub fn revoke(&mut self, device_id: &str) -> Result<(), String> {
        let device = self
            .devices
            .iter_mut()
            .find(|d| d.device_id == device_id)
            .ok_or_else(|| format!("device '{}' not found", device_id))?;
        device.status = DeviceStatus::Revoked;
        Ok(())
    }

    pub fn get_by_key(&self, public_key: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.public_key == public_key)
    }

    pub fn list(&self) -> &[Device] {
        &self.devices
    }

    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }
}

fn rejected(reason: &str) -> Decision {
    Decision {
        kind: DecisionKind::Reject,
        summary: reason.to_string(),
        confidence: 0.0,
        citations: vec![],
        model: String::new(),
    }
}

/// The cell: authorizes, correlates, retrieves, infers, verifies, and gates.
pub struct Cell<I: Inference> {
    procedures: Vec<Procedure>,
    policy: Policy,
    registry: DeviceRegistry,
    infer: I,
    audit: AuditLog,
    now_ms: u64,
}

impl<I: Inference> Cell<I> {
    pub fn new(
        procedures: Vec<Procedure>,
        policy: Policy,
        infer: I,
        registry: DeviceRegistry,
    ) -> Self {
        Self {
            procedures,
            policy,
            registry,
            infer,
            audit: AuditLog::default(),
            now_ms: 0,
        }
    }

    /// Set the cell's clock (keeps audit timestamps deterministic in tests/demo).
    pub fn set_clock(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
    }

    pub fn audit_log(&self) -> &AuditLog {
        &self.audit
    }

    /// Restore a previously persisted audit log.
    pub fn restore_audit(&mut self, audit: AuditLog) {
        self.audit = audit;
    }

    pub fn register_device(&mut self, device: Device) -> Result<(), String> {
        self.registry.register(device)
    }

    pub fn revoke_device(&mut self, device_id: &str) -> Result<(), String> {
        self.registry.revoke(device_id)
    }

    pub fn devices(&self) -> &[Device] {
        self.registry.list()
    }

    /// Authorize an event: the key must be enrolled, active, and bound to the
    /// claimed device identity, and permitted for the observation's zone/kind.
    fn authorize(&self, event: &SignedEvent) -> Result<(), String> {
        let obs = &event.observation;
        let Some(device) = self.registry.get_by_key(&event.public_key) else {
            return Err("unknown device — not enrolled".into());
        };
        if device.status == DeviceStatus::Revoked {
            return Err("device revoked".into());
        }
        if device.device_id != obs.device_id {
            return Err("identity mismatch — key not bound to claimed device".into());
        }
        if !device.zones.is_empty() && !device.zones.iter().any(|z| z == &obs.zone) {
            return Err("zone not permitted for this device".into());
        }
        if !device.kinds.is_empty() && !device.kinds.iter().any(|k| k == &obs.kind) {
            return Err("kind not permitted for this device".into());
        }
        Ok(())
    }

    /// Run the decision ladder on a signed event.
    pub fn process(&mut self, event: &SignedEvent) -> Decision {
        let now = self.now_ms;
        let obs = &event.observation;
        let event_id = obs.id();

        self.audit.record(
            now,
            &event_id,
            "ingest",
            format!(
                "{}={} confidence={} privacy={:?}",
                obs.kind, obs.value, obs.confidence, obs.privacy
            ),
        );

        // 1. Verify the signature.
        if !event.verify() {
            self.audit.record(now, &event_id, "verify", "signature invalid");
            return rejected("invalid signature — rejected");
        }
        self.audit.record(now, &event_id, "verify", "signature valid");

        // 2. Authorize: enrolled, active, correct identity, permitted zone/kind.
        match self.authorize(event) {
            Ok(()) => self.audit.record(
                now,
                &event_id,
                "authorize",
                format!("device {} authorized", obs.device_id),
            ),
            Err(reason) => {
                self.audit.record(now, &event_id, "authorize", &reason);
                return rejected(&reason);
            }
        }

        // 3. Correlate: find a procedure whose deterministic rule triggers.
        let Some(procedure) = self.procedures.iter().find(|p| p.rule.triggers(obs)) else {
            self.audit
                .record(now, &event_id, "correlate", "no procedure rule triggered");
            return Decision {
                kind: DecisionKind::Abstain,
                summary: "no matching procedure — no action".into(),
                confidence: obs.confidence,
                citations: vec![],
                model: self.infer.model_id().to_string(),
            };
        };
        self.audit.record(
            now,
            &event_id,
            "correlate",
            format!("matched procedure {}", procedure.id),
        );

        // 4. Retrieve (procedure is local; cite it).
        self.audit
            .record(now, &event_id, "retrieve", format!("procedure {}", procedure.id));

        // 5. Infer through the swappable boundary.
        let request = InferenceRequest {
            task: format!(
                "anomaly: {}={} exceeds threshold {} in {}",
                obs.kind, obs.value, procedure.rule.above, obs.zone
            ),
            evidence: format!("{}={} (confidence={})", obs.kind, obs.value, obs.confidence),
            procedure_id: procedure.id.clone(),
            procedure: procedure.body.clone(),
            allowed_action: Some(procedure.allowed_action.clone()),
            constraints: vec![format!("privacy={:?}", obs.privacy)],
        };
        let result = self.infer.infer(&request);
        self.audit.record(
            now,
            &event_id,
            "infer",
            format!("model={} action={:?}", result.model, result.action),
        );

        // 6. Policy gate, with safe degradation.
        match result.action {
            Action::Abstain => {
                self.audit
                    .record(now, &event_id, "policy", "inference abstained — no action");
                Decision {
                    kind: DecisionKind::Abstain,
                    summary: result.recommendation,
                    confidence: obs.confidence,
                    citations: result.citations,
                    model: result.model,
                }
            }
            Action::Escalate => {
                self.audit
                    .record(now, &event_id, "policy", "escalate: no safe local action");
                Decision {
                    kind: DecisionKind::Escalate,
                    summary: result.recommendation,
                    confidence: obs.confidence,
                    citations: result.citations,
                    model: result.model,
                }
            }
            Action::Allowlist(action) => {
                if self.policy.is_allowed(&action) {
                    self.audit.record(
                        now,
                        &event_id,
                        "policy",
                        format!("allowlisted action '{}' approved", action),
                    );
                    Decision {
                        kind: DecisionKind::Recommend(action),
                        summary: result.recommendation,
                        confidence: obs.confidence,
                        citations: result.citations,
                        model: result.model,
                    }
                } else {
                    self.audit.record(
                        now,
                        &event_id,
                        "policy",
                        format!("action '{}' not allowlisted — escalating", action),
                    );
                    Decision {
                        kind: DecisionKind::Escalate,
                        summary: format!(
                            "{} (action '{}' requires approval)",
                            result.recommendation, action
                        ),
                        confidence: obs.confidence,
                        citations: result.citations,
                        model: result.model,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetherion_event::{public_key_from_seed, Observation, PrivacyClass, SignedEvent};
    use aetherion_infer::{DeterministicInfer, UnavailableInfer};

    fn cold_chain_procedure() -> Procedure {
        Procedure {
            id: "cold-chain-high-temp".into(),
            title: "Cold-chain high temperature".into(),
            body: "If a zone exceeds 4.0 °C, notify operator and schedule inspection.".into(),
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

    fn obs(value: f64) -> Observation {
        Observation {
            device_id: "sensor-01".into(),
            timestamp_unix_ms: 1000,
            zone: "cold-room-a".into(),
            kind: "temperature".into(),
            value,
            confidence: 0.9,
            privacy: PrivacyClass::Sensitive,
            model_version: "thermo-v1".into(),
        }
    }

    const SEED: [u8; 32] = [1u8; 32];

    fn device(device_id: &str, seed: [u8; 32], zones: Vec<&str>) -> Device {
        Device {
            device_id: device_id.into(),
            public_key: public_key_from_seed(seed),
            zones: zones.into_iter().map(String::from).collect(),
            kinds: vec![],
            status: DeviceStatus::Active,
        }
    }

    fn registry_with_sensor() -> DeviceRegistry {
        let mut r = DeviceRegistry::new();
        r.register(device("sensor-01", SEED, vec![])).unwrap();
        r
    }

    fn cell(registry: DeviceRegistry) -> Cell<DeterministicInfer> {
        Cell::new(
            vec![cold_chain_procedure()],
            policy(),
            DeterministicInfer,
            registry,
        )
    }

    #[test]
    fn enrolled_anomaly_yields_allowlisted_recommendation() {
        let mut c = cell(registry_with_sensor());
        c.set_clock(1000);
        let d = c.process(&SignedEvent::from_seed(obs(4.5), SEED));
        assert_eq!(d.kind, DecisionKind::Recommend("notify-operator".into()));
    }

    #[test]
    fn normal_reading_abstains() {
        let mut c = cell(registry_with_sensor());
        c.set_clock(1000);
        let d = c.process(&SignedEvent::from_seed(obs(3.0), SEED));
        assert_eq!(d.kind, DecisionKind::Abstain);
    }

    #[test]
    fn tampered_event_is_rejected() {
        let mut c = cell(registry_with_sensor());
        c.set_clock(1000);
        let mut event = SignedEvent::from_seed(obs(4.5), SEED);
        event.observation.value = 99.0;
        let d = c.process(&event);
        assert_eq!(d.kind, DecisionKind::Reject);
        assert!(d.summary.contains("invalid signature"));
    }

    #[test]
    fn unknown_device_is_rejected() {
        let mut c = cell(DeviceRegistry::new());
        c.set_clock(1000);
        let d = c.process(&SignedEvent::from_seed(obs(4.5), SEED));
        assert_eq!(d.kind, DecisionKind::Reject);
        assert!(d.summary.contains("not enrolled"));
    }

    #[test]
    fn revoked_device_is_rejected() {
        let mut r = registry_with_sensor();
        r.revoke("sensor-01").unwrap();
        let mut c = cell(r);
        c.set_clock(1000);
        let d = c.process(&SignedEvent::from_seed(obs(4.5), SEED));
        assert_eq!(d.kind, DecisionKind::Reject);
        assert!(d.summary.contains("revoked"));
    }

    #[test]
    fn identity_mismatch_is_rejected() {
        let mut r = DeviceRegistry::new();
        r.register(device("other-device", SEED, vec![])).unwrap();
        let mut c = cell(r);
        c.set_clock(1000);
        let d = c.process(&SignedEvent::from_seed(obs(4.5), SEED));
        assert_eq!(d.kind, DecisionKind::Reject);
        assert!(d.summary.contains("identity mismatch"));
    }

    #[test]
    fn zone_mismatch_is_rejected() {
        let mut r = DeviceRegistry::new();
        r.register(device("sensor-01", SEED, vec!["cold-room-b"]))
            .unwrap();
        let mut c = cell(r);
        c.set_clock(1000);
        let d = c.process(&SignedEvent::from_seed(obs(4.5), SEED));
        assert_eq!(d.kind, DecisionKind::Reject);
        assert!(d.summary.contains("zone"));
    }

    #[test]
    fn unavailable_inference_abstains_safely() {
        let mut c = Cell::new(
            vec![cold_chain_procedure()],
            policy(),
            UnavailableInfer,
            registry_with_sensor(),
        );
        c.set_clock(1000);
        let d = c.process(&SignedEvent::from_seed(obs(4.5), SEED));
        assert_eq!(d.kind, DecisionKind::Abstain);
    }

    #[test]
    fn non_allowlisted_action_escalates() {
        let p = Procedure {
            id: "x".into(),
            title: "x".into(),
            body: "x".into(),
            rule: ThresholdRule {
                kind: "temperature".into(),
                above: 4.0,
            },
            allowed_action: "open-valve".into(),
        };
        let mut c = Cell::new(vec![p], policy(), DeterministicInfer, registry_with_sensor());
        c.set_clock(1000);
        let d = c.process(&SignedEvent::from_seed(obs(4.5), SEED));
        assert_eq!(d.kind, DecisionKind::Escalate);
    }
}
