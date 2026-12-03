//! What a web key keeps about its vaults, stored by a hub that cannot
//! read it.
//!
//! A hub serves no vault list: it cannot tell whose a vault is. A web
//! key learns its vaults from two things the hub holds for its account:
//!
//! - the **account index**, one blob encrypted to the web key itself:
//!   each vault's local label and the last head the key validated (its
//!   trust anchor);
//! - the **inbox**, where a member who adds the web key to a vault
//!   drops an [`Invite`] sealed to the web key's X-Wing key.
//!
//! [`Account`] is the logic over an [`AccountStore`], the transport.
//! The browser SDK and the e2e harness run this same code against the
//! hub's HTTP API. Specified in `docs/architecture/vaults/hub.md`.

use std::fmt::{Debug, Display};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use zim_crypto::{sealed_box, KemPublicKey, KemSecretKey, PrivateKey};

use crate::vault::{Head, VaultId};

#[cfg(test)]
mod tests;

/// HKDF label for the key the index is encrypted under.
const INDEX_KEY_LABEL: &[u8] = b"zim/account-index/v1";
/// Sealed-box context for an invite.
const INVITE_CONTEXT: &[u8] = b"zim/invite/v1";
/// How many times a lost race for the index is retried.
const STORE_ATTEMPTS: usize = 4;

/// One vault the web key knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntry {
    pub vault_id: VaultId,
    /// The web key's own name for the vault.
    pub label: String,
    /// The last head the web key validated. `None` until it has opened
    /// the vault once.
    pub anchor: Option<Head>,
}

/// The account index: every vault the web key knows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountIndex {
    vaults: Vec<IndexEntry>,
}

impl AccountIndex {
    pub fn vaults(&self) -> &[IndexEntry] {
        &self.vaults
    }

    pub fn get(&self, id: VaultId) -> Option<&IndexEntry> {
        self.vaults.iter().find(|v| v.vault_id == id)
    }

    /// Add `id` under `label` unless it is already known. Returns
    /// whether it was new.
    pub fn add(&mut self, id: VaultId, label: String) -> bool {
        if self.get(id).is_some() {
            return false;
        }
        self.vaults.push(IndexEntry {
            vault_id: id,
            label,
            anchor: None,
        });
        true
    }

    /// Rename a known vault. Returns whether anything changed.
    pub fn set_label(&mut self, id: VaultId, label: String) -> bool {
        match self.vaults.iter_mut().find(|v| v.vault_id == id) {
            Some(entry) if entry.label != label => {
                entry.label = label;
                true
            }
            _ => false,
        }
    }

    /// Record `head` as the trust anchor of a known vault. Returns
    /// whether anything changed.
    pub fn set_anchor(&mut self, id: VaultId, head: Head) -> bool {
        match self.vaults.iter_mut().find(|v| v.vault_id == id) {
            Some(entry) if entry.anchor.as_ref() != Some(&head) => {
                entry.anchor = Some(head);
                true
            }
            _ => false,
        }
    }

    /// Forget a vault. Returns whether it was known.
    pub fn remove(&mut self, id: VaultId) -> bool {
        let before = self.vaults.len();
        self.vaults.retain(|v| v.vault_id != id);
        self.vaults.len() != before
    }

    /// Encrypt to `key` itself.
    pub fn seal(&self, key: &PrivateKey) -> Result<Vec<u8>, AccountCodecError> {
        let plaintext = serde_ipld_dagcbor::to_vec(self).map_err(|_| AccountCodecError)?;
        key.derive_secret(INDEX_KEY_LABEL)
            .encrypt(&plaintext)
            .map_err(|_| AccountCodecError)
    }

    pub fn open(sealed: &[u8], key: &PrivateKey) -> Result<Self, AccountCodecError> {
        let plaintext = key
            .derive_secret(INDEX_KEY_LABEL)
            .decrypt(sealed)
            .map_err(|_| AccountCodecError)?;
        serde_ipld_dagcbor::from_slice(&plaintext).map_err(|_| AccountCodecError)
    }
}

/// "Look at this vault": what a member drops in a web key's inbox after
/// adding it to a vault. A hint, not a grant: it carries no key, and
/// anyone who knows the web key's public key can make one. The web key
/// still has to find a share that opens for it in the vault itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub vault_id: VaultId,
    /// The sender's name for the vault, offered as a starting label.
    pub label: String,
}

impl Invite {
    pub fn seal(&self, recipient: &KemPublicKey) -> Result<Vec<u8>, AccountCodecError> {
        let plaintext = serde_ipld_dagcbor::to_vec(self).map_err(|_| AccountCodecError)?;
        sealed_box::seal(recipient, INVITE_CONTEXT, &plaintext).map_err(|_| AccountCodecError)
    }

    pub fn open(sealed: &[u8], recipient: &KemSecretKey) -> Result<Self, AccountCodecError> {
        let plaintext =
            sealed_box::open(recipient, INVITE_CONTEXT, sealed).map_err(|_| AccountCodecError)?;
        serde_ipld_dagcbor::from_slice(&plaintext).map_err(|_| AccountCodecError)
    }
}

/// The blob does not open for this key, or is not what it should be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("does not open for this key")]
pub struct AccountCodecError;

/// The stored index: its version and ciphertext.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredIndex {
    pub version: u64,
    pub blob: Vec<u8>,
}

/// An invite as the inbox holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredInvite {
    pub id: String,
    pub blob: Vec<u8>,
}

/// Where an account's index and inbox live: the hub, over HTTP.
#[async_trait]
pub trait AccountStore: Send + Sync {
    type Error: Display + Debug + Send;

    /// The stored index, `None` if the account has never written one.
    async fn load_index(&self) -> Result<Option<StoredIndex>, Self::Error>;

    /// Replace the index at `replaces` (0 = none stored yet) with
    /// `blob`. `Ok(false)` if the stored version is not `replaces`:
    /// someone else wrote first.
    async fn store_index(&self, replaces: u64, blob: Vec<u8>) -> Result<bool, Self::Error>;

    async fn invites(&self) -> Result<Vec<StoredInvite>, Self::Error>;

    async fn dismiss_invite(&self, id: &str) -> Result<(), Self::Error>;
}

#[derive(Debug, thiserror::Error)]
pub enum AccountError<E: Display + Debug> {
    #[error("account store: {0}")]
    Store(E),
    /// The stored index does not open with this key. It was written
    /// under another key, or damaged.
    #[error("the account index does not open with this key")]
    Unreadable,
    #[error("the account index kept changing underneath us")]
    Contended,
}

/// A web key's view of its account: the index, kept current.
#[derive(Debug, Clone)]
pub struct Account<S> {
    store: S,
    key: PrivateKey,
}

impl<S: AccountStore> Account<S> {
    pub fn new(store: S, key: PrivateKey) -> Self {
        Self { store, key }
    }

    /// The index as stored.
    pub async fn index(&self) -> Result<AccountIndex, AccountError<S::Error>> {
        Ok(self.load().await?.1)
    }

    /// Apply `change` to the index and store it, retrying when another
    /// session wrote first. `change` returns whether it changed
    /// anything; an unchanged index is not written.
    pub async fn update(
        &self,
        change: impl Fn(&mut AccountIndex) -> bool,
    ) -> Result<AccountIndex, AccountError<S::Error>> {
        for _ in 0..STORE_ATTEMPTS {
            let (version, mut index) = self.load().await?;
            if !change(&mut index) {
                return Ok(index);
            }
            let blob = index
                .seal(&self.key)
                .map_err(|_| AccountError::Unreadable)?;
            if self
                .store
                .store_index(version, blob)
                .await
                .map_err(AccountError::Store)?
            {
                return Ok(index);
            }
        }
        Err(AccountError::Contended)
    }

    /// Take in the inbox: every invite that opens for this key adds its
    /// vault to the index, then the invite is dismissed. Invites that
    /// do not open are dismissed too; nothing else can read them.
    pub async fn accept_invites(&self) -> Result<AccountIndex, AccountError<S::Error>> {
        let stored = self.store.invites().await.map_err(AccountError::Store)?;
        if stored.is_empty() {
            return self.index().await;
        }
        let kem = self.key.kem();
        let invites: Vec<Invite> = stored
            .iter()
            .filter_map(|invite| Invite::open(&invite.blob, &kem).ok())
            .collect();
        let index = self
            .update(|index| {
                let mut changed = false;
                for invite in &invites {
                    changed |= index.add(invite.vault_id, invite.label.clone());
                }
                changed
            })
            .await?;
        // Dismiss only after the index holds them.
        for invite in &stored {
            self.store
                .dismiss_invite(&invite.id)
                .await
                .map_err(AccountError::Store)?;
        }
        Ok(index)
    }

    async fn load(&self) -> Result<(u64, AccountIndex), AccountError<S::Error>> {
        match self.store.load_index().await.map_err(AccountError::Store)? {
            None => Ok((0, AccountIndex::default())),
            Some(stored) => {
                let index = AccountIndex::open(&stored.blob, &self.key)
                    .map_err(|_| AccountError::Unreadable)?;
                Ok((stored.version, index))
            }
        }
    }
}
