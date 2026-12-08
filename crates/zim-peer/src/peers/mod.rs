//! The local peer book — one record per **key**.
//!
//! A [`PeerEntry`] is a key this daemon can share with and accept
//! pushes from: its Ed25519 identity and X-Wing key (verified together,
//! written together), where to deliver to it ([`KeyReach`]), and how we
//! came to know it ([`KeySource`]). An account is not a record: it is
//! the set of keys whose source is that account's `did:web`.
//!
//! [`PeerStore`] is the trait every binary plugs an impl into — a pure
//! storage abstraction with no transport coupling. The `zim` daemon
//! keeps a `peers` table in its `log.sqlite` ([`SqlitePeerStore`]);
//! [`MemoryPeerStore`] backs unit tests. The trait feeds the daemon's
//! `AcceptPolicy` (is this sender someone we know?) and sharing (who
//! is this DID, and what do we seal to?) — see [`keys_for`].

mod lookup;
mod memory;
mod sqlite;
pub use lookup::{keys_for, refresh_account, write_account, PeerLookupError};
pub use memory::MemoryPeerStore;
pub use sqlite::SqlitePeerStore;

use std::fmt::{Debug, Display};

use async_trait::async_trait;
use zim_crypto::{KemPublicKey, PublicKey};
use zim_did::{Did, KeyReach, WebDid};

/// How a key came to be in the book: its provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    /// Handed to us by the peer itself: pairing pinged it, or its
    /// signed key was pasted with it.
    Peer,
    /// Learned by resolving this `did:web`. Every key resolved from
    /// one DID is that account; removing the account removes them all.
    Resolved { did: WebDid },
}

/// One key in the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerEntry {
    /// The key's Ed25519 identity. The record's key.
    pub sign_id: PublicKey,
    /// Its X-Wing public key — what a vault share for it is sealed to.
    /// Whoever writes the record has verified it against `sign_id`.
    pub kem_pk: KemPublicKey,
    /// Where to deliver to it: dialed, or pushed to its hub.
    pub reach: KeyReach,
    /// How we learned it.
    pub source: KeySource,
    /// Whether this key is *trusted* (your own devices, plus anyone you
    /// explicitly trust).
    pub trusted: bool,
    /// The user's name for it. Every key of an account added by name
    /// carries that name; it is not unique.
    pub label: String,
}

impl PeerEntry {
    /// The key's own DID.
    pub fn did(&self) -> Did {
        Did::from_key(&self.sign_id)
    }

    /// The `did:web` this key was resolved from, if it was.
    pub fn account(&self) -> Option<&WebDid> {
        match &self.source {
            KeySource::Peer => None,
            KeySource::Resolved { did } => Some(did),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PeerStoreError<E> {
    #[error("unknown peer: {0}")]
    NotFound(String),
    #[error("backend: {0}")]
    Backend(E),
}

#[async_trait]
pub trait PeerStore: Send + Sync + Debug + Clone + 'static {
    /// Error type for the underlying storage backend.
    type Error: Display + Debug + Send + Sync + 'static;

    /// Every key, in the order it was first written.
    async fn list(&self) -> Result<Vec<PeerEntry>, PeerStoreError<Self::Error>>;

    /// Insert or replace the record for `entry.sign_id` — the one
    /// write. The record arrives whole: identity, KEM key, reach,
    /// source, trust and label, already verified by the caller.
    async fn upsert(&self, entry: PeerEntry) -> Result<(), PeerStoreError<Self::Error>>;

    /// Remove one key. Returns the removed record, or `NotFound`.
    async fn remove(&self, sign_id: &PublicKey) -> Result<PeerEntry, PeerStoreError<Self::Error>>;

    /// The record for `sign_id`, if we hold one.
    async fn get(
        &self,
        sign_id: &PublicKey,
    ) -> Result<Option<PeerEntry>, PeerStoreError<Self::Error>> {
        let entries = self.list().await?;
        Ok(entries.into_iter().find(|e| &e.sign_id == sign_id))
    }

    /// Whether a connection from `peer` is someone in the book: a key
    /// we hold, or the hub a key we hold is reached through. The spam
    /// gate at the sync layer calls this on every fresh `HeadAdvanced`.
    /// It reads the store only — nothing is resolved per inbound push.
    async fn knows(&self, peer: &PublicKey) -> Result<bool, PeerStoreError<Self::Error>> {
        let entries = self.list().await?;
        Ok(entries
            .iter()
            .any(|e| &e.sign_id == peer || e.reach.relay().as_ref() == Some(peer)))
    }

    /// Every key the user calls `label`.
    async fn labelled(&self, label: &str) -> Result<Vec<PeerEntry>, PeerStoreError<Self::Error>> {
        let entries = self.list().await?;
        Ok(entries.into_iter().filter(|e| e.label == label).collect())
    }

    /// Every key resolved from `did`: the account, as stored.
    async fn resolved_from(
        &self,
        did: &WebDid,
    ) -> Result<Vec<PeerEntry>, PeerStoreError<Self::Error>> {
        let entries = self.list().await?;
        Ok(entries
            .into_iter()
            .filter(|e| e.account() == Some(did))
            .collect())
    }

    /// Remove an account: every key resolved from `did`.
    async fn remove_resolved(
        &self,
        did: &WebDid,
    ) -> Result<Vec<PeerEntry>, PeerStoreError<Self::Error>> {
        let keys = self.resolved_from(did).await?;
        for key in &keys {
            self.remove(&key.sign_id).await?;
        }
        Ok(keys)
    }
}
