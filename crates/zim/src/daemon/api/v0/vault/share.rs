use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::linked_data::Link;
use zim_did::{Did, Reach};

use crate::daemon::api::client::ApiRequest;
use crate::daemon::api::v0::vault::extractor::VaultHandle;
use crate::daemon::state::vault_lookup_response;
use crate::ServiceState;
use zim_peer::{keys_for, VaultLookupError};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShareRequest {
    #[serde(skip)]
    pub vault_id: zim_core::vault::VaultId,
    /// DID URL of the peer being granted access.
    /// Examples: `did:key:z6Mk…`, `did:web:hub.example.com:u:alice`.
    pub peer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareResponse {
    pub peer: String,
    pub link: Link,
    pub height: u64,
}

pub async fn handler(
    State(state): State<ServiceState>,
    VaultHandle { mut vault, .. }: VaultHandle,
    Json(req): Json<ShareRequest>,
) -> Result<impl IntoResponse, ShareError> {
    let identity = Did::parse(&req.peer).map_err(|e| ShareError::BadPeer(e.to_string()))?;
    // *Share to a DID* — one operation across every shape. Each
    // device gets its own reach, sealed to its own client; the storage
    // layer stays pubkey-shaped, so resolution stops at this boundary.
    let reaches = reaches_for(&state, &identity).await?;
    for reach in &reaches {
        vault
            .add_reach(reach.clone())
            .map_err(|e| ShareError::Share(e.to_string()))?;
    }
    let link = vault
        .save()
        .await
        .map_err(|e| ShareError::Save(e.to_string()))?;
    let head = vault
        .head()
        .await
        .map_err(|e| ShareError::Save(e.to_string()))?;

    // Announce the new head to every shareholder. Each turns it into a
    // pull: a freshly-added sharee bootstraps the vault (it accepts
    // because we're in its address book — sharing is mutual by
    // construction), an existing one fast-forwards. Fire-and-forget; if
    // a peer is offline it misses this and re-running `share` re-fires.
    state.peer().announce_head(&vault, head.clone()).await;

    Ok((
        http::StatusCode::OK,
        Json(ShareResponse {
            peer: req.peer,
            link,
            height: head.height,
        }),
    )
        .into_response())
}

/// Who a share to `identity` goes to.
///
/// One reach per key the peer book holds for `identity`: a relayed
/// key is routed via its hub, every other key is dialed. The store
/// answers; the hub is asked only the first time an account is shared
/// with, and what it returns is stored. Nothing is re-resolved per
/// share.
async fn reaches_for(state: &ServiceState, identity: &Did) -> Result<Vec<Reach>, ShareError> {
    let keys = keys_for(state.peers(), state.resolver().as_ref(), identity)
        .await
        .map_err(|e| ShareError::BadPeer(e.to_string()))?;
    Ok(keys
        .iter()
        .map(|key| Reach {
            client: key.sign_id,
            via: key.reach.relay().map(|hub| (Did::from_key(&hub), hub)),
        })
        .collect())
}

#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    #[error(transparent)]
    Vault(#[from] VaultLookupError),
    #[error("invalid peer hex: {0}")]
    BadPeer(String),
    #[error("share: {0}")]
    Share(String),
    #[error("save: {0}")]
    Save(String),
}

impl IntoResponse for ShareError {
    fn into_response(self) -> axum::response::Response {
        match self {
            ShareError::Vault(e) => vault_lookup_response(e),
            ShareError::BadPeer(_) => {
                (http::StatusCode::BAD_REQUEST, self.to_string()).into_response()
            }
            _ => (http::StatusCode::INTERNAL_SERVER_ERROR, self.to_string()).into_response(),
        }
    }
}

impl ApiRequest for ShareRequest {
    type Response = ShareResponse;
    fn build_request(self, base_url: &Url, client: &Client) -> RequestBuilder {
        let url = base_url
            .join(&format!("/api/v0/vaults/{}/share", self.vault_id))
            .unwrap();
        client.post(url).json(&self)
    }
}
