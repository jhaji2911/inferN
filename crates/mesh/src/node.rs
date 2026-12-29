//! The mesh node: identity, discovery, pairing, sealed server, peer health and
//! privacy-gated inference routing. One `Node` runs identically on a Mac and
//! inside the Android app.

#[path = "node_watch.rs"]
mod watching;
#[path = "node_device.rs"]
mod devices;
#[path = "node_hooks.rs"]
mod webhooks;

use crate::{
    audit::{self, AuditLog},
    discovery::{self, Found},
    identity::Identity,
    knowledge::{Abstraction, KnowledgeStore, LibraryStats, Term},
    ocr, vision,
    pairing::{self, PairFinishReq, PairFinishResp, PairStartReq, PairStartResp},
    protocol::*,
    providers::{Provider, ProviderError},
    router::{self, PeerCaps, Rejection, Strategy},
    seal::{self, Envelope, ReplayGuard},
    trust::{TrustStore, TrustedPeer},
    util::{b64, clean_label, now_ms},
    workflow::{self, Env, LlmCall, Run, WorkflowStore},
};
use axum::{
    extract::{DefaultBodyLimit, FromRef, State},
    http::StatusCode,
    response::sse::{Event as SseEvent, KeepAlive, Sse},
    routing::{get, post},
    Json, Router,
};
use futures_util::{stream, Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet, VecDeque},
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
/// Text packed into one replication reply before the requester asks again.
const SYNC_BATCH_BYTES: usize = 2 * 1024 * 1024;
/// Sealed envelopes carry inference prompts with retrieved context.
const MAX_SEALED_BYTES: usize = 8 * 1024 * 1024;
const RETRIEVED_PASSAGES: usize = 4;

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
    /// An alert nobody has answered for this long is sent out again as
    /// `alert.unacknowledged`, so a webhook can call someone.
    pub escalate_after: Duration,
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
            escalate_after: Duration::from_secs(10 * 60),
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
    /// Text recognition engine this peer offers, if any.
    pub ocr: Option<String>,
    /// Vision model this peer can run on photos, if any.
    pub vision: Option<String>,
    /// What this peer is watching (as of its last capabilities).
    pub watches: Vec<crate::watch::WatchSummary>,
    /// The equipment this peer can sense and act on (as of its last capabilities).
    pub devices: Vec<crate::device::DeviceSummary>,
    /// Whether the peer's source library matches this node's. `None` until known.
    pub knowledge_synced: Option<bool>,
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
    /// Text recognition engine on this device, if any.
    pub ocr: Option<String>,
    /// Vision model on this device, if any.
    pub vision: Option<String>,
    /// What the capability probe found for each local model.
    pub checks: Vec<ProviderCheck>,
}

/// The outcome of asking a model to do a small, checkable job: read a short
/// report and answer in JSON that must match a schema.
#[derive(Debug, Clone, Serialize)]
pub struct ProviderCheck {
    pub provider_id: String,
    pub model: String,
    /// It produced valid, correct JSON.
    pub structured: bool,
    pub attempts: u32,
    pub ms: u64,
    pub detail: String,
    pub at: u64,
    /// False when the model could not be asked (busy, backgrounded), so it is retried.
    pub definitive: bool,
}

/// A device that asked to connect and is waiting for the code on this screen.
#[derive(Debug, Clone, Serialize)]
pub struct PairRequestView {
    pub node_id: String,
    pub name: String,
    pub ts: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AnalysisStatus {
    pub running: bool,
    pub done: usize,
    pub total: usize,
    pub failed: usize,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub me: SelfView,
    pub nearby: Vec<NearbyView>,
    pub peers: Vec<PeerView>,
    pub events: Vec<Event>,
    pub knowledge: LibraryStats,
    pub pair_requests: Vec<PairRequestView>,
    /// Open alerts, and ones acknowledged in the last ten minutes.
    pub alerts: Vec<crate::watch::Alert>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplicaView {
    pub node_id: String,
    pub name: String,
    pub online: bool,
    pub in_sync: Option<bool>,
}

fn yes() -> bool {
    true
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
    /// Hybrid-reasoning models think only when explicitly requested.
    #[serde(default, alias = "think")]
    pub reasoning: bool,
    /// Replace the default assistant instructions.
    #[serde(default)]
    pub system: Option<String>,
    /// A JSON Schema the answer must satisfy.
    #[serde(default)]
    pub format: Option<serde_json::Value>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub seed: Option<i64>,
    #[serde(default)]
    pub privacy: Privacy,
    #[serde(default)]
    pub strategy: Strategy,
    /// Ground the answer in this node's source library when the caller sent
    /// no context of its own. On by default.
    #[serde(default = "yes")]
    pub retrieve: bool,
    /// What to search the library for. Defaults to the prompt; a chat client
    /// sends the latest question here and the whole conversation as the prompt.
    #[serde(default)]
    pub query: Option<String>,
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
    /// How well the answer is grounded in the sources it was given; absent
    /// when the library was not used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<crate::confidence::Confidence>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InferFailure {
    pub message: String,
    pub route: Vec<RouteStep>,
    pub rejected: Vec<Rejection>,
}

/// Updates sent while an inference is dispatched, in addition to its final
/// outcome. Local Ollama can stream tokens; remote providers report attempts.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InferUpdate {
    Started { request_id: String },
    /// Passages retrieved from the source library for this request.
    Context { items: Vec<ContextItem> },
    Candidates { count: usize },
    Attempt { node_name: String, provider: String },
    Token { delta: String },
    Done { outcome: InferOutcome },
    Failed { failure: InferFailure },
}

#[derive(Clone)]
pub struct InferPublisher(std::sync::Arc<dyn Fn(InferUpdate) + Send + Sync>);

impl InferPublisher {
    pub fn new(callback: impl Fn(InferUpdate) + Send + Sync + 'static) -> Self {
        Self(std::sync::Arc::new(callback))
    }

    fn send(&self, update: InferUpdate) {
        (self.0)(update);
    }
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
    knowledge_digest: Option<String>,
    ocr: Option<String>,
    vision: Option<String>,
    watches: Vec<crate::watch::WatchSummary>,
    devices: Vec<crate::device::DeviceSummary>,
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
    live_events: tokio::sync::broadcast::Sender<Event>,
    audit: AuditLog,
    knowledge: KnowledgeStore,
    workflows: WorkflowStore,
    watches: crate::watch::WatchStore,
    devices: crate::device::DeviceStore,
    hooks: Arc<crate::hooks::HookStore>,
    checks: Mutex<HashMap<String, ProviderCheck>>,
    verifying: Mutex<HashSet<String>>,
    analysis: Mutex<AnalysisStatus>,
    pair_requests: Mutex<Vec<PairRequestView>>,
    last_pair_request: Mutex<Option<Instant>>,
    syncing: Mutex<HashSet<String>>,
    port: u16,
    discovery_status: Mutex<String>,
    mdns: Mutex<Option<mdns_sd::ServiceDaemon>>,
    /// The peer/control HTTP server; aborted on shutdown to free the port.
    server_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    stopped: std::sync::atomic::AtomicBool,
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

        let (live_events, _) = tokio::sync::broadcast::channel(64);
        let node = Arc::new(Node {
            audit: AuditLog::new(cfg.data_dir.join("mesh-audit.jsonl")),
            knowledge: KnowledgeStore::open(cfg.data_dir.join("knowledge")),
            workflows: WorkflowStore::open(cfg.data_dir.join("workflows")),
            watches: crate::watch::WatchStore::open(cfg.data_dir.join("watches.json")),
            devices: crate::device::DeviceStore::open(cfg.data_dir.join("devices.json")),
            hooks: Arc::new(crate::hooks::HookStore::open(cfg.data_dir.join("hooks.json"))),
            checks: Mutex::new(HashMap::new()),
            verifying: Mutex::new(HashSet::new()),
            analysis: Mutex::new(AnalysisStatus::default()),
            pair_requests: Mutex::new(Vec::new()),
            last_pair_request: Mutex::new(None),
            syncing: Mutex::new(HashSet::new()),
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
            live_events,
            port,
            discovery_status: Mutex::new("disabled".into()),
            mdns: Mutex::new(None),
            server_task: Mutex::new(None),
            stopped: std::sync::atomic::AtomicBool::new(false),
        });

        {
            let n = node.clone();
            let _ = tokio::task::spawn_blocking(move || n.refresh_local()).await;
        }

        // Other devices reach only the peer routes. The controls on the same
        // port are for this device's own window (the phone app uses them).
        let controls = control_router::<Arc<Node>>()
            .layer(axum::middleware::from_fn_with_state(false, crate::local_only::guard))
            .layer(crate::local_only::cors());
        let app = peer_router()
            .merge(controls)
            .with_state(node.clone());
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await;
        });
        *node.server_task.lock().unwrap_or_else(|p| p.into_inner()) = Some(server);

        if node.cfg.discovery {
            node.start_discovery();
        }

        // Load local models now so the first question is not the slow one.
        for provider in node.providers.iter().cloned() {
            std::thread::spawn(move || provider.warm());
        }

        let weak = Arc::downgrade(&node);
        let every = node.cfg.refresh_every;
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                let Some(n) = weak.upgrade() else { break };
                if n.is_stopped() {
                    break;
                }
                let _ = tokio::task::spawn_blocking(move || {
                    n.refresh_local();
                    n.refresh_peers();
                    n.prune_discovery();
                    n.verify_pending();
                    n.check_watches();
                    n.follow_up_alerts();
                    n.check_devices();
                    n.deliver_hooks();
                })
                .await;
            }
        });

        node.emit("started", format!("Node {} listening on port {}", &node.id()[..8], port));
        Ok(node)
    }

    /// Stop serving: close the peer port, withdraw from mDNS, end live event
    /// streams and the refresh loop. The node cannot be restarted; start a new one.
    pub fn shutdown(&self) {
        if self.stopped.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        if let Some(server) = self.server_task.lock().unwrap_or_else(|p| p.into_inner()).take() {
            server.abort();
        }
        if let Some(daemon) = self.mdns.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = daemon.shutdown();
        }
        self.close_pairing();
        // Wakes every open event stream so it notices the node has stopped.
        self.emit("stopped", "Node stopped".into());
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(std::sync::atomic::Ordering::SeqCst)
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

    pub fn subscribe_events(&self) -> tokio::sync::broadcast::Receiver<Event> {
        self.live_events.subscribe()
    }

    pub(crate) fn emit(&self, kind: &str, message: String) {
        let event = Event { ts: now_ms(), kind: kind.into(), message };
        let mut events = self.events.lock().unwrap_or_else(|p| p.into_inner());
        events.push_front(event.clone());
        events.truncate(MAX_EVENTS);
        drop(events);
        let _ = self.live_events.send(event);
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

    /// Local providers as peers and the router see them: a model that passed
    /// the JSON probe gains `structured`, one that failed it says so.
    pub fn local_infos(&self) -> Vec<ProviderInfo> {
        let checks = self.checks.lock().unwrap_or_else(|p| p.into_inner());
        self.local_infos
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .cloned()
            .map(|mut info| {
                if let Some(check) = checks.get(&info.id) {
                    if check.structured && !info.features.iter().any(|f| f == "structured") {
                        info.features.push("structured".into());
                    } else if !check.structured && check.definitive {
                        info.constraints.push(format!("failed the JSON check: {}", check.detail));
                    }
                }
                info
            })
            .collect()
    }

    pub fn checks(&self) -> Vec<ProviderCheck> {
        let mut all: Vec<_> = self.checks.lock().unwrap_or_else(|p| p.into_inner()).values().cloned().collect();
        all.sort_by(|a, b| a.provider_id.cmp(&b.provider_id));
        all
    }

    /// Ask one local model to do the probe job. Blocking.
    pub fn verify_provider(&self, id: &str) -> Result<ProviderCheck, String> {
        use serde_json::Value;
        let provider = self.provider(id).ok_or("There is no such model on this device.")?.clone();
        let info = provider.info();
        if !info.ready {
            return Err(format!("{} is not ready: {}", info.label, info.detail));
        }
        let schema = json!({
            "type": "object",
            "required": ["category", "count", "summary"],
            "additionalProperties": false,
            "properties": {
                "category": { "type": "string", "enum": ["electrical", "mechanical", "leak", "none"] },
                "count": { "type": "integer", "minimum": 0, "maximum": 99 },
                "summary": { "type": "string", "maxLength": 100 }
            }
        });
        let report = "Report: The walk-in cooler compressor tripped twice this morning. Two door seals are torn, and a small oil leak was found under the condenser.";
        let started = Instant::now();
        let mut feedback = String::new();
        let (mut passed, mut attempts, mut detail, mut definitive) = (false, 0, String::new(), true);
        for attempt in 1..=3 {
            attempts = attempt;
            let request = GenerateRequest {
                request_id: pairing::random_session(),
                prompt: format!("{report}\n\nAnswer with JSON: category is the main fault category, count is the number of torn door seals, summary is one short sentence.\nSchema: {schema}{feedback}"),
                system: Some("Reply with a single JSON object and nothing else.".into()),
                format: Some(schema.clone()),
                temperature: Some(0.0),
                seed: Some(42),
                max_output_tokens: Some(160),
                privacy: Privacy::Device,
                ..Default::default()
            };
            match provider.generate(&request) {
                Ok(reply) => {
                    let verdict = workflow::parse_json(&reply.text).and_then(|value: Value| {
                        let problems = workflow::schema_errors(&schema, &value);
                        if !problems.is_empty() {
                            Err(problems.join("; "))
                        } else if value["count"] != json!(2) {
                            Err(format!("it read the report wrongly (counted {} torn door seals, not 2)", value["count"]))
                        } else {
                            Ok(())
                        }
                    });
                    match verdict {
                        Ok(()) => {
                            (passed, detail) = (true, if attempt == 1 { "valid JSON and a correct reading on the first try".into() } else { format!("valid after {attempt} tries") });
                            break;
                        }
                        Err(problem) => {
                            detail = problem.clone();
                            feedback = format!("\nYour previous reply was rejected: {problem}. Reply again with valid JSON only.");
                        }
                    }
                }
                Err(e) => {
                    // Busy, backgrounded or over quota: not an answer about ability.
                    (detail, definitive) = (e.to_string(), false);
                    break;
                }
            }
        }
        let check = ProviderCheck {
            provider_id: id.to_string(),
            model: info.models.first().cloned().unwrap_or_default(),
            structured: passed,
            attempts,
            ms: started.elapsed().as_millis() as u64,
            detail,
            at: now_ms(),
            definitive,
        };
        self.checks.lock().unwrap_or_else(|p| p.into_inner()).insert(id.to_string(), check.clone());
        if definitive {
            self.emit(
                "model",
                format!("{} {}: {}", info.label, if passed { "passed the JSON check" } else { "failed the JSON check" }, check.detail),
            );
        }
        Ok(check)
    }

    /// Check every ready model that has not proven it can produce checked JSON.
    /// Models that could not be asked are retried after two minutes. Blocking.
    pub fn verify_pending(&self) {
        let due: Vec<String> = self
            .local_infos()
            .into_iter()
            .filter(|info| info.ready && !info.features.iter().any(|f| f == "structured"))
            .filter(|info| match self.checks.lock().unwrap_or_else(|p| p.into_inner()).get(&info.id) {
                None => true,
                Some(check) => !check.definitive && now_ms().saturating_sub(check.at) > 120_000,
            })
            .map(|info| info.id)
            .collect();
        for id in due {
            if !self.verifying.lock().unwrap_or_else(|p| p.into_inner()).insert(id.clone()) {
                continue;
            }
            let _ = self.verify_provider(&id);
            self.verifying.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
        }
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
        self.pair_requests.lock().unwrap_or_else(|p| p.into_inner()).clear();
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
        // Show it as connected now instead of at the next periodic refresh.
        self.refresh_peer(&peer);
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
    /// A paired device can now be reached at new addresses, such as its own
    /// offline hotspot. The addresses are only hints: requests are sealed with
    /// the pairing key and replies checked, so a wrong address just fails.
    /// Returns whether the device answered there. Blocking.
    pub fn add_peer_addrs(&self, node_id: &str, addrs: &[String]) -> Result<bool, String> {
        let peer = {
            let mut trust = self.trust.lock().unwrap_or_else(|p| p.into_inner());
            let mut peer = trust.get(node_id).cloned().ok_or("not a paired device")?;
            for addr in addrs.iter().rev() {
                if addr.parse::<std::net::SocketAddr>().is_err() {
                    return Err(format!("not an address: {addr}"));
                }
                peer.addrs.retain(|known| known != addr);
                peer.addrs.insert(0, addr.clone());
            }
            peer.addrs.truncate(8);
            trust.insert(peer.clone()).map_err(|e| e.to_string())?;
            peer
        };
        self.refresh_peer(&peer);
        Ok(self.peers.lock().unwrap_or_else(|p| p.into_inner()).get(node_id).map_or(false, |state| state.online))
    }

    pub fn refresh_peers(&self) {
        let peers = self.trust.lock().unwrap_or_else(|p| p.into_inner()).list();
        for peer in peers {
            self.refresh_peer(&peer);
        }
    }

    /// Liveness and capabilities of one paired peer. Blocking.
    fn refresh_peer(&self, peer: &TrustedPeer) {
        {
            let result = self.rpc(&peer.node_id, &Op::Capabilities, Duration::from_millis(2500));
            let mut transition: Option<String> = None;
            let mut remote_digest: Option<String> = None;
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
                        state.ocr = capabilities.ocr;
                        state.vision = capabilities.vision;
                        state.watches = capabilities.watches;
                        state.devices = capabilities.devices;
                        state.providers = capabilities.providers;
                        if !capabilities.knowledge_digest.is_empty() {
                            state.knowledge_digest = Some(capabilities.knowledge_digest.clone());
                            remote_digest = Some(capabilities.knowledge_digest);
                        }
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
            if remote_digest.is_some_and(|digest| digest != self.knowledge.digest()) {
                self.sync_from(&peer.node_id);
            }
        }
    }

    // ---- source library ------------------------------------------------------

    pub fn knowledge(&self) -> &KnowledgeStore {
        &self.knowledge
    }

    /// Pull whatever a paired peer holds that is newer than this replica.
    /// Blocking. Returns the number of sources that changed here.
    pub fn sync_from(&self, peer_id: &str) -> usize {
        if !self.syncing.lock().unwrap_or_else(|p| p.into_inner()).insert(peer_id.to_string()) {
            return 0;
        }
        let applied = self.pull_from(peer_id);
        self.syncing.lock().unwrap_or_else(|p| p.into_inner()).remove(peer_id);
        applied
    }

    fn pull_from(&self, peer_id: &str) -> usize {
        let Ok((Reply::KnowledgeManifest { entries }, _)) = self.rpc(peer_id, &Op::KnowledgeManifest, Duration::from_secs(8)) else {
            return 0;
        };
        let mut wanted = self.knowledge.wanted(&entries);
        let mut applied = 0;
        while !wanted.is_empty() {
            let ids: Vec<String> = wanted.iter().take(64).cloned().collect();
            let Ok((Reply::KnowledgeSources { sources }, _)) = self.rpc(peer_id, &Op::KnowledgeFetch { ids }, Duration::from_secs(60)) else {
                break;
            };
            if sources.is_empty() {
                break;
            }
            let received: HashSet<String> = sources.iter().map(|s| s.id.clone()).collect();
            applied += self.knowledge.merge(sources);
            wanted.retain(|id| !received.contains(id));
        }
        // The peer now matches this replica for everything it sent.
        if wanted.is_empty() {
            let digest = entries_digest_hint(&self.knowledge, &entries);
            if let Some(state) = self.peers.lock().unwrap_or_else(|p| p.into_inner()).get_mut(peer_id) {
                state.knowledge_digest = digest.or(state.knowledge_digest.take());
            }
        }
        if applied > 0 {
            let name = self.trust.lock().unwrap_or_else(|p| p.into_inner()).get(peer_id).map(|p| p.name.clone()).unwrap_or_else(|| "a paired device".into());
            self.emit("knowledge", format!("Synced {applied} source change{} from {name}", if applied == 1 { "" } else { "s" }));
        }
        applied
    }

    /// Pull from every online paired device. Blocking.
    pub fn sync_knowledge(&self) -> usize {
        let online: Vec<String> = self.peers.lock().unwrap_or_else(|p| p.into_inner()).iter().filter(|(_, s)| s.online).map(|(id, _)| id.clone()).collect();
        online.iter().map(|id| self.sync_from(id)).sum()
    }

    /// Record a local library change and tell online peers to pull it now.
    pub fn knowledge_changed(self: &Arc<Self>, message: String) {
        self.emit("knowledge", message);
        let node = self.clone();
        std::thread::spawn(move || {
            let online: Vec<String> = node.peers.lock().unwrap_or_else(|p| p.into_inner()).iter().filter(|(_, s)| s.online).map(|(id, _)| id.clone()).collect();
            for peer_id in online {
                let _ = node.rpc(&peer_id, &Op::KnowledgeNotify, Duration::from_secs(3));
            }
        });
    }

    pub fn knowledge_replicas(&self) -> Vec<ReplicaView> {
        let mine = self.knowledge.digest();
        let states = self.peers.lock().unwrap_or_else(|p| p.into_inner()).clone();
        self.trust
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .list()
            .into_iter()
            .map(|peer| {
                let state = states.get(&peer.node_id).cloned().unwrap_or_default();
                ReplicaView {
                    in_sync: state.knowledge_digest.as_ref().map(|digest| *digest == mine),
                    node_id: peer.node_id,
                    name: peer.name,
                    online: state.online,
                }
            })
            .collect()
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
            ocr: ocr::engine().map(|engine| engine.label()),
            vision: vision::engine(),
            checks: self.checks(),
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
        let library = self.knowledge.stats();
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
                    ocr: state.ocr.clone(),
                    vision: state.vision.clone(),
                    watches: state.watches.clone(),
                    devices: state.devices.clone(),
                    knowledge_synced: state.knowledge_digest.as_ref().map(|digest| *digest == library.digest),
                }
            })
            .collect();

        let events = self.events.lock().unwrap_or_else(|p| p.into_inner()).iter().cloned().collect();
        let now = now_ms();
        let pair_requests = if me.pairing.is_some() {
            self.pair_requests.lock().unwrap_or_else(|p| p.into_inner()).iter().filter(|r| now.saturating_sub(r.ts) < 120_000).cloned().collect()
        } else {
            Vec::new()
        };
        let alerts = self
            .watches
            .alerts()
            .into_iter()
            .filter(|a| a.acked_at.map_or(true, |at| now.saturating_sub(at) < 600_000))
            .take(10)
            .collect();
        Snapshot { me, nearby, peers, events, knowledge: library, pair_requests, alerts }
    }

    // ---- inference -----------------------------------------------------------

    fn provider(&self, id: &str) -> Option<&Arc<dyn Provider>> {
        self.providers.iter().find(|p| p.id() == id)
    }

    fn execute(&self, node_id: Option<&str>, provider_id: &str, req: &GenerateRequest, publisher: Option<&InferPublisher>) -> Result<GenerateResponse, ProviderError> {
        match node_id {
            None => self
                .provider(provider_id)
                .ok_or_else(|| ProviderError::Unavailable("provider is not installed".into()))?
                .generate_stream(req, &mut |delta| {
                    if let Some(publisher) = publisher {
                        publisher.send(InferUpdate::Token { delta: delta.to_string() });
                    }
                }),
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
        self.infer_live(req, None).await
    }

    pub async fn infer_live(self: &Arc<Self>, req: InferRequest, publisher: Option<InferPublisher>) -> Result<InferOutcome, InferFailure> {
        let retrieved = req.context.is_empty() && req.retrieve;
        let context = if retrieved {
            self.knowledge.search(req.query.as_deref().unwrap_or(&req.prompt), RETRIEVED_PASSAGES)
        } else {
            req.context
        };
        let generate = GenerateRequest {
            request_id: pairing::random_session(),
            prompt: req.prompt,
            context,
            model: req.model,
            max_output_tokens: req.max_output_tokens,
            reasoning: req.reasoning,
            privacy: req.privacy,
            origin: self.id().to_string(),
            system: req.system,
            format: req.format,
            temperature: req.temperature,
            seed: req.seed,
        };
        if let Some(publisher) = publisher.as_ref() {
            publisher.send(InferUpdate::Started { request_id: generate.request_id.clone() });
            publisher.send(InferUpdate::Context { items: generate.context.clone() });
        }
        let plan = router::plan(
            &generate,
            &req.strategy,
            self.id(),
            &self.cfg.name,
            &self.local_infos(),
            &self.peer_caps(),
        );
        if plan.candidates.is_empty() {
            let failure = InferFailure {
                message: explain_no_candidates(&plan.rejected, generate.privacy),
                route: vec![],
                rejected: plan.rejected,
            };
            if let Some(publisher) = publisher.as_ref() {
                publisher.send(InferUpdate::Failed { failure: failure.clone() });
            }
            return Err(failure);
        }
        if let Some(publisher) = publisher.as_ref() {
            publisher.send(InferUpdate::Candidates { count: plan.candidates.len() });
        }

        let mut route = Vec::new();
        for candidate in plan.candidates {
            let node = self.clone();
            let request = generate.clone();
            let target = candidate.node_id.clone();
            let provider_id = candidate.provider.id.clone();
            if let Some(publisher) = publisher.as_ref() {
                publisher.send(InferUpdate::Attempt {
                    node_name: candidate.node_name.clone(),
                    provider: candidate.provider.label.clone(),
                });
            }
                let started = Instant::now();
            let task_publisher = publisher.clone();
            let result = tokio::task::spawn_blocking(move || node.execute(target.as_deref(), &provider_id, &request, task_publisher.as_ref()))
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
                    // Workflows ask for JSON; leave their output untouched.
                    let text = if generate.format.is_some() { response.text } else { crate::prompt::strip_unknown_citations(&response.text, &generate.context) };
                    let confidence = crate::confidence::assess(&text, &generate.context, retrieved);
                    let outcome = InferOutcome {
                        text,
                        served_by,
                        latency_ms: started.elapsed().as_millis() as u64,
                        route,
                        confidence,
                    };
                    if let Some(publisher) = publisher.as_ref() {
                        publisher.send(InferUpdate::Done { outcome: outcome.clone() });
                    }
                    return Ok(outcome);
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
        let failure = InferFailure {
            message: "Every eligible provider failed.".into(),
            route,
            rejected: plan.rejected,
        };
        if let Some(publisher) = publisher.as_ref() {
            publisher.send(InferUpdate::Failed { failure: failure.clone() });
        }
        Err(failure)
    }

    // ---- server side of sealed ops --------------------------------------------

    fn handle_sealed(self: &Arc<Self>, env: Envelope) -> Result<Envelope, ApiError> {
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

    fn dispatch(self: &Arc<Self>, peer: &TrustedPeer, op: Op) -> Reply {
        match op {
            Op::Ping => Reply::Pong,
            Op::Capabilities => Reply::Capabilities {
                capabilities: Capabilities {
                    node_id: self.id().to_string(),
                    name: self.cfg.name.clone(),
                    platform: self.cfg.platform.clone(),
                    providers: self.shared_providers(),
                    ocr: ocr::engine().map(|engine| engine.label()),
                    vision: vision::engine(),
                    knowledge_digest: self.knowledge.digest(),
                    watches: self.watches.summaries(),
                    devices: self.devices.summaries(),
                },
            },
            Op::Describe { name: _, data } => match ocr::decode(&data).and_then(|bytes| vision::describe(&bytes, None)) {
                Ok(text) => Reply::Described { text },
                Err(message) => Reply::Error { code: "unavailable".into(), message },
            },
            Op::Ocr { name, data } => match ocr::decode(&data).and_then(|bytes| ocr::recognize(&name, &bytes)) {
                Ok(text) => Reply::OcrText { text },
                Err(message) => Reply::Error { code: "unavailable".into(), message },
            },
            Op::KnowledgeManifest => Reply::KnowledgeManifest { entries: self.knowledge.manifest() },
            Op::KnowledgeFetch { ids } => Reply::KnowledgeSources { sources: self.knowledge.export(&ids, SYNC_BATCH_BYTES) },
            Op::KnowledgeNotify => {
                let node = self.clone();
                let peer_id = peer.node_id.clone();
                std::thread::spawn(move || node.sync_from(&peer_id));
                Reply::Pong
            }
            Op::Generate { request, provider_id } => self.serve_generate(peer, request, &provider_id),
            Op::Alert { alert } => self.receive_alert(peer, alert),
            Op::AlertAck { id, by } => self.receive_ack(&id, &by),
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

/// After a complete pull this replica holds everything the peer listed. If the
/// peer listed everything this replica holds, the two are identical.
fn entries_digest_hint(store: &KnowledgeStore, remote: &[crate::knowledge::ManifestEntry]) -> Option<String> {
    let mut mine = store.manifest();
    let mut theirs = remote.to_vec();
    mine.sort_by(|a, b| a.id.cmp(&b.id));
    theirs.sort_by(|a, b| a.id.cmp(&b.id));
    (mine == theirs).then(|| store.digest())
}

fn explain_no_candidates(rejected: &[Rejection], privacy: Privacy) -> String {
    if rejected.is_empty() {
        return "No model is available on this device or on your paired devices.".into();
    }
    let cloud_blocked = rejected.iter().any(|r| r.reason.contains("runs in the cloud"));
    let mut text = String::from("No model can answer this. ");
    text.push_str(
        &rejected
            .iter()
            .take(5)
            .map(|r| format!("{} — {}", r.who, r.reason))
            .collect::<Vec<_>>()
            .join("; "),
    );
    if cloud_blocked && privacy != Privacy::Cloud {
        text.push_str(". Allow the cloud for this question, or connect a device with its own model.");
    }
    text
}

// ---- workflows, analysis, OCR delegation, tap-to-connect ---------------------------

struct NodeEnv {
    node: Arc<Node>,
    handle: tokio::runtime::Handle,
}

impl Env for NodeEnv {
    fn retrieve(&self, query: &str, limit: usize) -> Vec<ContextItem> {
        self.node.knowledge.search(query, limit)
    }

    fn generate(&self, call: &LlmCall) -> Result<(String, String), String> {
        let request = InferRequest {
            prompt: call.prompt.clone(),
            context: vec![],
            model: None,
            max_output_tokens: Some(call.max_tokens),
            reasoning: false,
            system: Some(call.system.clone()),
            format: Some(call.schema.clone()),
            temperature: Some(0.0),
            seed: Some(call.seed),
            privacy: call.privacy,
            // Constrained JSON output needs a capable model; a phone's own
            // small model hands the step to a stronger paired one.
            strategy: Strategy::MostCapable,
            retrieve: false,
            query: None,
        };
        match self.handle.block_on(self.node.infer(request)) {
            Ok(outcome) => Ok((outcome.text, format!("{} · {}", outcome.served_by.node_name, outcome.served_by.model))),
            Err(failure) => Err(failure.message),
        }
    }

    fn library_digest(&self) -> String {
        self.node.knowledge.digest()
    }
}

impl Node {
    pub fn workflows(&self) -> &WorkflowStore {
        &self.workflows
    }

    /// Run a workflow. An identical question (same workflow, inputs and
    /// library) returns the recorded answer unless `fresh` is set.
    pub async fn run_workflow(self: &Arc<Self>, id: &str, inputs: serde_json::Value, fresh: bool) -> Result<Run, String> {
        let definition = self.workflows.get(id).ok_or("There is no workflow with that id.")?;
        let normalized = definition.normalize_inputs(&inputs)?;
        let digest = workflow::run_digest(&definition, &normalized, &self.knowledge.digest());
        if !fresh {
            if let Some(recorded) = self.workflows.recorded(&digest) {
                return Ok(recorded);
            }
        }
        let env = NodeEnv { node: self.clone(), handle: tokio::runtime::Handle::current() };
        let to_run = definition.clone();
        let run = tokio::task::spawn_blocking(move || workflow::run(&to_run, &inputs, &env)).await.map_err(|e| e.to_string())??;
        self.workflows.record(&run);
        // Inputs may be sensitive, so the trail keeps only hashes.
        self.audit.append(&json!({
            "ts": now_ms(),
            "role": "workflow",
            "workflow": run.workflow,
            "version": run.version,
            "digest": run.digest,
            "output_hash": run.output_hash,
            "took_ms": run.took_ms,
        }));
        self.emit("workflow", format!("Ran “{}” in {} ms", definition.name, run.took_ms));
        Ok(run)
    }

    pub fn analysis_status(&self) -> AnalysisStatus {
        self.analysis.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Have the local model summarise every source that has no analysis yet,
    /// one at a time, in the background. Returns how many were queued.
    pub fn analyse_library(self: &Arc<Self>, redo: bool) -> usize {
        let ids = if redo { self.knowledge.live_ids() } else { self.knowledge.pending_abstraction() };
        if ids.is_empty() {
            return 0;
        }
        {
            let mut status = self.analysis.lock().unwrap_or_else(|p| p.into_inner());
            if status.running {
                return 0;
            }
            *status = AnalysisStatus { running: true, total: ids.len(), ..Default::default() };
        }
        let node = self.clone();
        let queued = ids.len();
        tokio::spawn(async move {
            #[derive(Deserialize)]
            struct Out {
                summary: String,
                topics: Vec<String>,
                terms: Vec<Term>,
                questions: Vec<String>,
            }
            let mut in_a_row = 0;
            for id in ids {
                let Some(source) = node.knowledge.get(&id) else { continue };
                let text: String = source.body.chars().take(9_000).collect();
                let outcome = node.run_workflow("document-abstract", json!({ "title": source.title, "text": text }), false).await.and_then(|run| {
                    let model = run.trace.last().and_then(|t| t.note.clone()).unwrap_or_default();
                    let out: Out = serde_json::from_value(run.output).map_err(|e| e.to_string())?;
                    Ok(Abstraction { summary: out.summary, topics: out.topics, terms: out.terms, questions: out.questions, model, generated_at: now_ms() })
                });
                let mut status = node.analysis.lock().unwrap_or_else(|p| p.into_inner());
                match outcome {
                    Ok(abstraction) => {
                        drop(status);
                        let _ = node.knowledge.set_abstraction(&id, abstraction);
                        node.analysis.lock().unwrap_or_else(|p| p.into_inner()).done += 1;
                        in_a_row = 0;
                    }
                    Err(error) => {
                        status.failed += 1;
                        status.last_error = Some(error);
                        in_a_row += 1;
                        // No model is answering; stop rather than fail every source.
                        if in_a_row >= 2 {
                            break;
                        }
                    }
                }
            }
            let done = {
                let mut status = node.analysis.lock().unwrap_or_else(|p| p.into_inner());
                status.running = false;
                status.done
            };
            node.knowledge_changed(format!("Analysed {done} source{}", if done == 1 { "" } else { "s" }));
        });
        queued
    }

    /// Read an image or scanned PDF with this device's OCR engine, or ask a
    /// paired device that has one. Blocking.
    pub fn recognize_anywhere(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
        let mut local_error = None;
        if ocr::engine().is_some() {
            match ocr::recognize(name, bytes) {
                Ok(text) if !text.trim().is_empty() => return Ok(text),
                Ok(_) => local_error = Some("No text was recognised.".to_string()),
                Err(e) => local_error = Some(e),
            }
        }
        if bytes.len() > 5 * 1024 * 1024 {
            return Err(local_error.unwrap_or_else(|| "This file is too large to send to a paired device for text recognition (5 MB limit).".into()));
        }
        let capable: Vec<String> = self
            .peers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, state)| state.online && state.ocr.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        let mut last = local_error.unwrap_or_else(|| "No text recognition is available on this device or on a paired device. On a Mac, scripts/start-desktop.sh builds the Apple Vision helper.".into());
        for id in capable {
            match self.rpc(&id, &Op::Ocr { name: name.to_string(), data: b64(bytes) }, Duration::from_secs(200)) {
                Ok((Reply::OcrText { text }, _)) => return Ok(text),
                Ok((Reply::Error { message, .. }, _)) => last = message,
                Ok(_) => last = "unexpected reply".into(),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Describe a photo with this device's vision model, or send it to a paired
    /// device that has one. Blocking.
    pub fn describe_anywhere(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
        if vision::engine().is_some() {
            return vision::describe(bytes, None);
        }
        if bytes.len() > 5 * 1024 * 1024 {
            return Err("This photo is too large to send to a paired device (5 MB limit).".into());
        }
        let capable: Vec<String> = self
            .peers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, state)| state.online && state.vision.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        let mut last = "No vision model is available on this device or on a paired device.".to_string();
        for id in capable {
            match self.rpc(&id, &Op::Describe { name: name.to_string(), data: b64(bytes) }, Duration::from_secs(200)) {
                Ok((Reply::Described { text }, _)) => return Ok(text),
                Ok((Reply::Error { message, .. }, _)) => last = message,
                Ok(_) => last = "unexpected reply".into(),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Ask another device to show its pairing code (the tap-to-connect step).
    /// Returns the device's name and id. Blocking.
    pub fn request_pairing_blocking(&self, addrs: &[String]) -> Result<(String, String), String> {
        let mut last = "no address to try".to_string();
        for addr in addrs {
            let attempt = (|| {
                let target = Self::fetch_descriptor(addr)?;
                if !target.verify() {
                    return Err("that device's identity signature is invalid".to_string());
                }
                agent(Duration::from_secs(5))
                    .post(&format!("http://{addr}/amp/v1/pair/request"))
                    .send_json(self.signed_descriptor())
                    .map_err(|e| match e {
                        ureq::Error::Status(429, _) => "That device was asked a moment ago. Wait a few seconds and try again.".to_string(),
                        other => http_err(other),
                    })?;
                Ok((clean_label(&target.descriptor.name, 48), target.descriptor.node_id))
            })();
            match attempt {
                Ok(found) => return Ok(found),
                Err(e) => last = format!("{addr}: {e}"),
            }
        }
        Err(last)
    }
}

// ---- routers ---------------------------------------------------------------

fn peer_router() -> Router<Arc<Node>> {
    Router::new()
        .route("/amp/v1/node", get(h_node))
        .route("/amp/v1/pair/start", post(h_pair_start))
        .route("/amp/v1/pair/finish", post(h_pair_finish))
        .route("/amp/v1/pair/request", post(h_pair_request))
        .route("/amp/v1/sealed", post(h_sealed).layer(DefaultBodyLimit::max(MAX_SEALED_BYTES)))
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
        .route("/events", get(h_events::<S>))
        .route("/providers", get(h_providers::<S>))
        .route("/pairing/open", post(h_pairing_open::<S>))
        .route("/pairing/close", post(h_pairing_close::<S>))
        .route("/pairing", post(h_pair::<S>))
        .route("/pairing/forget", post(h_forget::<S>))
        .route("/peers/addrs", post(h_peer_addrs::<S>))
        .route("/pairing/request", post(h_request_pairing::<S>))
        .route("/providers/verify", post(h_verify::<S>))
        .route("/infer", post(h_infer::<S>))
        .route("/infer/stream", post(h_infer_stream::<S>))
        .nest("/knowledge", crate::knowledge_api::router::<S>())
        .nest("/workflows", crate::workflow_api::router::<S>())
        .nest("/watches", crate::watch_api::router::<S>())
        .nest("/devices", crate::device_api::router::<S>())
        .nest("/mcp", crate::mcp_api::router::<S>())
        .nest("/hooks", crate::hooks_api::router::<S>())
}

async fn h_events<S>(State(state): State<S>) -> Sse<impl Stream<Item = Result<SseEvent, std::convert::Infallible>>>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let snapshot = node.snapshot();
    let receiver = node.subscribe_events();
    let initial = stream::once(async move {
        Ok(SseEvent::default().event("snapshot").json_data(snapshot).expect("serialize snapshot"))
    });
    // A stopped node ends the stream, so clients see the server go away.
    let updates = stream::unfold((receiver, node), |(mut receiver, node)| async move {
        let event = match receiver.recv().await {
            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => SseEvent::default().event("change").data("{}"),
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
        };
        if node.is_stopped() {
            return None;
        }
        Some((Ok(event), (receiver, node)))
    });
    Sse::new(initial.chain(updates)).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("alive"))
}

async fn h_infer_stream<S>(
    State(state): State<S>,
    Json(req): Json<InferRequest>,
) -> Sse<impl Stream<Item = Result<SseEvent, std::convert::Infallible>>>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel::<InferUpdate>();
    let publisher = InferPublisher::new(move |update| {
        let _ = sender.send(update);
    });
    tokio::spawn(async move {
        let _ = node.infer_live(req, Some(publisher)).await;
    });
    let updates = stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|update| {
            let event = SseEvent::default()
                .event("update")
                .json_data(update)
                .expect("serialize inference update");
            (Ok(event), receiver)
        })
    });
    Sse::new(updates).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("alive"))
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

/// Another device tapped this one: open the pairing window and show the code
/// on this screen. The code never travels back to the asker, and requests are
/// rate-limited so a neighbour cannot spam the window open.
async fn h_pair_request(State(n): State<Arc<Node>>, Json(req): Json<SignedDescriptor>) -> Result<Json<serde_json::Value>, ApiError> {
    if !req.verify() {
        return Err((StatusCode::BAD_REQUEST, "identity signature is invalid".into()));
    }
    if req.descriptor.node_id == n.id() {
        return Err((StatusCode::BAD_REQUEST, "cannot pair a node with itself".into()));
    }
    {
        let mut last = n.last_pair_request.lock().unwrap_or_else(|p| p.into_inner());
        if last.is_some_and(|at| at.elapsed() < Duration::from_secs(4)) {
            return Err((StatusCode::TOO_MANY_REQUESTS, "asked too recently".into()));
        }
        *last = Some(Instant::now());
    }
    if n.pairing_view().is_none() {
        n.open_pairing();
    }
    let name = clean_label(&req.descriptor.name, 48);
    {
        let mut requests = n.pair_requests.lock().unwrap_or_else(|p| p.into_inner());
        requests.retain(|r| r.node_id != req.descriptor.node_id);
        requests.push(PairRequestView { node_id: req.descriptor.node_id.clone(), name: name.clone(), ts: now_ms() });
        requests.truncate(8);
    }
    n.emit("pairing", format!("{name} wants to connect. Enter the code shown here on it."));
    Ok(Json(json!({ "status": "code_shown" })))
}

#[derive(Debug, Clone, Deserialize)]
struct RequestPairing {
    addrs: Vec<String>,
}

async fn h_request_pairing<S>(State(state): State<S>, Json(req): Json<RequestPairing>) -> Result<Json<serde_json::Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let (name, node_id) = tokio::task::spawn_blocking(move || node.request_pairing_blocking(&req.addrs))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({ "status": "code_shown", "name": name, "node_id": node_id })))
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
    // The other side records the pairing only after it gets this reply, so
    // give it a moment before the first capabilities request.
    let node = n.clone();
    let fresh = peer.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        node.refresh_peer(&fresh);
    });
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

/// Run the capability probe against every ready model on this device now.
async fn h_verify<S>(State(state): State<S>) -> Json<serde_json::Value>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let worker = node.clone();
    let ids: Vec<String> = node.local_infos().into_iter().filter(|i| i.ready).map(|i| i.id).collect();
    let _ = tokio::task::spawn_blocking(move || {
        for id in ids {
            let _ = worker.verify_provider(&id);
        }
    })
    .await;
    Json(json!({ "checks": node.checks(), "providers": node.local_infos() }))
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

#[derive(Deserialize)]
struct PeerAddrsRequest {
    node_id: String,
    addrs: Vec<String>,
}

async fn h_peer_addrs<S>(
    State(state): State<S>,
    Json(req): Json<PeerAddrsRequest>,
) -> Result<Json<serde_json::Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let online = tokio::task::spawn_blocking(move || node.add_peer_addrs(&req.node_id, &req.addrs))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({ "online": online })))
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
