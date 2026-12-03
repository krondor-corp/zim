//! `Vault::history` — chain walk against the log.
//!
//! Plaintext metadata only: walks the [`VaultLog`] backward from a given
//! height and returns one `HistoryEntry` per step. Manifest decryption
//! is **not** required — relays, the browser, and the daemon all use
//! the same walker.

use serde::Serialize;

use zim_crypto::PublicKey;

use crate::linked_data::Link;

/// One revision in the chain.
///
/// `previous` is `None` for the genesis entry. The relationship to
/// `link` is purely the canonical (lexicographically greatest) head at
/// each height — forks are resolved by the sync layer before history
/// is asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    pub height: u64,
    pub link: Link,
}

/// Whether a key can read a version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// The key holds a share in the version.
    Readable,
    /// It doesn't: a key granted later can't open versions from before
    /// its grant. Permanent.
    Sealed,
    /// The manifest couldn't be fetched. Says nothing about access;
    /// opening the version again may work.
    Unavailable,
}

/// One entry of the version chain, as a front end lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct VersionSummary {
    pub height: u64,
    pub manifest: Link,
    /// The key that signed the version; `None` when its manifest couldn't
    /// be fetched or opened (the author is inside the encrypted roster).
    pub author: Option<PublicKey>,
    pub access: Access,
}
