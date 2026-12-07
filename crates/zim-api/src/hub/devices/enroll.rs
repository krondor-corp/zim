//! `POST /api/v0/devices/self` — enroll a key the caller proves it holds.

use serde::{Deserialize, Serialize};
use zim_crypto::{KemPublicKey, PublicKey, Signature, Signed};

use super::DeviceKind;
use crate::hub::wire;

/// The JSON body. The caller first asks the hub for a challenge
/// (`GET /api/v0/devices/enroll-challenge`), then signs it. **Hub route
/// to mirror:** `POST /api/v0/devices/self` (RequireUser).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfEnrollBody {
    /// The key being enrolled (64-char lowercase hex on the wire).
    #[serde(with = "wire::pubkey_hex")]
    pub pubkey: PublicKey,
    /// Free-form user label. A web key has none.
    #[serde(default)]
    pub label: String,
    pub kind: DeviceKind,
    /// The hub-issued challenge, echoed as the hub sent it.
    pub challenge: String,
    /// `pubkey`'s signature over `challenge_bytes || pubkey_bytes`
    /// (128-char lowercase hex on the wire).
    #[serde(with = "wire::signature_hex")]
    pub signature: Signature,
    /// The key's X-Wing public key, signed by `pubkey`. Vault shares
    /// for this device are sealed to it.
    pub kem_key: Signed<KemPublicKey>,
}
