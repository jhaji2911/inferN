//! Aetherion Mesh Protocol (AMP/1).
//!
//! A node discovers nearby nodes over mDNS, pairs with them using a one-time
//! code (SPAKE2), and then exchanges AEAD-sealed requests so that inference
//! capacity can be shared across devices. Discovery never grants trust: only a
//! completed pairing does.

pub mod audit;
pub mod confidence;
pub mod device;
pub mod device_api;
pub mod discovery;
pub mod identity;
pub mod hooks;
pub mod hooks_api;
pub mod ingest;
pub mod knowledge;
pub mod knowledge_api;
pub mod limits;
pub mod local_only;
pub mod mcp_api;
pub mod node;
pub mod ocr;
pub mod pairing;
pub mod prompt;
pub mod protocol;
pub mod providers;
pub mod router;
pub mod seed;
pub mod seal;
pub mod sensors;
pub mod trust;
pub mod util;
pub mod vision;
pub mod watch;
pub mod watch_api;
pub mod workflow_api;
pub mod workflow;

pub use node::{InferFailure, InferOutcome, InferRequest, Node, NodeConfig, Snapshot};
pub use providers::{CallbackProvider, OllamaProvider, OpenCodeProvider, Provider, ProviderError};
pub use router::Strategy;
