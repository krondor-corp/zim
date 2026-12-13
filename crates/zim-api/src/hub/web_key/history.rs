//! A vault's past, as the web key sees it.
//!
//! A hub's log holds every branch it was pushed, so "the entry at
//! height N" is not a version of the vault: it may be a removed
//! member's fork. History is the chain below the head the key trusts,
//! walked by `previous` links.

use zim_core::blobs::BlobStore;
use zim_core::fs::Manifest;
use zim_core::linked_data::Link;
use zim_core::vault::{Access, Vault, VaultId, VersionSummary};

use super::transport::Transport;
use super::{HubVault, WebKey, WebKeyError};

impl<T: Transport> WebKey<T> {
    /// Up to `limit` versions, newest first, from height `from` (the
    /// trusted head when `None`) downward.
    ///
    /// A version this key cannot open lists as sealed, without its
    /// author. The walk stops at a manifest the hub cannot serve: what
    /// lies below it is not known.
    pub async fn history(
        &self,
        id: VaultId,
        from: Option<u64>,
        limit: usize,
    ) -> Result<Vec<VersionSummary>, WebKeyError> {
        let blobs = self.blobs();
        let mut link = self.trusted_head(id).await?;
        let mut versions = Vec::new();
        while versions.len() < limit {
            let Ok(manifest) = blobs.get_cbor::<Manifest, _>(&link).await else {
                // Only worth a row when it is the version asked for
                // first; its height is otherwise a guess.
                break;
            };
            if from.is_none_or(|from| manifest.height() <= from) {
                let (author, access) = match manifest.open(&self.key) {
                    Ok(open) => (Some(open.author), Access::Readable),
                    Err(_) => (None, Access::Sealed),
                };
                versions.push(VersionSummary {
                    height: manifest.height(),
                    manifest: link.clone(),
                    author,
                    access,
                });
            }
            if manifest.is_genesis() {
                break;
            }
            link = manifest.previous().clone();
        }
        Ok(versions)
    }

    /// The vault as it was at `height` on the trusted chain. Read
    /// only: a save through the handle would fork from an old height.
    pub async fn open_at(&self, id: VaultId, height: u64) -> Result<HubVault<T>, WebKeyError> {
        let blobs = self.blobs();
        let mut link = self.trusted_head(id).await?;
        loop {
            let manifest: Manifest = blobs
                .get_cbor(&link)
                .await
                .map_err(|_| WebKeyError::NoSuchVersion(height))?;
            if manifest.height() == height {
                break;
            }
            if manifest.height() < height || manifest.is_genesis() {
                return Err(WebKeyError::NoSuchVersion(height));
            }
            link = manifest.previous().clone();
        }
        Ok(Vault::open_with_head(id, link, blobs, self.log(None), &self.key).await?)
    }

    /// The head this key last validated; resolved now when it has
    /// never opened the vault.
    async fn trusted_head(&self, id: VaultId) -> Result<Link, WebKeyError> {
        let index = self.account().index().await?;
        match index.get(id).and_then(|entry| entry.anchor.clone()) {
            Some(anchor) => Ok(anchor.link),
            None => Ok(self.open(id).await?.manifest_link().clone()),
        }
    }
}
