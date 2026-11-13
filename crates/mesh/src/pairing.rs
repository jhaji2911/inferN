//! Pairing: SPAKE2 over a short one-time code, followed by key confirmation
//! bound to both identities. A passive or active network attacker cannot
//! recover the code offline; the responder allows three guesses per code.

use crate::util::{b64, unb64};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};

use crate::protocol::SignedDescriptor;

type HmacSha256 = Hmac<Sha256>;

pub const CODE_TTL_SECS: u64 = 120;
pub const MAX_ATTEMPTS: u8 = 3;

#[derive(Debug, Serialize, Deserialize)]
pub struct PairStartReq {
    pub initiator: SignedDescriptor,
    pub spake: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairStartResp {
    pub session: String,
    pub spake: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairFinishReq {
    pub session: String,
    pub confirm: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairFinishResp {
    pub confirm: String,
}

pub fn random_code() -> String {
    format!("{:06}", rand::rngs::OsRng.gen_range(0..1_000_000u32))
}

pub fn random_session() -> String {
    let mut bytes = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut bytes);
    hex::encode(bytes)
}

/// Returns the SPAKE2 state and the message to send. `initiator` selects side A.
pub fn start(
    initiator: bool,
    code: &str,
    initiator_id: &str,
    responder_id: &str,
) -> (Spake2<Ed25519Group>, String) {
    let password = Password::new(code.as_bytes());
    let id_a = Identity::new(initiator_id.as_bytes());
    let id_b = Identity::new(responder_id.as_bytes());
    let (state, msg) = if initiator {
        Spake2::<Ed25519Group>::start_a(&password, &id_a, &id_b)
    } else {
        Spake2::<Ed25519Group>::start_b(&password, &id_a, &id_b)
    };
    (state, b64(&msg))
}

pub fn finish(state: Spake2<Ed25519Group>, peer_msg_b64: &str) -> Result<Vec<u8>, String> {
    let peer = unb64(peer_msg_b64)?;
    state.finish(&peer).map_err(|_| "malformed pairing message".to_string())
}

/// `label` is "I" for the initiator's proof and "R" for the responder's.
pub fn confirm_mac(key: &[u8], label: &str, initiator_id: &str, responder_id: &str) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("hmac accepts any key length");
    mac.update(format!("amp/1 confirm {label}|{initiator_id}|{responder_id}").as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// Constant-time check of a hex-encoded confirmation value.
pub fn verify_confirm(
    key: &[u8],
    label: &str,
    initiator_id: &str,
    responder_id: &str,
    presented_hex: &str,
) -> bool {
    let Ok(presented) = hex::decode(presented_hex) else { return false };
    let mut mac = HmacSha256::new_from_slice(key).expect("hmac accepts any key length");
    mac.update(format!("amp/1 confirm {label}|{initiator_id}|{responder_id}").as_bytes());
    mac.verify_slice(&presented).is_ok()
}

pub fn derive_psk(key: &[u8], initiator_id: &str, responder_id: &str) -> String {
    let hk = Hkdf::<Sha256>::new(Some(b"amp/1 pair"), key);
    let mut okm = [0u8; 32];
    hk.expand(format!("psk|{initiator_id}|{responder_id}").as_bytes(), &mut okm)
        .expect("32 bytes is a valid HKDF output length");
    hex::encode(okm)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(code_a: &str, code_b: &str) -> (Vec<u8>, Vec<u8>) {
        let (sa, ma) = start(true, code_a, "init", "resp");
        let (sb, mb) = start(false, code_b, "init", "resp");
        (finish(sa, &mb).unwrap(), finish(sb, &ma).unwrap())
    }

    #[test]
    fn same_code_agrees_and_confirms() {
        let (ka, kb) = run("123456", "123456");
        assert_eq!(ka, kb);
        let proof = hex::encode(confirm_mac(&ka, "I", "init", "resp"));
        assert!(verify_confirm(&kb, "I", "init", "resp", &proof));
        assert!(!verify_confirm(&kb, "R", "init", "resp", &proof));
        assert_eq!(derive_psk(&ka, "init", "resp"), derive_psk(&kb, "init", "resp"));
    }

    #[test]
    fn wrong_code_fails_confirmation() {
        let (ka, kb) = run("123456", "654321");
        assert_ne!(ka, kb);
        let proof = hex::encode(confirm_mac(&ka, "I", "init", "resp"));
        assert!(!verify_confirm(&kb, "I", "init", "resp", &proof));
    }

    #[test]
    fn codes_are_six_digits() {
        for _ in 0..50 {
            let code = random_code();
            assert_eq!(code.len(), 6);
            assert!(code.chars().all(|c| c.is_ascii_digit()));
        }
    }
}
