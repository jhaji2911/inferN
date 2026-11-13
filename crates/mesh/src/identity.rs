//! Node identity: a long-lived Ed25519 key. The node id is the hex public key,
//! so identities are self-certifying.

use crate::util::write_private;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::RngCore;
use std::{fs, io, path::Path};

pub struct Identity {
    signing: SigningKey,
    node_id: String,
}

impl Identity {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        let signing = SigningKey::from_bytes(&seed);
        let node_id = hex::encode(signing.verifying_key().to_bytes());
        Self { signing, node_id }
    }

    pub fn load_or_create(dir: &Path) -> io::Result<Self> {
        let path = dir.join("identity.key");
        let seed = match fs::read_to_string(&path) {
            Ok(text) => {
                let bytes = hex::decode(text.trim())
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "identity.key must hold 32 bytes")
                })?
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut seed = [0u8; 32];
                rand::rngs::OsRng.fill_bytes(&mut seed);
                write_private(&path, &hex::encode(seed))?;
                seed
            }
            Err(e) => return Err(e),
        };
        Ok(Self::from_seed(seed))
    }

    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    pub fn sign(&self, message: &[u8]) -> String {
        hex::encode(self.signing.sign(message).to_bytes())
    }
}

/// Verify a signature made by the key whose hex public key is `public_hex`.
pub fn verify(public_hex: &str, message: &[u8], signature_hex: &str) -> bool {
    let Ok(pk) = hex::decode(public_hex) else { return false };
    let Ok(sig) = hex::decode(signature_hex) else { return false };
    let Ok(pk) = <[u8; 32]>::try_from(pk.as_slice()) else { return false };
    let Ok(sig) = <[u8; 64]>::try_from(sig.as_slice()) else { return false };
    let Ok(vk) = VerifyingKey::from_bytes(&pk) else { return false };
    vk.verify(message, &Signature::from_bytes(&sig)).is_ok()
}
