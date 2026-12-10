use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_did::{KeyReach, WebDid};

use crate::daemon::api::client::ApiRequest;
use crate::ServiceState;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ListRequest {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListResponse {
    pub peers: Vec<PeerInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    /// The user's name for the key. Every key of an account added by
    /// name carries that name.
    pub nick: String,
    /// The key's own `did:key`.
    pub did: String,
    /// Where a push for it is delivered: dialed, or to its hub.
    pub reach: KeyReach,
    /// The `did:web` it was resolved from. `None` for a key the peer
    /// handed us itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<WebDid>,
    /// Whether this key is trusted (auto-shared into owned vaults).
    #[serde(default)]
    pub trusted: bool,
}

pub async fn handler(
    State(state): State<ServiceState>,
    Json(_req): Json<ListRequest>,
) -> Result<impl IntoResponse, ListError> {
    use zim_peer::PeerStore;
    let entries = state
        .peers()
        .list()
        .await
        .map_err(|e| ListError::Load(e.to_string()))?;
    let peers = entries
        .into_iter()
        .map(|e| PeerInfo {
            did: e.did().to_string(),
            account: e.account().cloned(),
            reach: e.reach,
            trusted: e.trusted,
            nick: e.label,
        })
        .collect();
    Ok((http::StatusCode::OK, Json(ListResponse { peers })).into_response())
}

#[derive(Debug, thiserror::Error)]
pub enum ListError {
    #[error("load peers: {0}")]
    Load(String),
}

impl IntoResponse for ListError {
    fn into_response(self) -> axum::response::Response {
        (http::StatusCode::INTERNAL_SERVER_ERROR, self.to_string()).into_response()
    }
}

impl ApiRequest for ListRequest {
    type Response = ListResponse;
    fn build_request(self, base_url: &Url, client: &Client) -> RequestBuilder {
        client
            .post(base_url.join("/api/v0/peers/list").unwrap())
            .json(&self)
    }
}
