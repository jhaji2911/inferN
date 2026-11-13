//! Sealed envelopes: ChaCha20-Poly1305 under a per-direction key derived from
//! the pairwise key. Provides confidentiality, authenticity and (with the
//! replay guard) freshness without TLS or certificates.

use crate::util::{b64, unb64};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};
use hkdf::Hkdf;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::HashMap;

pub const MAX_SKEW_MS: u64 = 120_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u32,
    pub from: String,
    pub to: String,
    pub ts: u64,
    pub nonce: String,
    pub ct: String,
}

fn direction_key(psk_hex: &str, from: &str, to: &str) -> Result<Key, String> {
    let psk = hex::decode(psk_hex).map_err(|_| "corrupt pairwise key".to_string())?;
    let hk = Hkdf::<Sha256>::new(Some(b"amp/1 seal"), &psk);
    let mut okm = [0u8; 32];
    hk.expand(format!("{from}>{to}").as_bytes(), &mut okm)
        .map_err(|_| "key derivation failed".to_string())?;
    Ok(*Key::from_slice(&okm))
}

fn aad(from: &str, to: &str, ts: u64, bind: &str) -> Vec<u8> {
    format!("amp/1|{from}|{to}|{ts}|{bind}").into_bytes()
}

/// `bind` ties a response to the request nonce it answers; empty for requests.
pub fn seal(
    psk_hex: &str,
    from: &str,
    to: &str,
    ts: u64,
    bind: &str,
    plaintext: &[u8],
) -> Result<Envelope, String> {
    let cipher = ChaCha20Poly1305::new(&direction_key(psk_hex, from, to)?);
    let mut nonce = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let aad = aad(from, to, ts, bind);
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: plaintext, aad: &aad })
        .map_err(|_| "seal failed".to_string())?;
    Ok(Envelope {
        v: 1,
        from: from.to_string(),
        to: to.to_string(),
        ts,
        nonce: b64(&nonce),
        ct: b64(&ct),
    })
}

pub fn open(psk_hex: &str, env: &Envelope, bind: &str) -> Result<Vec<u8>, String> {
    if env.v != 1 {
        return Err("unsupported envelope version".into());
    }
    let cipher = ChaCha20Poly1305::new(&direction_key(psk_hex, &env.from, &env.to)?);
    let nonce = unb64(&env.nonce)?;
    if nonce.len() != 12 {
        return Err("bad nonce".into());
    }
    let ct = unb64(&env.ct)?;
    let aad = aad(&env.from, &env.to, env.ts, bind);
    cipher
        .decrypt(Nonce::from_slice(&nonce), Payload { msg: &ct, aad: &aad })
        .map_err(|_| "authentication failed".to_string())
}

/// Rejects stale envelopes and exact replays inside the freshness window.
#[derive(Default)]
pub struct ReplayGuard {
    seen: HashMap<String, u64>,
}

impl ReplayGuard {
    pub fn check(&mut self, from: &str, nonce: &str, ts: u64, now: u64) -> Result<(), String> {
        let skew = now.abs_diff(ts);
        if skew > MAX_SKEW_MS {
            return Err("stale or future-dated envelope (check device clocks)".into());
        }
        self.seen.retain(|_, seen_ts| now.abs_diff(*seen_ts) <= MAX_SKEW_MS);
        let key = format!("{from}:{nonce}");
        if self.seen.contains_key(&key) {
            return Err("replayed envelope".into());
        }
        self.seen.insert(key, ts);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PSK: &str = "0101010101010101010101010101010101010101010101010101010101010101";

    #[test]
    fn round_trip() {
        let env = seal(PSK, "a", "b", 10, "", b"hello").unwrap();
        assert_eq!(open(PSK, &env, "").unwrap(), b"hello");
    }

    #[test]
    fn wrong_key_or_tamper_fails() {
        let env = seal(PSK, "a", "b", 10, "", b"hello").unwrap();
        let other = "0202020202020202020202020202020202020202020202020202020202020202";
        assert!(open(other, &env, "").is_err());
        let mut tampered = env.clone();
        tampered.ts = 11;
        assert!(open(PSK, &tampered, "").is_err());
        let mut redirected = env.clone();
        redirected.to = "c".into();
        assert!(open(PSK, &redirected, "").is_err());
    }

    #[test]
    fn response_is_bound_to_request() {
        let resp = seal(PSK, "b", "a", 10, "req-nonce", b"ok").unwrap();
        assert!(open(PSK, &resp, "req-nonce").is_ok());
        assert!(open(PSK, &resp, "other-nonce").is_err());
    }

    #[test]
    fn direction_keys_differ() {
        let env = seal(PSK, "a", "b", 10, "", b"x").unwrap();
        let mut reflected = env.clone();
        reflected.from = "b".into();
        reflected.to = "a".into();
        assert!(open(PSK, &reflected, "").is_err());
    }

    #[test]
    fn replay_guard() {
        let mut g = ReplayGuard::default();
        assert!(g.check("a", "n1", 1_000, 1_000).is_ok());
        assert!(g.check("a", "n1", 1_000, 1_001).is_err());
        assert!(g.check("a", "n2", 1_000, 1_000 + MAX_SKEW_MS + 1).is_err());
    }
}
