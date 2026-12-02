//! `POST /api/v0/vaults/:vault_id/unpublish` — stop serving the vault
//! through the paired hub's gateway (drops this account's grant).

use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::vault::VaultId;

use crate::daemon::api::client::ApiRequest;
use crate::daemon::api::v0::vault::extractor::VaultHandle;
use crate::daemon::api::v0::vault::publish::{gateway_url, paired_hub, PublishError};
use crate::ServiceState;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UnpublishRequest {
    #[serde(skip)]
    pub vault_id: VaultId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnpublishResponse {
    /// The address the hub no longer serves.
    pub url: Url,
}

pub async fn handler(
    State(state): State<ServiceState>,
    VaultHandle { vault, .. }: VaultHandle,
    Json(_): Json<UnpublishRequest>,
) -> Result<impl IntoResponse, PublishError> {
    let (session, client) = paired_hub(&state)?;
    client
        .unpublish(vault.id())
        .await
        .map_err(|e| PublishError::Hub(e.to_string()))?;
    Ok(Json(UnpublishResponse {
        url: gateway_url(&session, vault.id())?,
    }))
}

impl ApiRequest for UnpublishRequest {
    type Response = UnpublishResponse;
    fn build_request(self, base_url: &Url, client: &Client) -> RequestBuilder {
        let url = base_url
            .join(&format!("/api/v0/vaults/{}/unpublish", self.vault_id))
            .unwrap();
        client.post(url).json(&self)
    }
}
