//! [`HubVaultLog`] — what a hub serves of a vault, as a [`VaultLog`].
//!
//! A hub keeps every branch it is pushed and cannot judge any of them,
//! so this log has tips and no head. Reading "the head" off it is an
//! error on purpose: the caller resolves one with
//! `zim_core::vault::resolved` and holds on to it.

use async_trait::async_trait;
use zim_core::linked_data::Link;
use zim_core::vault::{Head, VaultId, VaultLog, VaultLogError};

use super::transport::{call, Transport, TransportError};
use crate::hub::vault::{HeadsRequest, PruneRequest, WriteHeadRequest, MAX_PRUNE_LINKS};

type LogResult<V> = Result<V, VaultLogError<TransportError>>;

fn unsupported(what: &str) -> VaultLogError<TransportError> {
    VaultLogError::Provider(TransportError {
        status: None,
        message: format!("a hub's log {what}"),
    })
}

#[derive(Clone, Debug)]
pub struct HubVaultLog<T> {
    transport: T,
    /// The web key's label for the vault this log is opened for. Labels
    /// live in the account index; the hub's log has none.
    label: Option<String>,
}

impl<T: Transport> HubVaultLog<T> {
    pub fn new(transport: T, label: Option<String>) -> Self {
        Self { transport, label }
    }
}

#[async_trait]
impl<T: Transport> VaultLog for HubVaultLog<T> {
    type Error = TransportError;

    async fn exists(&self, id: VaultId) -> LogResult<bool> {
        Ok(!self.tips(id, &[]).await?.is_empty())
    }

    /// The tips at `height`. Entries below the tips are not listed by
    /// a hub; walk `previous` links from a resolved head instead.
    async fn heads(&self, id: VaultId, height: u64) -> LogResult<Vec<Link>> {
        let tips = self.tips(id, &[]).await?;
        Ok(tips
            .into_iter()
            .filter(|tip| tip.height == height)
            .map(|tip| tip.link)
            .collect())
    }

    /// `POST /head`: the hub checks that the manifest chains to
    /// something it holds, then stores it as one more branch.
    async fn append(
        &self,
        id: VaultId,
        _name: String,
        current: Link,
        _previous: Option<Link>,
        _height: u64,
    ) -> LogResult<()> {
        let req = WriteHeadRequest {
            vault_id: id,
            manifest_hash: current.hash().to_hex(),
        };
        call(&self.transport, req).await?;
        Ok(())
    }

    /// The hub's tips, minus what this account pruned there. `hidden`
    /// only filters the reply: the hub decides what a hidden tip
    /// uncovers, and it does that for prunes, not for this argument.
    async fn tips(&self, id: VaultId, hidden: &[Link]) -> LogResult<Vec<Head>> {
        let tips = match call(&self.transport, HeadsRequest { vault_id: id }).await {
            Ok(reply) => reply.tips,
            Err(e) if e.is_not_found() => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        Ok(tips
            .into_iter()
            .filter(|tip| !hidden.iter().any(|h| h.hash() == tip.link.hash()))
            .collect())
    }

    async fn height(&self, id: VaultId) -> LogResult<u64> {
        let tips = self.tips(id, &[]).await?;
        tips.iter()
            .map(|tip| tip.height)
            .max()
            .ok_or(VaultLogError::HeadNotFound(0))
    }

    async fn has(&self, id: VaultId, link: Link) -> LogResult<Vec<u64>> {
        let tips = self.tips(id, &[]).await?;
        Ok(tips
            .into_iter()
            .filter(|tip| tip.link.hash() == link.hash())
            .map(|tip| tip.height)
            .collect())
    }

    /// Never the greatest tip: that may be junk, or a removed member's
    /// fork.
    async fn head(&self, _id: VaultId, _height: Option<u64>) -> LogResult<Head> {
        Err(unsupported("names no head; resolve one from its tips"))
    }

    /// A hub lists no vaults; the account index does.
    async fn list_vaults(&self) -> LogResult<Vec<VaultId>> {
        Ok(Vec::new())
    }

    async fn label(&self, _id: VaultId) -> LogResult<Option<String>> {
        Ok(self.label.clone())
    }

    /// `POST /prune`: the hub stops serving this account these entries.
    async fn prune(&self, id: VaultId, links: &[Link]) -> LogResult<()> {
        for chunk in links.chunks(MAX_PRUNE_LINKS) {
            let req = PruneRequest {
                vault_id: id,
                links: chunk.to_vec(),
            };
            call(&self.transport, req).await?;
        }
        Ok(())
    }

    async fn set_label(&self, _id: VaultId, _label: String) -> LogResult<()> {
        Err(unsupported(
            "keeps no labels; they are in the account index",
        ))
    }
}
