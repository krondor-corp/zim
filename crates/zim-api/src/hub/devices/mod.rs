//! `/api/v0/devices/*` — the account's enrolled keys (web + daemons).

pub mod challenge;
pub mod enroll;
pub mod list;
pub mod remove;

pub use challenge::{EnrollChallenge, EnrollChallengeRequest};
pub use enroll::{SelfEnrollBody, SelfEnrollRequest};
pub use list::DevicesRequest;
pub use list::DevicesResponse;
pub use remove::RemoveDeviceRequest;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use zim_crypto::{KemPublicKey, PublicKey, Signed};
use zim_did::{Did, KeyReach};

use super::wire;

/// Device class. Same lowercase tags the hub stores (`web` | `daemon`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    /// Browser-resident key; reached via the hub (no iroh endpoint).
    Web,
    /// A `zim` daemon identity; dialed directly.
    Daemon,
}

impl DeviceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DeviceKind::Web => "web",
            DeviceKind::Daemon => "daemon",
        }
    }
}

impl std::fmt::Display for DeviceKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One device the hub reports for an account. Shared wire type: the hub
/// server serializes it, the daemon CLI and the web SPA deserialize it.
/// `PartialEq` so the web SPA can hold it in Yew state/props.
///
/// On the wire `pubkey` is lowercase hex and `created_at` is RFC 3339.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    #[serde(with = "wire::pubkey_hex")]
    pub pubkey: PublicKey,
    /// The device's X-Wing public key, signed by `pubkey`. The hub
    /// checked the signature at enrollment; a consumer that seals to it
    /// verifies again (`kem_key.verify(&pubkey)`) rather than trust the
    /// hub's word.
    pub kem_key: Signed<KemPublicKey>,
    pub label: Option<String>,
    pub kind: DeviceKind,
    /// Where a push for this key is delivered: dialed, or handed to
    /// the hub that holds it. The same reach the account's DID
    /// document gives the key.
    pub reach: KeyReach,
    #[serde(with = "wire::timestamp")]
    pub created_at: DateTime<Utc>,
}

impl Device {
    /// The device's DID: always the `did:key` of its key.
    pub fn did(&self) -> Did {
        Did::from_key(&self.pubkey)
    }

    /// Stable address-book nick: its label if set, else
    /// `hub-<first 8 of pubkey hex>` so re-syncing is idempotent.
    pub fn nick(&self) -> String {
        match &self.label {
            Some(l) if !l.trim().is_empty() => l.trim().to_string(),
            _ => format!("hub-{}", &self.pubkey.to_hex()[..8]),
        }
    }
}

#[cfg(test)]
mod tests;
