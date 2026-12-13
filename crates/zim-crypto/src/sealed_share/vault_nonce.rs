//! The context a vault's shares are sealed under.

use serde::{Deserialize, Serialize};

/// A vault's genesis nonce: 16 random bytes minted once, when the vault
/// is created, and carried unchanged by every later version.
///
/// It is the context of every [`SealedShare`](super::SealedShare) of
/// that vault, so a share lifted into another vault does not open. It
/// is the same for all of a vault's versions: it separates vaults, not
/// versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VaultNonce([u8; 16]);

impl VaultNonce {
    /// A fresh random nonce, for a new vault.
    pub fn generate() -> Self {
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes).expect("failed to generate random bytes");
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}
