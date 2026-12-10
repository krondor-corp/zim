//! `POST /api/v0/vaults/:vault_id/rename` — change this daemon's label
//! for the vault.
//!
//! A vault carries no name: the label lives in this daemon's log and
//! nowhere else. Renaming writes no manifest and tells no peer.

use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::vault::{VaultId, VaultLog};
use zim_peer::VaultLookupError;

use crate::daemon::api::client::ApiRequest;
use crate::daemon::api::v0::vault::extractor::VaultHandle;
use crate::daemon::state::vault_lookup_response;
use crate::ServiceState;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RenameRequest {
    #[serde(skip)]
    pub vault_id: VaultId,
    /// The new label.
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenameResponse {
    pub vault_id: VaultId,
    /// The label the vault had before.
    pub previous: String,
    pub name: String,
}

pub async fn handler(
    State(state): State<ServiceState>,
    VaultHandle { id, vault }: VaultHandle,
    Json(req): Json<RenameRequest>,
) -> Result<impl IntoResponse, RenameError> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(RenameError::Empty);
    }
    state
        .peer()
        .coord()
        .log()
        .set_label(id, name.to_string())
        .await
        .map_err(|e| RenameError::Log(e.to_string()))?;
    Ok(Json(RenameResponse {
        vault_id: id,
        previous: vault.label().to_string(),
        name: name.to_string(),
    }))
}

#[derive(Debug, thiserror::Error)]
pub enum RenameError {
    #[error(transparent)]
    Vault(#[from] VaultLookupError),
    #[error("a vault name cannot be empty")]
    Empty,
    #[error("log: {0}")]
    Log(String),
}

impl IntoResponse for RenameError {
    fn into_response(self) -> axum::response::Response {
        let status = match self {
            RenameError::Vault(e) => return vault_lookup_response(e),
            RenameError::Empty => http::StatusCode::BAD_REQUEST,
            RenameError::Log(_) => http::StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, self.to_string()).into_response()
    }
}

impl ApiRequest for RenameRequest {
    type Response = RenameResponse;
    fn build_request(self, base_url: &Url, client: &Client) -> RequestBuilder {
        let url = base_url
            .join(&format!("/api/v0/vaults/{}/rename", self.vault_id))
            .unwrap();
        client.post(url).json(&self)
    }
}
