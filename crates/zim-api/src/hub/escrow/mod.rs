//! `/api/v0/escrow` — the account's passphrase-wrapped web key, held by
//! the hub so a fresh browser can recover it.
//!
//! The hub stores ciphertext and never the passphrase. Every route is
//! gated on the signed-in user owning the escrowed DID.

pub mod get;
pub mod list;
pub mod put;

pub use get::GetEscrowRequest;
pub use list::ListEscrowRequest;
pub use put::{PutEscrowBody, PutEscrowRequest};

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use zim_did::DidUrl;

use super::wire;

/// How the secret is wrapped: the passphrase KDF, its parameters and
/// the AEAD, as one tag. A new scheme is a new variant, so an older
/// blob stays readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kdf {
    /// Argon2id (19456 KiB, 2 passes, 1 lane) deriving a
    /// ChaCha20-Poly1305 key.
    #[serde(rename = "argon2id-19456-2-1+chacha20poly1305")]
    Argon2idChaCha20Poly1305,
}

impl Kdf {
    pub fn as_str(&self) -> &'static str {
        match self {
            Kdf::Argon2idChaCha20Poly1305 => "argon2id-19456-2-1+chacha20poly1305",
        }
    }
}

impl fmt::Display for Kdf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("unknown escrow wrap scheme `{0}`")]
pub struct UnknownKdf(String);

impl FromStr for Kdf {
    type Err = UnknownKdf;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "argon2id-19456-2-1+chacha20poly1305" => Ok(Kdf::Argon2idChaCha20Poly1305),
            other => Err(UnknownKdf(other.to_string())),
        }
    }
}

/// One escrowed key, without its ciphertext: what `list` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscrowListItem {
    /// The escrowed key's DID URL: `did:web:<host>:u:<user>#<device>`.
    pub did: DidUrl,
    #[serde(with = "wire::timestamp")]
    pub created_at: DateTime<Utc>,
}

/// An escrowed key: what `GET /api/v0/escrow?did=…` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscrowBlob {
    pub did: DidUrl,
    /// The KDF salt (unpadded base64url on the wire).
    #[serde(with = "wire::bytes_b64url")]
    pub salt: Vec<u8>,
    pub kdf: Kdf,
    /// The wrapped secret (unpadded base64url on the wire).
    #[serde(with = "wire::bytes_b64url")]
    pub wrapped_secret: Vec<u8>,
    #[serde(with = "wire::timestamp")]
    pub created_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests;
