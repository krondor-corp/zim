use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};

use crate::daemon::api::client::ApiRequest;
use crate::daemon::api::v0::vault::extractor::VaultHandle;
use crate::daemon::state::vault_lookup_response;
use crate::ServiceState;
use zim_peer::VaultLookupError;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SharesRequest {
    #[serde(skip)]
    pub vault_id: zim_core::vault::VaultId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharesResponse {
    /// DID URL of the daemon's own identity — lets the CLI mark
    /// which row corresponds to "you" without a separate identity
    /// round-trip. Format: `did:key:z…` (daemons are always
    /// `did:key`).
    pub you: String,
    /// The vault's members: everyone who can read and write.
    pub shares: Vec<ShareInfo>,
    /// Peers that hold the vault without being members (hubs,
    /// mirrors), as `did:key` URLs.
    #[serde(default)]
    pub sync: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareInfo {
    /// DID URL of the member (who decrypts).
    pub peer: String,
    /// Hex Ed25519 key of the member.
    pub key: String,
}

/// Read from the decrypted roster — only a member can list a vault's
/// members; the manifest itself names no one.
pub async fn handler(
    State(state): State<ServiceState>,
    VaultHandle { vault, .. }: VaultHandle,
    Json(_req): Json<SharesRequest>,
) -> Result<impl IntoResponse, SharesError> {
    let did = |key: &zim_crypto::PublicKey| zim_did::Did::from_key(key).to_string();
    let roster = vault.roster();
    let shares = roster
        .member_ids()
        .map(|key| ShareInfo {
            peer: did(key),
            key: key.to_hex(),
        })
        .collect();
    let sync = roster.sync().map(did).collect();
    let you = did(&state.peer().secret().public());
    Ok((
        http::StatusCode::OK,
        Json(SharesResponse { you, shares, sync }),
    )
        .into_response())
}

#[derive(Debug, thiserror::Error)]
pub enum SharesError {
    #[error(transparent)]
    Vault(#[from] VaultLookupError),
}

impl IntoResponse for SharesError {
    fn into_response(self) -> axum::response::Response {
        match self {
            SharesError::Vault(e) => vault_lookup_response(e),
        }
    }
}

impl ApiRequest for SharesRequest {
    type Response = SharesResponse;
    fn build_request(self, base_url: &Url, client: &Client) -> RequestBuilder {
        let url = base_url
            .join(&format!("/api/v0/vaults/{}/shares", self.vault_id))
            .unwrap();
        client.post(url).json(&self)
    }
}
