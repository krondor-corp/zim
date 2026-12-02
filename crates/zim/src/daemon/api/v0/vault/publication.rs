//! `POST /api/v0/vaults/:vault_id/publication` — whether this account
//! publishes the vault through the paired hub's gateway, and where.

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
pub struct PublicationRequest {
    #[serde(skip)]
    pub vault_id: VaultId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicationResponse {
    /// Where the hub serves the vault; `None` while it isn't published.
    pub url: Option<Url>,
}

pub async fn handler(
    State(state): State<ServiceState>,
    VaultHandle { vault, .. }: VaultHandle,
    Json(_): Json<PublicationRequest>,
) -> Result<impl IntoResponse, PublishError> {
    let (session, client) = paired_hub(&state)?;
    let published = client
        .is_published(vault.id())
        .await
        .map_err(|e| PublishError::Hub(e.to_string()))?;
    let url = if published {
        Some(gateway_url(&session, vault.id())?)
    } else {
        None
    };
    Ok(Json(PublicationResponse { url }))
}

impl ApiRequest for PublicationRequest {
    type Response = PublicationResponse;
    fn build_request(self, base_url: &Url, client: &Client) -> RequestBuilder {
        let url = base_url
            .join(&format!("/api/v0/vaults/{}/publication", self.vault_id))
            .unwrap();
        client.post(url).json(&self)
    }
}
