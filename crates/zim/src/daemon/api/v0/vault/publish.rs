//! `POST /api/v0/vaults/:vault_id/publish` — publish the vault through the
//! paired hub's public gateway.
//!
//! Seals this version's root state to the hub's key agreement key as a
//! *detached* share (off the manifest and off the roster, so the hub
//! reads but is never a member) and hands it to the hub, which pulls
//! the vault from this account's daemons and keeps it. Publishing is
//! out of band of the sync protocol. Revoking any share later re-seeds the vault and ends the
//! publication; publish again to resume.

use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_api::hub::HubClient;
use zim_core::vault::VaultId;
use zim_peer::VaultLookupError;

use crate::context::hub_session::HubSessionReadError;
use crate::context::HubSession;
use crate::daemon::api::client::ApiRequest;
use crate::daemon::api::v0::vault::extractor::VaultHandle;
use crate::daemon::state::vault_lookup_response;
use crate::ServiceState;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PublishRequest {
    #[serde(skip)]
    pub vault_id: VaultId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishResponse {
    /// Where the hub serves the vault.
    pub url: Url,
}

pub async fn handler(
    State(state): State<ServiceState>,
    VaultHandle { vault, .. }: VaultHandle,
    Json(_): Json<PublishRequest>,
) -> Result<impl IntoResponse, PublishError> {
    let client = paired_hub(&state)?;
    let hub = client
        .hub_kem_key(state.resolver().as_ref())
        .await
        .map_err(|e| PublishError::Hub(e.to_string()))?;
    let share = vault
        .detached_share(&hub)
        .map_err(|e| PublishError::Seal(e.to_string()))?;
    client
        .publish(vault.id(), share)
        .await
        .map_err(|e| PublishError::Hub(e.to_string()))?;
    Ok(Json(PublishResponse {
        url: client.gateway_url(vault.id()),
    }))
}

/// A client authenticated as this daemon to the hub it's paired with.
pub(super) fn paired_hub(state: &ServiceState) -> Result<HubClient, PublishError> {
    let session = HubSession::load(state.home())?.ok_or(PublishError::NotPaired)?;
    HubClient::new(&session.hub_url, state.peer().secret().clone())
        .map_err(|e| PublishError::Hub(e.to_string()))
}

#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    #[error(transparent)]
    Vault(#[from] VaultLookupError),
    #[error(transparent)]
    Session(#[from] HubSessionReadError),
    #[error("this daemon isn't paired with a hub (run `zim hub login`)")]
    NotPaired,
    #[error("seal to the hub: {0}")]
    Seal(String),
    #[error("hub: {0}")]
    Hub(String),
}

impl IntoResponse for PublishError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            PublishError::Vault(e) => return vault_lookup_response(e),
            PublishError::NotPaired => http::StatusCode::CONFLICT,
            PublishError::Hub(_) => http::StatusCode::BAD_GATEWAY,
            PublishError::Session(_) | PublishError::Seal(_) => {
                http::StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        (status, self.to_string()).into_response()
    }
}

impl ApiRequest for PublishRequest {
    type Response = PublishResponse;
    fn build_request(self, base_url: &Url, client: &Client) -> RequestBuilder {
        let url = base_url
            .join(&format!("/api/v0/vaults/{}/publish", self.vault_id))
            .unwrap();
        client.post(url).json(&self)
    }
}
