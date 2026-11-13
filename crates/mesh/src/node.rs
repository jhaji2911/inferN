//! The mesh node: identity, discovery, pairing, sealed server, peer health and
//! privacy-gated inference routing. One `Node` runs identically on a Mac and
//! inside the Android app.

use crate::{
    audit::{self, AuditLog},
    discovery::{self, Found},
    identity::Identity,
    pairing::{self, PairFinishReq, PairFinishResp, PairStartReq, PairStartResp},
    protocol::*,
    providers::{Provider, ProviderError},
    router::{self, PeerCaps, Rejection, Strategy},
    seal::{self, Envelope, ReplayGuard},
    trust::{TrustStore, TrustedPeer},
    util::{b64, clean_label, now_ms},
};
use axum::{
    extract::{FromRef, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const MAX_EVENTS: usize = 80;
const MAX_PAIR_SESSIONS: usize = 8;
const PAIR_SESSION_TTL: Duration = Duration::from_secs(30);
const GENERATE_TIMEOUT: Duration = Duration::from_secs(200);
const FAILURE_MEMORY: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct NodeConfig {
    pub data_dir: PathBuf,
    pub name: String,
    pub platform: String,
    pub bind: IpAddr,
    /// 0 picks a free port. If the preferred port is taken a free one is used.
    pub port: u16,
    pub discovery: bool,
    /// Serve this node's cloud-backed providers to paired peers that opt in.
    pub share_cloud_with_peers: bool,
    pub refresh_every: Duration,
}

impl NodeConfig {
    pub fn new(data_dir: impl Into<PathBuf>, name: impl Into<String>) -> Self {
        Self {
            data_dir: data_dir.into(),
            name: clean_label(&name.into(), 48),
            platform: std::env::consts::OS.to_string(),
            bind: IpAddr::from([0, 0, 0, 0]),
            port: DEFAULT_PORT,
            discovery: true,
            share_cloud_with_peers: true,
            refresh_every: Duration::from_secs(8),
        }
    }
}

// ---- views returned to the UI -------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub ts: u64,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct NearbyView {
    pub node_id: String,
    pub name: String,
    pub platform: String,
    pub addrs: Vec<String>,
    pub first_seen: u64,
    pub last_seen: u64,
    pub verified: bool,
    pub trusted: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PeerView {
    pub node_id: String,
    pub name: String,
    pub online: bool,
    pub rtt_ms: Option<u64>,
    pub failures: u32,
    pub last_error: Option<String>,
    pub addrs: Vec<String>,
    pub providers: Vec<ProviderInfo>,
    pub paired_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PairingView {
    pub code: String,
    pub expires_in_s: u64,
    pub attempts_left: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct SelfView {
    pub node_id: String,
    pub name: String,
    pub platform: String,
    pub port: u16,
    pub addrs: Vec<String>,
    pub providers: Vec<ProviderInfo>,
    pub pairing: Option<PairingView>,
    pub discovery: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub me: SelfView,
    pub nearby: Vec<NearbyView>,
    pub peers: Vec<PeerView>,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InferRequest {
    pub prompt: String,
    #[serde(default)]
    pub context: Vec<ContextItem>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub privacy: Privacy,
    #[serde(default)]
    pub strategy: Strategy,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServedBy {
    pub node_id: String,
    pub node_name: String,
    pub provider_id: String,
    pub provider_label: String,
    pub model: String,
    pub locality: Locality,
    pub remote: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RouteStep {
    pub node_name: String,
    pub provider: String,
    pub outcome: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct InferOutcome {
    pub text: String,
    pub served_by: ServedBy,
    pub latency_ms: u64,
    pub route: Vec<RouteStep>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InferFailure {
    pub message: String,
    pub route: Vec<RouteStep>,
    pub rejected: Vec<Rejection>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PairRequest {
    pub addrs: Vec<String>,
    pub code: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ForgetRequest {
    pub node_id: String,
}

// ---- internal state ----------------------------------------------------------

struct PairingWindow {
    code: String,
    expires: Instant,
    attempts_left: u8,
}

struct PairSession {
    key: Vec<u8>,
    initiator_id: String,
    initiator_name: String,
    /// Where the initiator says its AMP port is reachable, so the responder can
    /// dial back even when discovery does not cross the network.
    initiator_addrs: Vec<String>,
    created: Instant,
}

#[derive(Clone)]
struct Discovered {
    node_id: String,
    name: String,
    platform: String,
    addrs: Vec<String>,
    first_seen: u64,
    last_seen: u64,
    verified: bool,
    fullname: String,
}

#[derive(Default, Clone)]
struct PeerState {
    online: bool,
    rtt_ms: Option<u64>,
    failures: u32,
    failure_at: Option<Instant>,
    last_error: Option<String>,
    providers: Vec<ProviderInfo>,
}

pub struct Node {
    cfg: NodeConfig,
    identity: Identity,
    trust: Mutex<TrustStore>,
    providers: Vec<Arc<dyn Provider>>,
    local_infos: Mutex<Vec<ProviderInfo>>,
    pairing: Mutex<Option<PairingWindow>>,
    sessions: Mutex<HashMap<String, PairSession>>,
    replay: Mutex<ReplayGuard>,
    discovered: Mutex<HashMap<String, Discovered>>,
    peers: Mutex<HashMap<String, PeerState>>,
    events: Mutex<VecDeque<Event>>,
    audit: AuditLog,
    port: u16,
    discovery_status: Mutex<String>,
    mdns: Mutex<Option<mdns_sd::ServiceDaemon>>,
}

type ApiError = (StatusCode, String);

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_millis(1500))
        .timeout(timeout)
        .build()
}

fn http_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            format!("HTTP {code}: {}", body.trim())
        }
        other => other.to_string(),
    }
}

impl Node {
    pub async fn start(
        cfg: NodeConfig,
        providers: Vec<Arc<dyn Provider>>,
    ) -> Result<Arc<Node>, String> {
        std::fs::create_dir_all(&cfg.data_dir).map_err(|e| format!("data dir: {e}"))?;
        let identity = Identity::load_or_create(&cfg.data_dir).map_err(|e| format!("identity: {e}"))?;
        let trust = TrustStore::load(cfg.data_dir.join("peers.json"));

        let listener = match tokio::net::TcpListener::bind((cfg.bind, cfg.port)).await {
            Ok(l) => l,
            Err(_) => tokio::net::TcpListener::bind((cfg.bind, 0))
                .await
                .map_err(|e| format!("bind AMP port: {e}"))?,
        };
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();

        let node = Arc::new(Node {
            audit: AuditLog::new(cfg.data_dir.join("mesh-audit.jsonl")),
            cfg,
            identity,
            trust: Mutex::new(trust),
            providers,
            local_infos: Mutex::new(Vec::new()),
            pairing: Mutex::new(None),
            sessions: Mutex::new(HashMap::new()),
            replay: Mutex::new(ReplayGuard::default()),
            discovered: Mutex::new(HashMap::new()),
            peers: Mutex::new(HashMap::new()),
            events: Mutex::new(VecDeque::new()),
            port,
            discovery_status: Mutex::new("disabled".into()),
            mdns: Mutex::new(None),
        });

        {
            let n = node.clone();
            let _ = tokio::task::spawn_blocking(move || n.refresh_local()).await;
        }

        let app = peer_router()
            .merge(control_router::<Arc<Node>>())
            .layer(tower_http::cors::CorsLayer::permissive())
            .with_state(node.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        if node.cfg.discovery {
            node.start_discovery();
        }

        let weak = Arc::downgrade(&node);
        let every = node.cfg.refresh_every;
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                let Some(n) = weak.upgrade() else { break };
                let _ = tokio::task::spawn_blocking(move || {
                    n.refresh_local();
                    n.refresh_peers();
                    n.prune_discovery();
                })
                .await;
            }
        });

        node.emit("started", format!("Node {} listening on port {}", &node.id()[..8], port));
        Ok(node)
    }

    pub fn id(&self) -> &str {
        self.identity.node_id()
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn name(&self) -> &str {
        &self.cfg.name
    }

    fn emit(&self, kind: &str, message: String) {
        let mut events = self.events.lock().unwrap_or_else(|p| p.into_inner());
        events.push_front(Event { ts: now_ms(), kind: kind.into(), message });
        events.truncate(MAX_EVENTS);
    }

    fn signed_descriptor(&self) -> SignedDescriptor {
        let descriptor = Descriptor {
            amp: AMP_VERSION,
            node_id: self.id().to_string(),
            name: self.cfg.name.clone(),
            platform: self.cfg.platform.clone(),
        };
        let signature = self.identity.sign(descriptor.canonical().as_bytes());
        let pairing_open = self.pairing_view().is_some();
        SignedDescriptor {
            descriptor,
            signature,
            pairing_open,
            addrs: self.local_addrs(),
        }
    }

    /// IPv4 addresses where this node's AMP port listens, loopback excluded.
    pub fn local_addrs(&self) -> Vec<String> {
        if_addrs::get_if_addrs()
            .unwrap_or_default()
            .into_iter()
            .filter(|i| !i.is_loopback())
            .filter_map(|i| match i.ip() {
                IpAddr::V4(ip) => Some(format!("{ip}:{}", self.port)),
                IpAddr::V6(_) => None,
            })
            .collect()
    }

    // ---- local providers ------------------------------------------------------

    pub fn refresh_local(&self) {
        let infos: Vec<ProviderInfo> = self.providers.iter().map(|p| p.info()).collect();
        *self.local_infos.lock().unwrap_or_else(|p| p.into_inner()) = infos;
    }

    pub fn local_infos(&self) -> Vec<ProviderInfo> {
        self.local_infos.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn shared_providers(&self) -> Vec<ProviderInfo> {
        self.local_infos()
            .into_iter()
            .filter(|p| p.locality == Locality::OnDevice || self.cfg.share_cloud_with_peers)
            .collect()
    }

    // ---- discovery -----------------------------------------------------------

    fn start_discovery(self: &Arc<Self>) {
        let found_ref = Arc::downgrade(self);
        let lost_ref = Arc::downgrade(self);
        let result = discovery::start(
            self.id(),
            &self.cfg.name,
            self.port,
            move |found| {
                if let Some(node) = found_ref.upgrade() {
                    std::thread::spawn(move || node.on_found(found));
                }
            },
            move |fullname| {
                if let Some(node) = lost_ref.upgrade() {
                    node.on_lost(&fullname);
                }
            },
        );
        match result {
            Ok(daemon) => {
                *self.mdns.lock().unwrap_or_else(|p| p.into_inner()) = Some(daemon);
                *self.discovery_status.lock().unwrap_or_else(|p| p.into_inner()) = "active".into();
            }
            Err(e) => {
                self.emit("warning", format!("Discovery unavailable: {e}"));
                *self.discovery_status.lock().unwrap_or_else(|p| p.into_inner()) = format!("error: {e}");
            }
        }
    }

    fn fetch_descriptor(addr: &str) -> Result<SignedDescriptor, String> {
        agent(Duration::from_millis(2000))
            .get(&format!("http://{addr}/amp/v1/node"))
            .call()
            .map_err(http_err)?
            .into_json::<SignedDescriptor>()
            .map_err(|e| e.to_string())
    }

    fn on_found(&self, found: Found) {
        if found.node_id_hint == self.id() {
            return;
        }
        // Verify the advertised identity: the descriptor must be signed by the
        // key whose hex is the advertised id.
        let mut verified = None;
        for addr in &found.addrs {
            if let Ok(sd) = Self::fetch_descriptor(addr) {
                if sd.verify() && sd.descriptor.node_id == found.node_id_hint {
                    verified = Some(sd.descriptor);
                    break;
                }
            }
        }
        let trusted = self.trust.lock().unwrap_or_else(|p| p.into_inner()).get(&found.node_id_hint).is_some();
        let now = now_ms();
        let (name, platform) = match &verified {
            Some(d) => (clean_label(&d.name, 48), clean_label(&d.platform, 24)),
            None => (clean_label(&found.name_hint, 48), "unknown".into()),
        };
        let is_new;
        {
            let mut map = self.discovered.lock().unwrap_or_else(|p| p.into_inner());
            is_new = !map.contains_key(&found.node_id_hint);
            let entry = map.entry(found.node_id_hint.clone()).or_insert_with(|| Discovered {
                node_id: found.node_id_hint.clone(),
                name: name.clone(),
                platform: platform.clone(),
                addrs: vec![],
                first_seen: now,
                last_seen: now,
                verified: false,
                fullname: String::new(),
            });
            entry.name = name.clone();
            entry.platform = platform;
            entry.addrs = found.addrs.clone();
            entry.last_seen = now;
            entry.verified = verified.is_some();
            entry.fullname = found.fullname.clone();
        }
        if trusted {
            if let Some(addr) = found.addrs.first() {
                self.trust.lock().unwrap_or_else(|p| p.into_inner()).set_last_addr(&found.node_id_hint, addr);
            }
        }
        if is_new {
            let status = match (trusted, verified.is_some()) {
                (true, _) => "paired device",
                (false, true) => "unpaired, identity verified",
                (false, false) => "identity could not be verified",
            };
            self.emit("nearby", format!("{name} appeared nearby ({status})"));
        }
    }

    fn on_lost(&self, fullname: &str) {        let mut map = self.discovered.lock().unwrap_or_else(|p| p.into_inner());
        let id = map.iter().find(|(_, d)| d.fullname == fullname).map(|(id, _)| id.clone());
        if let Some(id) = id {
            if let Some(entry) = map.remove(&id) {
                drop(map);
                self.emit("nearby", format!("{} left the network", entry.name));
            }
        }
    }

    // ---- pairing -------------------------------------------------------------

    fn pairing_view(&self) -> Option<PairingView> {
        let guard = self.pairing.lock().unwrap_or_else(|p| p.into_inner());
        let window = guard.as_ref()?;
        let now = Instant::now();
        if window.expires <= now || window.attempts_left == 0 {
            return None;
        }
        Some(PairingView {
            code: window.code.clone(),
            expires_in_s: (window.expires - now).as_secs(),
            attempts_left: window.attempts_left,
        })
    }

    /// Starts a pairing window: shows a one-time code for the other device.
    pub fn open_pairing(&self) -> PairingView {
        let code = pairing::random_code();
        *self.pairing.lock().unwrap_or_else(|p| p.into_inner()) = Some(PairingWindow {
            code,
            expires: Instant::now() + Duration::from_secs(pairing::CODE_TTL_SECS),
            attempts_left: pairing::MAX_ATTEMPTS,
        });
        self.emit("pairing", "Pairing code opened (valid for 2 minutes)".into());
        self.pairing_view().expect("window was just opened")
    }

    pub fn close_pairing(&self) {
        *self.pairing.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Pairs with a device by trying each address. Blocking.
    pub fn pair_blocking(&self, addrs: &[String], code: &str) -> Result<TrustedPeer, String> {
        let mut last = "no address to try".to_string();
        for addr in addrs {
            match self.pair_one(addr, code) {
                Ok(peer) => return Ok(peer),
                Err(e) if e.starts_with("rejected:") => return Err(e),
                Err(e) => last = format!("{addr}: {e}"),
            }
        }
        Err(last)
    }

    fn pair_one(&self, addr: &str, code: &str) -> Result<TrustedPeer, String> {
        let base = format!("http://{addr}/amp/v1");
        let responder = Self::fetch_descriptor(addr)?;
        if !responder.verify() {
            return Err("responder identity signature is invalid".into());
        }
        let responder_id = responder.descriptor.node_id.clone();
        if responder_id == self.id() {
            return Err("cannot pair a node with itself".into());
        }

        let (state, msg) = pairing::start(true, code.trim(), self.id(), &responder_id);
        let start: PairStartResp = agent(Duration::from_secs(5))
            .post(&format!("{base}/pair/start"))
            .send_json(PairStartReq { initiator: self.signed_descriptor(), spake: msg })
            .map_err(|e| match e {
                ureq::Error::Status(403, _) => "rejected: that device is not accepting pairing right now".to_string(),
                other => http_err(other),
            })?
            .into_json()
            .map_err(|e| e.to_string())?;
        let key = pairing::finish(state, &start.spake)?;
        let proof = hex::encode(pairing::confirm_mac(&key, "I", self.id(), &responder_id));
        let finish: PairFinishResp = agent(Duration::from_secs(5))
            .post(&format!("{base}/pair/finish"))
            .send_json(PairFinishReq { session: start.session, confirm: proof })
            .map_err(|e| match e {
                ureq::Error::Status(403, _) => "rejected: wrong code or pairing window closed".to_string(),
                other => http_err(other),
            })?
            .into_json()
            .map_err(|e| e.to_string())?;
        if !pairing::verify_confirm(&key, "R", self.id(), &responder_id, &finish.confirm) {
            return Err("rejected: the other device failed key confirmation".into());
        }
        let peer = TrustedPeer {
            node_id: responder_id.clone(),
            name: clean_label(&responder.descriptor.name, 48),
            psk: pairing::derive_psk(&key, self.id(), &responder_id),
            paired_at: now_ms(),
            last_addr: Some(addr.to_string()),
            addrs: std::iter::once(addr.to_string())
                .chain(responder.addrs.iter().cloned())
                .collect(),
        };
        self.trust
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(peer.clone())
            .map_err(|e| format!("could not save pairing: {e}"))?;
        self.emit("paired", format!("Paired with {}", peer.name));
        Ok(peer)
    }

    pub fn forget(&self, node_id: &str) -> Result<bool, String> {
        let removed = self
            .trust
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(node_id)
            .map_err(|e| e.to_string())?;
        self.peers.lock().unwrap_or_else(|p| p.into_inner()).remove(node_id);
        if removed {
            self.emit("paired", "Removed a paired device".into());
        }
        Ok(removed)
    }

    /// Drop discovery entries that have not been re-announced recently. mDNS
    /// never sends a goodbye when a peer is killed, so dead nodes would linger.
    fn prune_discovery(&self) {
        let now = now_ms();
        let mut gone = Vec::new();
        {
            let mut map = self.discovered.lock().unwrap_or_else(|p| p.into_inner());
            map.retain(|_, d| {
                let fresh = now.saturating_sub(d.last_seen) < 90_000;
                if !fresh {
                    gone.push(d.name.clone());
                }
                fresh
            });
        }
        for name in gone {
            self.emit("nearby", format!("{name} left the network"));
        }
    }

    pub fn discovered_addrs(&self, node_id: &str) -> Vec<String> {
        self.discovered
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(node_id)
            .map(|d| d.addrs.clone())
            .unwrap_or_default()
    }

    // ---- peers ---------------------------------------------------------------

    fn peer_addrs(&self, peer: &TrustedPeer) -> Vec<String> {
        let mut addrs = self.discovered_addrs(&peer.node_id);
        for candidate in peer.addrs.iter().chain(peer.last_addr.iter()) {
            if !addrs.contains(candidate) {
                addrs.push(candidate.clone());
            }
        }
        addrs
    }

    /// Sends a sealed operation to a paired peer. Blocking.
    fn rpc(&self, peer_id: &str, op: &Op, timeout: Duration) -> Result<(Reply, u64), String> {
        let peer = self
            .trust
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(peer_id)
            .cloned()
            .ok_or_else(|| "not a paired device".to_string())?;
        let body = serde_json::to_vec(op).map_err(|e| e.to_string())?;
        let env = seal::seal(&peer.psk, self.id(), peer_id, now_ms(), "", &body)?;
        let mut last = "no known address".to_string();
        for addr in self.peer_addrs(&peer) {
            let started = Instant::now();
            let response = agent(timeout).post(&format!("http://{addr}/amp/v1/sealed")).send_json(&env);
            match response {
                Ok(resp) => {
                    let renv: Envelope = resp.into_json().map_err(|e| e.to_string())?;
                    if renv.from != peer_id || renv.to != self.id() {
                        return Err("reply was not addressed correctly".into());
                    }
                    if now_ms().abs_diff(renv.ts) > seal::MAX_SKEW_MS {
                        return Err("reply timestamp is outside the freshness window".into());
                    }
                    let plain = seal::open(&peer.psk, &renv, &env.nonce)?;
                    let reply: Reply = serde_json::from_slice(&plain).map_err(|e| e.to_string())?;
                    self.trust.lock().unwrap_or_else(|p| p.into_inner()).set_last_addr(peer_id, &addr);
                    return Ok((reply, started.elapsed().as_millis() as u64));
                }
                Err(e) => last = format!("{addr}: {}", http_err(e)),
            }
        }
        Err(last)
    }

    /// Refreshes liveness and capabilities of every paired peer. Blocking.
    pub fn refresh_peers(&self) {
        let peers = self.trust.lock().unwrap_or_else(|p| p.into_inner()).list();
        for peer in peers {
            let result = self.rpc(&peer.node_id, &Op::Capabilities, Duration::from_millis(2500));
            let mut transition: Option<String> = None;
            {
                let mut map = self.peers.lock().unwrap_or_else(|p| p.into_inner());
                let state = map.entry(peer.node_id.clone()).or_default();
                match result {
                    Ok((Reply::Capabilities { capabilities }, rtt)) => {
                        if !state.online {
                            transition = Some(format!("{} is online", peer.name));
                        }
                        state.online = true;
                        state.rtt_ms = Some(rtt);
                        state.last_error = None;
                        state.providers = capabilities.providers;
                        if state.failure_at.map(|t| t.elapsed() > FAILURE_MEMORY).unwrap_or(true) {
                            state.failures = 0;
                        }
                    }
                    Ok((other, _)) => {
                        state.online = false;
                        state.last_error = Some(format!("unexpected reply: {other:?}"));
                    }
                    Err(e) => {
                        if state.online {
                            transition = Some(format!("{} went offline", peer.name));
                        }
                        state.online = false;
                        state.last_error = Some(e);
                    }
                }
            }
            if let Some(message) = transition {
                self.emit("peer", message);
            }
        }
    }

    /// Refresh peers now, from async code.
    pub async fn refresh_now(self: &Arc<Self>) {
        let n = self.clone();
        let _ = tokio::task::spawn_blocking(move || {
            n.refresh_local();
            n.refresh_peers();
        })
        .await;
    }

    fn peer_caps(&self) -> Vec<PeerCaps> {
        let trusted = self.trust.lock().unwrap_or_else(|p| p.into_inner()).list();
        let states = self.peers.lock().unwrap_or_else(|p| p.into_inner()).clone();
        trusted
            .into_iter()
            .map(|peer| {
                let state = states.get(&peer.node_id).cloned().unwrap_or_default();
                PeerCaps {
                    node_id: peer.node_id,
                    name: peer.name,
                    online: state.online,
                    rtt_ms: state.rtt_ms,
                    failures: state.failures,
                    providers: state.providers,
                }
            })
            .collect()
    }

    fn note_peer_failure(&self, node_id: &str, error: &str) {
        let mut map = self.peers.lock().unwrap_or_else(|p| p.into_inner());
        let state = map.entry(node_id.to_string()).or_default();
        state.failures += 1;
        state.failure_at = Some(Instant::now());
        state.last_error = Some(error.to_string());
    }

    fn note_peer_success(&self, node_id: &str) {
        let mut map = self.peers.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(state) = map.get_mut(node_id) {
            state.failures = 0;
        }
    }

    // ---- snapshot ------------------------------------------------------------

    pub fn snapshot(&self) -> Snapshot {
        let addrs = self.local_addrs();
        let me = SelfView {
            node_id: self.id().to_string(),
            name: self.cfg.name.clone(),
            platform: self.cfg.platform.clone(),
            port: self.port,
            addrs,
            providers: self.local_infos(),
            pairing: self.pairing_view(),
            discovery: self.discovery_status.lock().unwrap_or_else(|p| p.into_inner()).clone(),
        };

        let trusted = self.trust.lock().unwrap_or_else(|p| p.into_inner()).list();
        let trusted_ids: Vec<&str> = trusted.iter().map(|p| p.node_id.as_str()).collect();
        let mut nearby: Vec<NearbyView> = self
            .discovered
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(|d| NearbyView {
                node_id: d.node_id.clone(),
                name: d.name.clone(),
                platform: d.platform.clone(),
                addrs: d.addrs.clone(),
                first_seen: d.first_seen,
                last_seen: d.last_seen,
                verified: d.verified,
                trusted: trusted_ids.contains(&d.node_id.as_str()),
            })
            .collect();
        nearby.sort_by(|a, b| a.name.cmp(&b.name));

        let states = self.peers.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let peers = trusted
            .iter()
            .map(|peer| {
                let state = states.get(&peer.node_id).cloned().unwrap_or_default();
                PeerView {
                    node_id: peer.node_id.clone(),
                    name: peer.name.clone(),
                    online: state.online,
                    rtt_ms: state.rtt_ms,
                    failures: state.failures,
                    last_error: state.last_error,
                    addrs: self.peer_addrs(peer),
                    providers: state.providers,
                    paired_at: peer.paired_at,
                }
            })
            .collect();

        let events = self.events.lock().unwrap_or_else(|p| p.into_inner()).iter().cloned().collect();
        Snapshot { me, nearby, peers, events }
    }

    // ---- inference -----------------------------------------------------------

    fn provider(&self, id: &str) -> Option<&Arc<dyn Provider>> {
        self.providers.iter().find(|p| p.id() == id)
    }

    fn execute(&self, node_id: Option<&str>, provider_id: &str, req: &GenerateRequest) -> Result<GenerateResponse, ProviderError> {
        match node_id {
            None => self
                .provider(provider_id)
                .ok_or_else(|| ProviderError::Unavailable("provider is not installed".into()))?
                .generate(req),
            Some(peer_id) => {
                let op = Op::Generate { request: req.clone(), provider_id: provider_id.to_string() };
                match self.rpc(peer_id, &op, GENERATE_TIMEOUT) {
                    Ok((Reply::Generated { response }, _)) => Ok(response),
                    Ok((Reply::Error { code, message }, _)) => Err(match code.as_str() {
                        "unavailable" | "forbidden" => ProviderError::Unavailable(message),
                        "busy" => ProviderError::Busy(message),
                        _ => ProviderError::Failed(message),
                    }),
                    Ok((other, _)) => Err(ProviderError::Failed(format!("unexpected reply {other:?}"))),
                    Err(e) => Err(ProviderError::Failed(e)),
                }
            }
        }
    }

    pub async fn infer(self: &Arc<Self>, req: InferRequest) -> Result<InferOutcome, InferFailure> {
        let generate = GenerateRequest {
            request_id: pairing::random_session(),
            prompt: req.prompt,
            context: req.context,
            model: req.model,
            max_output_tokens: req.max_output_tokens,
            privacy: req.privacy,
            origin: self.id().to_string(),
        };
        let plan = router::plan(
            &generate,
            &req.strategy,
            self.id(),
            &self.cfg.name,
            &self.local_infos(),
            &self.peer_caps(),
        );
        if plan.candidates.is_empty() {
            return Err(InferFailure {
                message: explain_no_candidates(&plan.rejected, generate.privacy),
                route: vec![],
                rejected: plan.rejected,
            });
        }

        let mut route = Vec::new();
        for candidate in plan.candidates {
            let node = self.clone();
            let request = generate.clone();
            let target = candidate.node_id.clone();
            let provider_id = candidate.provider.id.clone();
            let started = Instant::now();
            let result = tokio::task::spawn_blocking(move || node.execute(target.as_deref(), &provider_id, &request))
                .await
                .unwrap_or_else(|e| Err(ProviderError::Failed(e.to_string())));
            match result {
                Ok(response) => {
                    route.push(RouteStep {
                        node_name: candidate.node_name.clone(),
                        provider: candidate.provider.label.clone(),
                        outcome: "served".into(),
                    });
                    if let Some(id) = &candidate.node_id {
                        self.note_peer_success(id);
                    }
                    let served_by = ServedBy {
                        node_id: candidate.node_id.clone().unwrap_or_else(|| self.id().to_string()),
                        node_name: candidate.node_name.clone(),
                        provider_id: candidate.provider.id.clone(),
                        provider_label: candidate.provider.label.clone(),
                        model: response.model.clone(),
                        locality: candidate.provider.locality,
                        remote: candidate.node_id.is_some(),
                    };
                    self.audit.append(&json!({
                        "ts": now_ms(),
                        "role": "requested",
                        "request_id": generate.request_id,
                        "privacy": generate.privacy,
                        "prompt_sha256": audit::digest(&generate.prompt),
                        "served_by_node": served_by.node_id,
                        "provider": served_by.provider_id,
                        "locality": served_by.locality,
                        "latency_ms": started.elapsed().as_millis() as u64,
                        "attempts": route.len(),
                        "outcome": "served",
                    }));
                    return Ok(InferOutcome {
                        text: response.text,
                        served_by,
                        latency_ms: started.elapsed().as_millis() as u64,
                        route,
                    });
                }
                Err(error) => {
                    if let Some(id) = &candidate.node_id {
                        self.note_peer_failure(id, &error.to_string());
                    }
                    route.push(RouteStep {
                        node_name: candidate.node_name.clone(),
                        provider: candidate.provider.label.clone(),
                        outcome: error.to_string(),
                    });
                }
            }
        }
        self.audit.append(&json!({
            "ts": now_ms(),
            "role": "requested",
            "request_id": generate.request_id,
            "privacy": generate.privacy,
            "prompt_sha256": audit::digest(&generate.prompt),
            "attempts": route.len(),
            "outcome": "all providers failed",
        }));
        Err(InferFailure {
            message: "Every eligible provider failed.".into(),
            route,
            rejected: plan.rejected,
        })
    }

    // ---- server side of sealed ops --------------------------------------------

    fn handle_sealed(&self, env: Envelope) -> Result<Envelope, ApiError> {
        let forbidden = |m: &str| (StatusCode::FORBIDDEN, m.to_string());
        if env.to != self.id() {
            return Err(forbidden("not addressed to this node"));
        }
        let peer = self
            .trust
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&env.from)
            .cloned()
            .ok_or_else(|| forbidden("unknown peer"))?;
        // Authenticate first so unauthenticated callers cannot grow the replay cache.
        let plain = seal::open(&peer.psk, &env, "").map_err(|_| forbidden("authentication failed"))?;
        self.replay
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .check(&env.from, &env.nonce, env.ts, now_ms())
            .map_err(|e| forbidden(&e))?;
        let op: Op = serde_json::from_slice(&plain).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        let reply = self.dispatch(&peer, op);
        let body = serde_json::to_vec(&reply).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        seal::seal(&peer.psk, self.id(), &env.from, now_ms(), &env.nonce, &body)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
    }

    fn dispatch(&self, peer: &TrustedPeer, op: Op) -> Reply {
        match op {
            Op::Ping => Reply::Pong,
            Op::Capabilities => Reply::Capabilities {
                capabilities: Capabilities {
                    node_id: self.id().to_string(),
                    name: self.cfg.name.clone(),
                    platform: self.cfg.platform.clone(),
                    providers: self.shared_providers(),
                },
            },
            Op::Generate { request, provider_id } => self.serve_generate(peer, request, &provider_id),
        }
    }

    fn serve_generate(&self, peer: &TrustedPeer, request: GenerateRequest, provider_id: &str) -> Reply {
        let error = |code: &str, message: String| Reply::Error { code: code.into(), message };
        if request.privacy == Privacy::Device {
            return error("forbidden", "privacy=device requests cannot be served by another device".into());
        }
        let infos = self.shared_providers();
        let Some(info) = infos.iter().find(|i| i.id == provider_id) else {
            return error("unavailable", "that provider is not shared by this device".into());
        };
        if info.locality == Locality::Cloud && request.privacy != Privacy::Cloud {
            return error("forbidden", "this provider is cloud-backed; the request did not allow cloud".into());
        }
        if !info.ready {
            return error("unavailable", info.detail.clone());
        }
        let Some(provider) = self.provider(provider_id) else {
            return error("unavailable", "provider missing".into());
        };
        let started = Instant::now();
        let outcome = provider.generate(&request);
        let (label, reply) = match outcome {
            Ok(response) => ("served", Reply::Generated { response }),
            Err(ProviderError::Unavailable(m)) => ("unavailable", error("unavailable", m)),
            Err(ProviderError::Busy(m)) => ("busy", error("busy", m)),
            Err(ProviderError::Failed(m)) => ("failed", error("failed", m)),
        };
        self.audit.append(&json!({
            "ts": now_ms(),
            "role": "served",
            "request_id": request.request_id,
            "for_peer": peer.node_id,
            "privacy": request.privacy,
            "prompt_sha256": audit::digest(&request.prompt),
            "provider": provider_id,
            "locality": info.locality,
            "latency_ms": started.elapsed().as_millis() as u64,
            "outcome": label,
        }));
        self.emit("served", format!("{label}: inference for {} via {}", peer.name, info.label));
        reply
    }
}

fn explain_no_candidates(rejected: &[Rejection], privacy: Privacy) -> String {
    if rejected.is_empty() {
        return "No inference provider is available on this device or on paired devices.".into();
    }
    let cloud_blocked = rejected.iter().any(|r| r.reason.contains("excludes cloud"));
    let mut text = String::from("No eligible provider. ");
    text.push_str(
        &rejected
            .iter()
            .take(5)
            .map(|r| format!("{} — {}", r.who, r.reason))
            .collect::<Vec<_>>()
            .join("; "),
    );
    if cloud_blocked && privacy != Privacy::Cloud {
        text.push_str(". Allow cloud-backed providers for this request, or run an on-device model.");
    }
    text
}

// ---- routers ---------------------------------------------------------------

fn peer_router() -> Router<Arc<Node>> {
    Router::new()
        .route("/amp/v1/node", get(h_node))
        .route("/amp/v1/pair/start", post(h_pair_start))
        .route("/amp/v1/pair/finish", post(h_pair_finish))
        .route("/amp/v1/sealed", post(h_sealed))
}

/// Control routes for the operator console. Generic over the app state so it
/// can be served directly by the node or nested under a larger app whose state
/// can produce an `Arc<Node>`.
pub fn control_router<S>() -> Router<S>
where
    Arc<Node>: FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/state", get(h_state::<S>))
        .route("/providers", get(h_providers::<S>))
        .route("/pairing/open", post(h_pairing_open::<S>))
        .route("/pairing/close", post(h_pairing_close::<S>))
        .route("/pairing", post(h_pair::<S>))
        .route("/pairing/forget", post(h_forget::<S>))
        .route("/infer", post(h_infer::<S>))
}

// ---- peer handlers ---------------------------------------------------------

async fn h_node(State(n): State<Arc<Node>>) -> Json<SignedDescriptor> {
    Json(n.signed_descriptor())
}

async fn h_pair_start(
    State(n): State<Arc<Node>>,
    Json(req): Json<PairStartReq>,
) -> Result<Json<PairStartResp>, ApiError> {
    let closed = || (StatusCode::FORBIDDEN, "pairing is not open".to_string());
    if !req.initiator.verify() {
        return Err((StatusCode::BAD_REQUEST, "initiator identity signature is invalid".into()));
    }
    let code = {
        let guard = n.pairing.lock().unwrap_or_else(|p| p.into_inner());
        match guard.as_ref() {
            Some(w) if w.expires > Instant::now() && w.attempts_left > 0 => w.code.clone(),
            _ => return Err(closed()),
        }
    };
    let initiator_id = req.initiator.descriptor.node_id.clone();
    if initiator_id == n.id() {
        return Err((StatusCode::BAD_REQUEST, "cannot pair a node with itself".into()));
    }
    let (state, msg) = pairing::start(false, &code, &initiator_id, n.id());
    let key = pairing::finish(state, &req.spake).map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    let mut sessions = n.sessions.lock().unwrap_or_else(|p| p.into_inner());
    sessions.retain(|_, s| s.created.elapsed() < PAIR_SESSION_TTL);
    if sessions.len() >= MAX_PAIR_SESSIONS {
        return Err((StatusCode::TOO_MANY_REQUESTS, "too many pairing attempts in progress".into()));
    }
    let session = pairing::random_session();
    sessions.insert(
        session.clone(),
        PairSession {
            key,
            initiator_id,
            initiator_name: clean_label(&req.initiator.descriptor.name, 48),
            initiator_addrs: req.initiator.addrs.clone(),
            created: Instant::now(),
        },
    );
    Ok(Json(PairStartResp { session, spake: msg }))
}

async fn h_pair_finish(
    State(n): State<Arc<Node>>,
    Json(req): Json<PairFinishReq>,
) -> Result<Json<PairFinishResp>, ApiError> {
    let forbidden = || (StatusCode::FORBIDDEN, "pairing failed".to_string());
    let session = n
        .sessions
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&req.session)
        .filter(|s| s.created.elapsed() < PAIR_SESSION_TTL)
        .ok_or_else(forbidden)?;

    if !pairing::verify_confirm(&session.key, "I", &session.initiator_id, n.id(), &req.confirm) {
        let mut guard = n.pairing.lock().unwrap_or_else(|p| p.into_inner());
        let closed = if let Some(window) = guard.as_mut() {
            window.attempts_left = window.attempts_left.saturating_sub(1);
            window.attempts_left == 0
        } else {
            false
        };
        if closed {
            *guard = None;
        }
        drop(guard);
        n.emit("warning", "A pairing attempt used the wrong code".into());
        return Err(forbidden());
    }

    let peer = TrustedPeer {
        node_id: session.initiator_id.clone(),
        name: session.initiator_name.clone(),
        psk: pairing::derive_psk(&session.key, &session.initiator_id, n.id()),
        paired_at: now_ms(),
        last_addr: session.initiator_addrs.first().cloned(),
        addrs: session.initiator_addrs.clone(),
    };
    n.trust
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(peer.clone())
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    n.close_pairing();
    n.emit("paired", format!("Paired with {}", peer.name));
    let confirm = hex::encode(pairing::confirm_mac(&session.key, "R", &session.initiator_id, n.id()));
    Ok(Json(PairFinishResp { confirm }))
}

async fn h_sealed(State(n): State<Arc<Node>>, Json(env): Json<Envelope>) -> Result<Json<Envelope>, ApiError> {
    let node = n.clone();
    tokio::task::spawn_blocking(move || node.handle_sealed(env))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
}

// ---- control handlers -------------------------------------------------------

async fn h_state<S>(State(state): State<S>) -> Json<Snapshot>
where
    Arc<Node>: FromRef<S>,
{
    Json(Arc::<Node>::from_ref(&state).snapshot())
}

async fn h_providers<S>(State(state): State<S>) -> Json<Vec<ProviderInfo>>
where
    Arc<Node>: FromRef<S>,
{
    Json(Arc::<Node>::from_ref(&state).local_infos())
}

async fn h_pairing_open<S>(State(state): State<S>) -> Json<PairingView>
where
    Arc<Node>: FromRef<S>,
{
    Json(Arc::<Node>::from_ref(&state).open_pairing())
}

async fn h_pairing_close<S>(State(state): State<S>) -> Json<serde_json::Value>
where
    Arc<Node>: FromRef<S>,
{
    Arc::<Node>::from_ref(&state).close_pairing();
    Json(json!({ "status": "closed" }))
}

async fn h_pair<S>(
    State(state): State<S>,
    Json(req): Json<PairRequest>,
) -> Result<Json<serde_json::Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let result = tokio::task::spawn_blocking(move || node.pair_blocking(&req.addrs, &req.code))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    match result {
        Ok(peer) => Ok(Json(json!({ "status": "paired", "node_id": peer.node_id, "name": peer.name }))),
        Err(e) => Err((StatusCode::BAD_REQUEST, e)),
    }
}

async fn h_forget<S>(
    State(state): State<S>,
    Json(req): Json<ForgetRequest>,
) -> Result<Json<serde_json::Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let removed = Arc::<Node>::from_ref(&state)
        .forget(&req.node_id)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({ "removed": removed })))
}

async fn h_infer<S>(
    State(state): State<S>,
    Json(req): Json<InferRequest>,
) -> Result<Json<InferOutcome>, (StatusCode, Json<InferFailure>)>
where
    Arc<Node>: FromRef<S>,
{
    match Arc::<Node>::from_ref(&state).infer(req).await {
        Ok(outcome) => Ok(Json(outcome)),
        Err(failure) => Err((StatusCode::BAD_GATEWAY, Json(failure))),
    }
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn check<T: Send + Sync>() {}
    check::<Node>();
    let _ = b64;
}
