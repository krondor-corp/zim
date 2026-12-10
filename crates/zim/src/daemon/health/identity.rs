//! `GET /_status/identity` — the peer's public keys: its Ed25519
//! identity and the X-Wing KEM key (signed by that identity) that vault
//! shares for it are sealed to.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};

use crate::daemon::api::client::ApiRequest;
use crate::daemon::state::ServiceState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdentityRequest {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdentityResponse {
    /// Hex-encoded Ed25519 public key.
    pub node_id: String,
    /// This peer's X-Wing public key signed by `node_id` — the text
    /// form of `zim_crypto::Signed<KemPublicKey>`. Hand it to whoever needs to
    /// share with this peer without dialing it first.
    pub kem_key: String,
}

impl ApiRequest for IdentityRequest {
    type Response = IdentityResponse;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        client.get(base.join("/_status/identity").unwrap())
    }
}

#[tracing::instrument(skip(state))]
pub async fn handler(State(state): State<ServiceState>) -> Response {
    let node_id = state.peer().id().to_hex();
    let kem_key = state.peer().secret().signed_kem_key().to_string();
    (StatusCode::OK, Json(IdentityResponse { node_id, kem_key })).into_response()
}
