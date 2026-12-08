//! Daemon-side hub client: a [`Client`] whose bearer is a JWT minted
//! from the daemon's identity key (`aud` = the hub URL). The browser
//! uses a plain cookie-authed [`Client`] against the same request types
//! instead of this.

use reqwest::Url;
use zim_crypto::{PrivateKey, PublicKey};

use crate::{ApiError, Client};

use zim_core::fs::Share;
use zim_core::vault::VaultId;
use zim_did::{Did, DidResolver};

use super::devices::{DevicesRequest, DevicesResponse};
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

    /// `GET /api/v0/devices` — the account and its device roster.
    pub async fn roster(&self) -> Result<DevicesResponse, ApiError> {
        self.client.call(DevicesRequest).await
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
    pub async fn publish(&self, vault_id: VaultId, share: Share) -> Result<(), ApiError> {
        self.client.call(PublishRequest { vault_id, share }).await
    }

    /// `DELETE /api/v0/vaults/{id}/mirror` — stop publishing the vault.
    pub async fn unpublish(&self, vault_id: VaultId) -> Result<(), ApiError> {
        self.client.call(UnpublishRequest { vault_id }).await
    }

    /// Where the hub's public gateway serves vault `vault_id`.
    pub fn gateway_url(&self, vault_id: VaultId) -> Url {
        gateway_url(self.client.base(), vault_id)
    }

    /// The hub's own identity key: its `/.well-known/did.json` DID,
    /// resolved. The `via` for web devices, and the recipient of a
    /// publish grant.
    pub async fn hub_key(&self, resolver: &dyn DidResolver) -> Result<PublicKey, ApiError> {
        let doc = self.did_doc("/.well-known/did.json").await?;
        let did = Did::parse(&doc.id).map_err(|e| ApiError::Other(e.to_string()))?;
        zim_did::resolve_pubkey(&did, resolver)
            .await
            .map_err(|e| ApiError::Other(e.to_string()))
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
