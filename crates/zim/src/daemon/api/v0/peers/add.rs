use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_crypto::{KemPublicKey, Signed};
use zim_did::Did;

use crate::daemon::api::client::ApiRequest;
use crate::ServiceState;

/// How long `peers add` waits for the new contact to answer with its
/// KEM key. Short: adding an offline peer must stay quick. A contact
/// added without the key cannot be shared with until `peers add` is run
/// again with the peer reachable (or with the key attached).
const KEM_FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AddRequest {
    pub nick: String,
    /// DID URL of the peer being added.
    pub did: String,
    /// Mark this contact trusted — auto-shared into the vaults you own.
    /// Defaults to `false` (shareable, but opt-in per vault).
    #[serde(default)]
    pub trusted: bool,
    #[serde(default)]
    pub notes: Option<String>,
    /// The contact's signed X-Wing key, when it came with the contact
    /// (the `kem_key` a peer's `/_status/identity` reports). Checked
    /// against `did` before it is cached. Without it the daemon asks
    /// the peer itself.
    #[serde(default)]
    pub kem_key: Option<Signed<KemPublicKey>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddResponse {
    pub nick: String,
    pub did: String,
    /// Whether the contact's X-Wing key is now cached — i.e. whether a
    /// vault can be shared to it without reaching it first.
    #[serde(default)]
    pub kem_key_known: bool,
}

pub async fn handler(
    State(state): State<ServiceState>,
    Json(req): Json<AddRequest>,
) -> Result<impl IntoResponse, AddError> {
    // Validate the DID parses before storing — better to fail fast
    // than persist garbage that resolver-callers will rediscover
    // later. We don't keep the parsed Identity; the DID string is
    // round-tripped through TOML and re-parsed on read.
    let identity = Did::parse(&req.did).map_err(|e| AddError::BadDid(e.to_string()))?;

    // An inline KEM key must be signed by the identity being added —
    // refuse the whole add rather than store a contact with a key that
    // is not theirs.
    let inline = match (&req.kem_key, identity.pubkey()) {
        (Some(key), Some(owner)) => Some(
            key.verify(&owner)
                .map_err(|e| AddError::BadKemKey(e.to_string()))?
                .clone(),
        ),
        (Some(_), None) => {
            return Err(AddError::BadKemKey(
                "a KEM key can only be attached to a did:key contact".into(),
            ))
        }
        (None, _) => None,
    };

    use zim_peer::PeerStore;
    state
        .peers()
        .upsert(&req.nick, identity.clone(), req.trusted, req.notes)
        .await
        .map_err(|e| AddError::Storage(e.to_string()))?;

    // Pairing is where the contact's KEM key is learned and checked:
    // inline, else by asking the peer. An offline peer is still a valid
    // contact, but nothing is shared with it until a later `peers add`
    // gets the key. Sharing never fetches it.
    let kem_pk = match (inline, identity.pubkey()) {
        (Some(kem_pk), _) => Some(kem_pk),
        (None, Some(peer)) => {
            tokio::time::timeout(KEM_FETCH_TIMEOUT, state.peer().coord().fetch_kem_key(peer))
                .await
                .ok()
                .and_then(Result::ok)
        }
        (None, None) => None,
    };
    if let Some(kem_pk) = &kem_pk {
        state
            .peers()
            .set_kem_pk(&identity, kem_pk)
            .await
            .map_err(|e| AddError::Storage(e.to_string()))?;
    }

    Ok((
        http::StatusCode::OK,
        Json(AddResponse {
            nick: req.nick,
            did: req.did,
            kem_key_known: kem_pk.is_some(),
        }),
    )
        .into_response())
}

#[derive(Debug, thiserror::Error)]
pub enum AddError {
    #[error("invalid DID: {0}")]
    BadDid(String),
    #[error("invalid KEM key: {0}")]
    BadKemKey(String),
    #[error("peer book: {0}")]
    Storage(String),
}

impl IntoResponse for AddError {
    fn into_response(self) -> axum::response::Response {
        match self {
            AddError::BadDid(_) | AddError::BadKemKey(_) => {
                (http::StatusCode::BAD_REQUEST, self.to_string()).into_response()
            }
            AddError::Storage(_) => {
                (http::StatusCode::INTERNAL_SERVER_ERROR, self.to_string()).into_response()
            }
        }
    }
}

impl ApiRequest for AddRequest {
    type Response = AddResponse;
    fn build_request(self, base_url: &Url, client: &Client) -> RequestBuilder {
        client
            .post(base_url.join("/api/v0/peers/add").unwrap())
            .json(&self)
    }
}
