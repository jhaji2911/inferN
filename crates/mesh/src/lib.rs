//! Aetherion Mesh Protocol (AMP/1).
//!
//! A node discovers nearby nodes over mDNS, pairs with them using a one-time
//! code (SPAKE2), and then exchanges AEAD-sealed requests so that inference
//! capacity can be shared across devices. Discovery never grants trust: only a
//! completed pairing does.

pub mod audit;
pub mod beacon;
pub mod confidence;
pub mod discovery;
pub mod identity;
pub mod json_check;
pub mod ingest;
pub mod knowledge;
pub mod knowledge_api;
pub mod local_only;
pub mod mcp_api;
pub mod node;
pub mod ocr;
pub mod pairing;
pub mod prompt;
pub mod protocol;
pub mod providers;
pub mod router;
pub mod seal;
pub mod trust;
pub mod util;
pub mod vision;

pub use node::{InferFailure, InferOutcome, InferRequest, Node, NodeConfig, Snapshot};
pub use providers::{CallbackProvider, OllamaProvider, Provider, ProviderError};
pub use router::Strategy;
