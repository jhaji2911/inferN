//! Persistent set of paired peers and their pairwise keys.

use crate::util::write_private;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustedPeer {
    pub node_id: String,
    pub name: String,
    /// Operating system it reported; empty until it has been reached once.
    #[serde(default)]
    pub platform: String,
    /// Hex pairwise key derived during pairing. Never leaves this device.
    pub psk: String,
    pub paired_at: u64,
    #[serde(default)]
    pub last_addr: Option<String>,
    /// Every address this peer was known at, tried in order. A peer reached
    /// through a USB tunnel also advertises its LAN address, so the link keeps
    /// working after the tunnel is gone.
    #[serde(default)]
    pub addrs: Vec<String>,
}

pub struct TrustStore {
    path: PathBuf,
    peers: BTreeMap<String, TrustedPeer>,
}

impl TrustStore {
    pub fn load(path: PathBuf) -> Self {
        let peers = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Vec<TrustedPeer>>(&text).ok())
            .map(|list| list.into_iter().map(|p| (p.node_id.clone(), p)).collect())
            .unwrap_or_default();
        Self { path, peers }
    }

    fn save(&self) -> std::io::Result<()> {
        let list: Vec<&TrustedPeer> = self.peers.values().collect();
        let json = serde_json::to_string_pretty(&list).map_err(std::io::Error::other)?;
        write_private(&self.path, &json)
    }

    pub fn get(&self, node_id: &str) -> Option<&TrustedPeer> {
        self.peers.get(node_id)
    }

    pub fn list(&self) -> Vec<TrustedPeer> {
        self.peers.values().cloned().collect()
    }

    pub fn insert(&mut self, peer: TrustedPeer) -> std::io::Result<()> {
        self.peers.insert(peer.node_id.clone(), peer);
        self.save()
    }

    pub fn remove(&mut self, node_id: &str) -> std::io::Result<bool> {
        let removed = self.peers.remove(node_id).is_some();
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    /// Keep the name and platform a peer reports for itself, so renaming a
    /// device shows up on the devices already paired with it.
    pub fn set_identity(&mut self, node_id: &str, name: &str, platform: &str) {
        if let Some(peer) = self.peers.get_mut(node_id) {
            if peer.name != name || peer.platform != platform {
                peer.name = name.to_string();
                peer.platform = platform.to_string();
                let _ = self.save();
            }
        }
    }

    pub fn set_last_addr(&mut self, node_id: &str, addr: &str) {
        if let Some(peer) = self.peers.get_mut(node_id) {
            if peer.last_addr.as_deref() != Some(addr) {
                peer.last_addr = Some(addr.to_string());
                let _ = self.save();
            }
        }
    }
}
