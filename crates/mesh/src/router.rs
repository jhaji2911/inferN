//! Chooses where a request may run. Pure and deterministic so the privacy
//! rules can be tested exhaustively.
//!
//! Hard rules (cannot be overridden by a strategy):
//! * a provider must be ready;
//! * `Privacy::Device` only allows on-device providers of this node;
//! * `Privacy::Mesh` allows on-device providers of this node or paired peers,
//!   and never cloud-backed providers;
//! * `Privacy::Cloud` allows everything;
//! * the prompt must fit the provider's context window when it is known;
//! * peers must be online and their circuit must not be open.
//!
//! Strategies only order the candidates that survive those rules.

use crate::prompt::estimate_tokens;
use crate::protocol::{GenerateRequest, Locality, Privacy, ProviderInfo};
use serde::{Deserialize, Serialize};

/// Consecutive failures after which a peer is skipped.
pub const CIRCUIT_OPEN_AFTER: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    /// This device first, then paired peers. Default.
    LocalFirst,
    /// Highest capability tier regardless of where it runs.
    MostCapable,
    /// Only the given node (use this node's id for "this device").
    Specific(String),
}

impl Default for Strategy {
    fn default() -> Self {
        Strategy::LocalFirst
    }
}

#[derive(Debug, Clone)]
pub struct PeerCaps {
    pub node_id: String,
    pub name: String,
    pub online: bool,
    pub rtt_ms: Option<u64>,
    pub failures: u32,
    pub providers: Vec<ProviderInfo>,
}

#[derive(Debug, Clone)]
pub struct Candidate {
    /// `None` means this node.
    pub node_id: Option<String>,
    pub node_name: String,
    pub provider: ProviderInfo,
    pub rtt_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Rejection {
    pub who: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub candidates: Vec<Candidate>,
    pub rejected: Vec<Rejection>,
}

fn privacy_label(p: Privacy) -> &'static str {
    match p {
        Privacy::Device => "device",
        Privacy::Mesh => "mesh",
        Privacy::Cloud => "cloud",
    }
}

fn check_provider(
    req: &GenerateRequest,
    provider: &ProviderInfo,
    is_local: bool,
    tokens: u32,
) -> Result<(), String> {
    if !provider.ready {
        return Err(format!("not ready: {}", provider.detail));
    }
    match (req.privacy, provider.locality, is_local) {
        (Privacy::Device, Locality::OnDevice, true) => {}
        (Privacy::Device, Locality::OnDevice, false) => {
            return Err("privacy=device keeps data on this device".into())
        }
        (Privacy::Device, Locality::Cloud, _) | (Privacy::Mesh, Locality::Cloud, _) => {
            return Err(format!(
                "privacy={} excludes cloud-backed providers",
                privacy_label(req.privacy)
            ))
        }
        (Privacy::Mesh, Locality::OnDevice, _) | (Privacy::Cloud, _, _) => {}
    }
    if let Some(model) = &req.model {
        if !provider.models.iter().any(|m| m == model) {
            return Err(format!("does not offer model {model}"));
        }
    }
    if req.format.is_some() && !provider.features.iter().any(|f| f == "structured") {
        return Err("cannot produce checked JSON, which this request needs".into());
    }
    if let Some(limit) = provider.max_context_tokens {
        if tokens > limit {
            return Err(format!("prompt ~{tokens} tokens exceeds its {limit}-token context"));
        }
    }
    Ok(())
}

pub fn plan(
    req: &GenerateRequest,
    strategy: &Strategy,
    my_id: &str,
    my_name: &str,
    local: &[ProviderInfo],
    peers: &[PeerCaps],
) -> Plan {
    let tokens = estimate_tokens(req);
    let mut out = Plan::default();

    for provider in local {
        let who = format!("{} · {}", my_name, provider.label);
        match check_provider(req, provider, true, tokens) {
            Ok(()) => out.candidates.push(Candidate {
                node_id: None,
                node_name: my_name.to_string(),
                provider: provider.clone(),
                rtt_ms: Some(0),
            }),
            Err(reason) => out.rejected.push(Rejection { who, reason }),
        }
    }

    for peer in peers {
        if !peer.online {
            out.rejected.push(Rejection { who: peer.name.clone(), reason: "offline".into() });
            continue;
        }
        if peer.failures >= CIRCUIT_OPEN_AFTER {
            out.rejected.push(Rejection {
                who: peer.name.clone(),
                reason: format!("skipped after {} consecutive failures", peer.failures),
            });
            continue;
        }
        for provider in &peer.providers {
            let who = format!("{} · {}", peer.name, provider.label);
            match check_provider(req, provider, false, tokens) {
                Ok(()) => out.candidates.push(Candidate {
                    node_id: Some(peer.node_id.clone()),
                    node_name: peer.name.clone(),
                    provider: provider.clone(),
                    rtt_ms: peer.rtt_ms,
                }),
                Err(reason) => out.rejected.push(Rejection { who, reason }),
            }
        }
    }

    if let Strategy::Specific(target) = strategy {
        let before = out.candidates.len();
        out.candidates.retain(|c| match &c.node_id {
            None => target == my_id,
            Some(id) => id == target,
        });
        if before > 0 && out.candidates.is_empty() {
            out.rejected.push(Rejection {
                who: "target".into(),
                reason: "the requested node has no eligible provider".into(),
            });
        }
    }

    let locality_rank = |c: &Candidate| -> u8 {
        match c.provider.locality {
            Locality::OnDevice => 0,
            Locality::Cloud => 1,
        }
    };
    let remote_rank = |c: &Candidate| -> u8 { c.node_id.is_some() as u8 };
    let rtt = |c: &Candidate| c.rtt_ms.unwrap_or(u64::MAX);

    match strategy {
        Strategy::MostCapable => out.candidates.sort_by_key(|c| {
            (std::cmp::Reverse(c.provider.tier), locality_rank(c), remote_rank(c), rtt(c))
        }),
        _ => out.candidates.sort_by_key(|c| {
            (remote_rank(c), locality_rank(c), std::cmp::Reverse(c.provider.tier), rtt(c))
        }),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(id: &str, locality: Locality, tier: u8, ready: bool) -> ProviderInfo {
        ProviderInfo {
            id: id.into(),
            kind: id.into(),
            label: id.into(),
            models: vec![format!("{id}-model")],
            locality,
            tier,
            ready,
            detail: if ready { "ok".into() } else { "down".into() },
            max_context_tokens: None,
            constraints: vec![],
            features: vec![],
        }
    }

    fn req(privacy: Privacy) -> GenerateRequest {
        GenerateRequest {
            request_id: "r".into(),
            prompt: "hello".into(),
            context: vec![],
            model: None,
            max_output_tokens: None,
            reasoning: false,
            privacy,
            ..Default::default()
        }
    }

    fn peer(id: &str, providers: Vec<ProviderInfo>) -> PeerCaps {
        PeerCaps { node_id: id.into(), name: id.into(), online: true, rtt_ms: Some(20), failures: 0, providers }
    }

    fn ids(plan: &Plan) -> Vec<String> {
        plan.candidates
            .iter()
            .map(|c| format!("{}:{}", c.node_id.clone().unwrap_or_else(|| "me".into()), c.provider.id))
            .collect()
    }

    #[test]
    fn mesh_privacy_never_selects_cloud() {
        let local = vec![provider("opencode", Locality::Cloud, 3, true)];
        let plan = plan(&req(Privacy::Mesh), &Strategy::LocalFirst, "me", "me", &local, &[]);
        assert!(plan.candidates.is_empty());
        assert!(plan.rejected[0].reason.contains("excludes cloud"));
    }

    #[test]
    fn device_privacy_never_leaves_the_device() {
        let local = vec![provider("nano", Locality::OnDevice, 1, true)];
        let peers = vec![peer("phone", vec![provider("aicore", Locality::OnDevice, 1, true)])];
        let p = plan(&req(Privacy::Device), &Strategy::MostCapable, "me", "me", &local, &peers);
        assert_eq!(ids(&p), vec!["me:nano"]);
    }

    #[test]
    fn local_first_orders_local_before_peers_then_on_device_before_cloud() {
        let local = vec![
            provider("opencode", Locality::Cloud, 3, true),
            provider("ollama", Locality::OnDevice, 2, true),
        ];
        let peers = vec![peer("phone", vec![provider("aicore", Locality::OnDevice, 1, true)])];
        let p = plan(&req(Privacy::Cloud), &Strategy::LocalFirst, "me", "me", &local, &peers);
        assert_eq!(ids(&p), vec!["me:ollama", "me:opencode", "phone:aicore"]);
    }

    #[test]
    fn most_capable_prefers_tier() {
        let local = vec![provider("ollama", Locality::OnDevice, 2, true)];
        let peers = vec![peer("mac", vec![provider("opencode", Locality::Cloud, 3, true)])];
        let p = plan(&req(Privacy::Cloud), &Strategy::MostCapable, "me", "me", &local, &peers);
        assert_eq!(ids(&p), vec!["mac:opencode", "me:ollama"]);
    }

    #[test]
    fn specific_target_filters() {
        let local = vec![provider("ollama", Locality::OnDevice, 2, true)];
        let peers = vec![peer("phone", vec![provider("aicore", Locality::OnDevice, 1, true)])];
        let p = plan(&req(Privacy::Mesh), &Strategy::Specific("phone".into()), "me", "me", &local, &peers);
        assert_eq!(ids(&p), vec!["phone:aicore"]);
        let p = plan(&req(Privacy::Mesh), &Strategy::Specific("me".into()), "me", "me", &local, &peers);
        assert_eq!(ids(&p), vec!["me:ollama"]);
    }

    #[test]
    fn offline_and_open_circuit_peers_are_skipped() {
        let mut offline = peer("a", vec![provider("p", Locality::OnDevice, 1, true)]);
        offline.online = false;
        let mut broken = peer("b", vec![provider("p", Locality::OnDevice, 1, true)]);
        broken.failures = CIRCUIT_OPEN_AFTER;
        let p = plan(&req(Privacy::Mesh), &Strategy::LocalFirst, "me", "me", &[], &[offline, broken]);
        assert!(p.candidates.is_empty());
        assert_eq!(p.rejected.len(), 2);
    }

    #[test]
    fn context_window_and_model_are_enforced() {
        let mut small = provider("nano", Locality::OnDevice, 1, true);
        small.max_context_tokens = Some(10);
        let mut r = req(Privacy::Mesh);
        r.prompt = "x".repeat(4_000);
        let p = plan(&r, &Strategy::LocalFirst, "me", "me", &[small.clone()], &[]);
        assert!(p.candidates.is_empty());
        small.max_context_tokens = None;
        let mut r = req(Privacy::Mesh);
        r.model = Some("other".into());
        assert!(plan(&r, &Strategy::LocalFirst, "me", "me", &[small], &[]).candidates.is_empty());
    }

    #[test]
    fn unready_providers_are_rejected_with_reason() {
        let local = vec![provider("nano", Locality::OnDevice, 1, false)];
        let p = plan(&req(Privacy::Mesh), &Strategy::LocalFirst, "me", "me", &local, &[]);
        assert!(p.candidates.is_empty());
        assert!(p.rejected[0].reason.contains("not ready"));
    }
}
