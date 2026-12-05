//! Daemon-side hub client: a [`Client`] whose bearer is a JWT minted
//! from the daemon's identity key (`aud` = the hub URL). The browser
//! uses a plain cookie-authed [`Client`] against the same request types
//! instead of this.

use reqwest::Url;
use zim_crypto::{KemPublicKey, PrivateKey, PublicKey};

use crate::{ApiError, Client};

use zim_core::vault::VaultId;
use zim_crypto::SealedShare;
use zim_did::{Did, DidResolver};

use super::account::{encode_blob, InviteRequest};
use super::devices::{Device, DevicesRequest};
use super::did_doc::{DidDoc, DidDocRequest};
use super::jwt;
use super::mirror::{gateway_url, PublicationRequest, PublishRequest, UnpublishRequest};

pub struct HubClient {
    client: Client,
    self_pubkey: PublicKey,
    hub_url: String,
}

impl HubClient {
    pub fn new(hub_url: &str, secret: PrivateKey) -> Result<Self, ApiError> {
        let base = Url::parse(hub_url)?;
        let hub_url = hub_url.trim_end_matches('/').to_string();
        // Mint once at construction — JWTs are short-lived but a CLI op
        // completes well inside the TTL.
        let token = jwt::mint(&secret, &hub_url);
        Ok(Self {
            client: Client::with_bearer(&base, &token)?,
            self_pubkey: secret.public(),
            hub_url,
        })
    }

    pub fn hub_url(&self) -> &str {
        &self.hub_url
    }

    /// This identity's public key.
    pub fn self_pubkey(&self) -> PublicKey {
        self.self_pubkey
    }

    /// `GET /api/v0/devices` — the account's device roster.
    pub async fn devices(&self) -> Result<Vec<Device>, ApiError> {
        Ok(self.client.call(DevicesRequest).await?.devices)
    }

    /// `GET /api/v0/vaults/{id}/mirror` — whether this account publishes
    /// the vault through the hub's gateway.
    pub async fn is_published(&self, vault_id: VaultId) -> Result<bool, ApiError> {
        Ok(self
            .client
            .call(PublicationRequest { vault_id })
            .await?
            .published)
    }

    /// `PUT /api/v0/vaults/{id}/mirror` — publish the vault through the
    /// hub's gateway with `share`, sealed to the hub's key.
    pub async fn publish(&self, vault_id: VaultId, share: SealedShare) -> Result<(), ApiError> {
        self.client.call(PublishRequest { vault_id, share }).await
    }

    /// `DELETE /api/v0/vaults/{id}/mirror` — stop publishing the vault.
    pub async fn unpublish(&self, vault_id: VaultId) -> Result<(), ApiError> {
        self.client.call(UnpublishRequest { vault_id }).await
    }

    /// Where the hub's public gateway serves vault `vault_id`.
    /// Drop `invite` (already sealed to the recipient) in the inbox of
    /// the account whose web key is `recipient`.
    pub async fn invite(&self, recipient: PublicKey, invite: &[u8]) -> Result<(), ApiError> {
        self.client
            .call(InviteRequest {
                recipient,
                blob: encode_blob(invite),
            })
            .await
    }

    pub fn gateway_url(&self, vault_id: VaultId) -> Url {
        gateway_url(self.client.base(), vault_id)
    }

    /// The hub's own identity key: its `/.well-known/did.json` DID,
    /// resolved. What a vault lists in its `sync` peers to be mirrored
    /// on this hub.
    pub async fn hub_key(&self, resolver: &dyn DidResolver) -> Result<PublicKey, ApiError> {
        let did = self.hub_did().await?;
        zim_did::resolve_pubkey(&did, resolver)
            .await
            .map_err(|e| ApiError::Other(e.to_string()))
    }

    /// The hub's key agreement key, checked against the identity key in
    /// the same document: what a publish grant is sealed to.
    pub async fn hub_kem_key(&self, resolver: &dyn DidResolver) -> Result<KemPublicKey, ApiError> {
        let did = self.hub_did().await?;
        let doc = resolver
            .resolve(&did)
            .await
            .map_err(|e| ApiError::Other(e.to_string()))?;
        let key = zim_did::pick_pubkey(&doc).map_err(|e| ApiError::Other(e.to_string()))?;
        doc.kem_key_for(&key).ok_or_else(|| {
            ApiError::Other(format!("{did} publishes no key agreement key it signed"))
        })
    }

    async fn hub_did(&self) -> Result<Did, ApiError> {
        let doc = self.did_doc("/.well-known/did.json").await?;
        Did::parse(&doc.id).map_err(|e| ApiError::Other(e.to_string()))
    }

    /// Fetch a DID document by absolute path (public, no auth).
    pub async fn did_doc(&self, path: &str) -> Result<DidDoc, ApiError> {
        self.client
            .call(DidDocRequest {
                path: path.to_string(),
            })
            .await
    }
}
