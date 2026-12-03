//! The web key's client: a vault member that has no store of its own
//! and reads and writes its vaults through a hub's HTTP API.
//!
//! [`WebKey`] is the whole flow, over a [`Transport`]: find the
//! account's vaults (index and inbox), open one at the head it
//! validates out of the hub's tips, follow it, write to it, and walk
//! its history. Every decision is `zim-core`'s
//! (`vault::resolved`, `vault::validate`, `account`); this module is
//! those run against the hub's routes.
//!
//! The browser SDK (`zim-hub-wasm`) and the e2e harness both drive
//! this code, each with its own transport. Specified in
//! `docs/architecture/vaults/hub.md`.

use zim_core::account::{Account, AccountError, IndexEntry};
use zim_core::fs::Member;
use zim_core::vault::resolved::{open_resolved, ResolveError};
use zim_core::vault::{default_label, Head, Vault, VaultError, VaultId, VaultLog, VaultLogError};
use zim_crypto::{PrivateKey, PublicKey};

mod account;
mod blobs;
mod history;
mod log;
#[cfg(test)]
mod tests;
mod transport;

pub use account::HubAccountStore;
pub use blobs::HubBlobStore;
pub use log::HubVaultLog;
#[cfg(not(target_arch = "wasm32"))]
pub use transport::BearerTransport;
pub use transport::{call, Route, Transport, TransportError};

/// A vault held at a hub, open for a web key.
pub type HubVault<T> = Vault<HubBlobStore<T>, HubVaultLog<T>>;

#[derive(Debug, thiserror::Error)]
pub enum WebKeyError {
    #[error(transparent)]
    Account(#[from] AccountError<TransportError>),
    #[error(transparent)]
    Resolve(#[from] Box<ResolveError<TransportError>>),
    #[error(transparent)]
    Vault(#[from] Box<VaultError<TransportError>>),
    #[error("no version at height {0}")]
    NoSuchVersion(u64),
}

impl From<ResolveError<TransportError>> for WebKeyError {
    fn from(e: ResolveError<TransportError>) -> Self {
        Self::Resolve(Box::new(e))
    }
}

impl From<VaultError<TransportError>> for WebKeyError {
    fn from(e: VaultError<TransportError>) -> Self {
        Self::Vault(Box::new(e))
    }
}

impl From<VaultLogError<TransportError>> for WebKeyError {
    fn from(e: VaultLogError<TransportError>) -> Self {
        VaultError::from(e).into()
    }
}

#[derive(Debug, Clone)]
pub struct WebKey<T> {
    transport: T,
    key: PrivateKey,
}

impl<T: Transport> WebKey<T> {
    pub fn new(transport: T, key: PrivateKey) -> Self {
        Self { transport, key }
    }

    fn account(&self) -> Account<HubAccountStore<T>> {
        Account::new(
            HubAccountStore::new(self.transport.clone()),
            self.key.clone(),
        )
    }

    fn blobs(&self) -> HubBlobStore<T> {
        HubBlobStore::new(self.transport.clone())
    }

    fn log(&self, label: Option<String>) -> HubVaultLog<T> {
        HubVaultLog::new(self.transport.clone(), label)
    }

    /// The account's vaults: the index, after taking in the inbox.
    ///
    /// An entry is something the key was told about, not something it
    /// can open: an invite is a hint, and the vault it names may not
    /// have reached the hub yet, or may never open for this key.
    pub async fn vaults(&self) -> Result<Vec<IndexEntry>, WebKeyError> {
        Ok(self.account().accept_invites().await?.vaults().to_vec())
    }

    /// Mint a vault at the hub, sealed to `members` and listing `sync`
    /// from genesis, and file it in the index under `label`.
    pub async fn create(
        &self,
        label: String,
        members: &[Member],
        sync: &[PublicKey],
    ) -> Result<HubVault<T>, WebKeyError> {
        let vault = Vault::init_with(
            label.clone(),
            &self.key,
            members,
            sync,
            self.blobs(),
            self.log(Some(label.clone())),
        )
        .await?;
        // Our own genesis is the first head we trust.
        let anchor = Head::new(vault.manifest_link().clone(), vault.height());
        self.account()
            .update(|index| {
                let added = index.add(vault.id(), label.clone());
                index.set_anchor(vault.id(), anchor.clone()) || added
            })
            .await?;
        Ok(vault)
    }

    /// Open vault `id` at the head this key validates among the hub's
    /// tips, starting from the anchor in the index (first contact when
    /// there is none), and move the anchor there. A vault opened by id
    /// joins the index under a default label.
    pub async fn open(&self, id: VaultId) -> Result<HubVault<T>, WebKeyError> {
        let known = self.account().index().await?.get(id).cloned();
        let label = known.as_ref().map(|entry| entry.label.clone());
        let anchor = known.and_then(|entry| entry.anchor).map(|head| head.link);
        let vault = open_resolved(
            id,
            self.blobs(),
            self.log(label),
            &self.key,
            anchor.as_ref(),
        )
        .await?;
        self.anchor(&vault).await?;
        Ok(vault)
    }

    /// Follow the hub: re-resolve when its tips are anything other
    /// than the head `vault` is at. Returns whether the vault moved.
    /// Staged, unsaved changes are dropped when it does.
    pub async fn refresh(&self, vault: &mut HubVault<T>) -> Result<bool, WebKeyError> {
        let id = vault.id();
        let tips = vault.log().tips(id, &[]).await?;
        let at_head = |head: &Head| head.link.hash() == vault.manifest_link().hash();
        if matches!(tips.as_slice(), [only] if at_head(only)) {
            return Ok(false);
        }
        let fresh = open_resolved(
            id,
            vault.blobs().clone(),
            vault.log().clone(),
            &self.key,
            Some(vault.manifest_link()),
        )
        .await?;
        if fresh.manifest_link().hash() == vault.manifest_link().hash() {
            return Ok(false);
        }
        *vault = fresh;
        self.anchor(vault).await?;
        Ok(true)
    }

    /// Record `vault`'s head as its trust anchor in the index.
    async fn anchor(&self, vault: &HubVault<T>) -> Result<(), WebKeyError> {
        let id = vault.id();
        let head = Head::new(vault.manifest_link().clone(), vault.height());
        self.account()
            .update(|index| {
                let added = index.add(id, default_label(id));
                index.set_anchor(id, head.clone()) || added
            })
            .await?;
        Ok(())
    }
}
