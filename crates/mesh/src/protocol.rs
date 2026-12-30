//! AMP/1 wire types.

use serde::{Deserialize, Serialize};

pub const AMP_VERSION: u32 = 1;
pub const SERVICE_TYPE: &str = "_aetherion._tcp.local.";
pub const DEFAULT_PORT: u16 = 7777;

/// Public, unauthenticated identity of a node. Capabilities are never part of
/// it: they are only revealed to paired peers over the sealed channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Descriptor {
    pub amp: u32,
    pub node_id: String,
    pub name: String,
    pub platform: String,
}

impl Descriptor {
    pub fn canonical(&self) -> String {
        format!(
            "AMP1-DESCRIPTOR\n{}\n{}\n{}\n{}",
            self.amp, self.node_id, self.name, self.platform
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedDescriptor {
    pub descriptor: Descriptor,
    pub signature: String,
    /// Unsigned hint: whether the node currently accepts pairing.
    #[serde(default)]
    pub pairing_open: bool,
    /// Unsigned hint: addresses where this node's AMP port is reachable.
    /// Addresses are already public via discovery; they are a hint, never part
    /// of the signature.
    #[serde(default)]
    pub addrs: Vec<String>,
}

impl SignedDescriptor {
    pub fn verify(&self) -> bool {
        self.descriptor.amp == AMP_VERSION
            && crate::identity::verify(
                &self.descriptor.node_id,
                self.descriptor.canonical().as_bytes(),
                &self.signature,
            )
    }
}

/// Where a provider's inference actually executes. Drives privacy routing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Locality {
    #[default]
    OnDevice,
    Cloud,
}

/// How far a request's data may travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    /// Only on-device providers of this device.
    Device,
    /// On-device providers of this device or of paired peers.
    #[default]
    Mesh,
    /// Anything, including cloud-backed providers.
    Cloud,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub models: Vec<String>,
    pub locality: Locality,
    /// Rough capability class: 1 small on-device model, 2 mid, 3 frontier.
    pub tier: u8,
    pub ready: bool,
    pub detail: String,
    pub max_context_tokens: Option<u32>,
    pub constraints: Vec<String>,
    /// What the provider is known to do well. `structured` means it can
    /// produce JSON that matches a schema (declared, or proven by a probe).
    #[serde(default)]
    pub features: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Capabilities {
    pub node_id: String,
    pub name: String,
    pub platform: String,
    pub providers: Vec<ProviderInfo>,
    /// Text recognition engine this node can run for others, if any.
    #[serde(default)]
    pub ocr: Option<String>,
    /// Vision model this node can run on photos for others, if any.
    #[serde(default)]
    pub vision: Option<String>,
    /// Fingerprint of this node's source library; peers pull when it differs.
    #[serde(default)]
    pub knowledge_digest: String,
    /// Things that reach the mesh through this node, such as a watch.
    #[serde(default)]
    pub accessories: Vec<Accessory>,
}

/// Something that uses the mesh through a node without being one: it holds no
/// keys and runs no models. A watch app talking to its phone is one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Accessory {
    pub id: String,
    pub name: String,
    /// `watch`, for now.
    pub kind: String,
    /// When its node last heard from it, in Unix milliseconds.
    #[serde(default)]
    pub last_seen: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextItem {
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub score: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GenerateRequest {
    pub request_id: String,
    pub prompt: String,
    #[serde(default)]
    pub context: Vec<ContextItem>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    /// Hybrid-reasoning models think only when explicitly requested.
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default)]
    pub privacy: Privacy,
    #[serde(default)]
    pub origin: String,
    /// Replaces the default assistant instructions.
    #[serde(default)]
    pub system: Option<String>,
    /// A JSON Schema the answer must satisfy. Providers that support
    /// constrained decoding enforce it; the caller validates either way.
    #[serde(default)]
    pub format: Option<serde_json::Value>,
    /// 0 makes decoding greedy, for repeatable output.
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub seed: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenerateResponse {
    pub text: String,
    pub provider_id: String,
    pub model: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Ping,
    Capabilities,
    Generate {
        request: GenerateRequest,
        provider_id: String,
    },
    /// Versions of every source this node holds, tombstones included.
    KnowledgeManifest,
    KnowledgeFetch { ids: Vec<String> },
    /// Hint that this node's library changed, so the peer pulls right away.
    KnowledgeNotify,
    /// Recognise the text in an image or scanned PDF (`data` is base64).
    Ocr { name: String, data: String },
    /// Describe a photo with a vision model (`data` is base64).
    Describe { name: String, data: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reply {
    Pong,
    Capabilities { capabilities: Capabilities },
    Generated { response: GenerateResponse },
    KnowledgeManifest { entries: Vec<crate::knowledge::ManifestEntry> },
    OcrText { text: String },
    Described { text: String },
    KnowledgeSources { sources: Vec<crate::knowledge::KnowledgeSource> },
    Error { code: String, message: String },
}
