//! A web key as an actor: a member with no daemon, reading and writing
//! its vaults through the hub's HTTP API.
//!
//! It is `zim_api::hub::web_key::WebKey`, the client the browser SDK
//! runs, over the native bearer transport instead of `fetch`. Every
//! decision the browser would make (which head is valid, what to
//! prune) is made by that shared code here.

use anyhow::{anyhow, Result};
use zim_api::hub::vault::WriteHeadRequest;
use zim_api::hub::web_key::{call, BearerTransport, HubBlobStore, HubVault, HubVaultLog, WebKey};
use zim_api::hub::MeRequest;
use zim_api::Url;
use zim_core::account::IndexEntry;
use zim_core::blobs::BlobStore;
use zim_core::fs::{AbsPath, Manifest, Roster};
use zim_core::linked_data::Link;
use zim_core::vault::{VaultId, VaultLog};
use zim_crypto::{EntryRatchet, PrivateKey, SealedShare};

use crate::hub::Device;

pub struct WebKeyActor {
    key: PrivateKey,
    transport: BearerTransport,
    web_key: WebKey<BearerTransport>,
    runtime: tokio::runtime::Runtime,
}

impl WebKeyActor {
    /// A fresh key against the hub at `hub_url`. It can do nothing
    /// there until the hub enrolls [`Self::device`].
    pub fn new(hub_url: &str) -> Result<Self> {
        let key = PrivateKey::generate();
        let transport = BearerTransport::new(Url::parse(hub_url)?, key.clone());
        Ok(Self {
            web_key: WebKey::new(transport.clone(), key.clone()),
            transport,
            key,
            runtime: tokio::runtime::Runtime::new()?,
        })
    }

    /// This key as the hub enrolls it.
    pub fn device(&self) -> Device {
        Device {
            pubkey: self.key.public().to_hex(),
            kem_key: self.key.signed_kem_key().to_string(),
            web: true,
        }
    }

    /// The account's `did:web`: what a member shares a vault to.
    pub fn did(&self) -> Result<String> {
        let me = self.runtime.block_on(call(&self.transport, MeRequest))?;
        Ok(me.did.to_string())
    }

    /// The account's vaults: its index, after taking in the inbox.
    pub fn vaults(&self) -> Result<Vec<IndexEntry>> {
        Ok(self.runtime.block_on(self.web_key.vaults())?)
    }

    /// The tips the hub serves this account for `id`, unjudged.
    pub fn tips(&self, id: VaultId) -> Result<Vec<Link>> {
        let log = HubVaultLog::new(self.transport.clone(), None);
        let tips = self.runtime.block_on(log.tips(id))?;
        Ok(tips.into_iter().map(|tip| tip.link).collect())
    }

    /// Open `id` at the head this key validates among the hub's tips.
    pub fn open(&self, id: VaultId) -> Result<HubVault<BearerTransport>> {
        Ok(self.runtime.block_on(self.web_key.open(id))?)
    }

    pub fn cat(&self, vault: &HubVault<BearerTransport>, path: &str) -> Result<String> {
        let path = AbsPath::new(path).ok_or_else(|| anyhow!("bad path {path}"))?;
        let bytes = self.runtime.block_on(vault.fs().cat(&path))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Push a head on top of `on` that no member can open: a manifest
    /// that chains correctly in its plaintext half (so the hub takes
    /// it) and is sealed to this key alone, under a root the vault
    /// never had. What an enrolled device that is not a member can do
    /// to a vault whose id and head it knows.
    pub fn push_unreadable_head(&self, id: VaultId, on: &Link) -> Result<Link> {
        let blobs = HubBlobStore::new(self.transport.clone());
        self.runtime.block_on(async {
            let parent: Manifest = blobs.get_cbor(on).await?;
            let ratchet = EntryRatchet::seed();
            let mut body = parent.body().clone();
            body.height += 1;
            body.previous = on.clone();
            body.shares = vec![SealedShare::seal(
                &ratchet,
                body.height,
                &self.key.kem().public(),
                &body.nonce,
            )?];
            let mut roster = Roster::new();
            roster.add_member(self.key.public(), self.key.kem().public());
            let manifest = Manifest::seal(body, &roster, 0, &ratchet, &self.key)?;
            let link = blobs.put_cbor(&manifest).await?;
            let req = WriteHeadRequest {
                vault_id: id,
                manifest_hash: link.hash(),
            };
            call(&self.transport, req).await?;
            Ok(link)
        })
    }
}
