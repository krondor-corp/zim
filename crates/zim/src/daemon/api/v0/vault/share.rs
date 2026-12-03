use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::fs::Member;
use zim_core::linked_data::Link;
use zim_crypto::{KemPublicKey, PublicKey};
use zim_did::Did;
use zim_peer::PeerStore;

use crate::daemon::api::client::ApiRequest;
use crate::daemon::api::v0::vault::extractor::VaultHandle;
use crate::daemon::state::vault_lookup_response;
use crate::ServiceState;
use zim_peer::VaultLookupError;

/// How long a share waits for a peer to answer with its KEM key when
/// the contacts book has none cached.
const KEM_FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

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
    // *Share to a DID* — one operation across every shape. `did:key`
    // names one client; `did:web` resolves the document and yields one
    // client per verification method (the whole device set), each
    // sealed to its own key agreement key. The hub hosting a `did:web`
    // identity joins the vault's sync list, so members push ciphertext
    // to where those devices will look for it.
    let reaches = zim_did::resolve_reaches(&identity, state.resolver().as_ref())
        .await
        .map_err(|e| ShareError::BadPeer(e.to_string()))?;
    for reach in reaches {
        let kem_pk = match reach.kem {
            Some(kem_pk) => kem_pk,
            None => kem_key_for(&state, reach.client).await?,
        };
        vault
            .add_member(Member {
                sign_id: reach.client,
                kem_pk,
            })
            .map_err(|e| ShareError::Share(e.to_string()))?;
        if let Some(host) = reach.host {
            vault.add_sync(host);
        }
    }
    let link = vault
        .save()
        .await
        .map_err(|e| ShareError::Save(e.to_string()))?;
    let head = vault
        .head()
        .await
        .map_err(|e| ShareError::Save(e.to_string()))?;

    // Announce the new head to everyone in the roster. Each turns it into a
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

/// The X-Wing key to seal a share for `client` to, when its DID names
/// no document that publishes one: the contacts book's verified copy,
/// else the peer's own answer (checked against its identity).
async fn kem_key_for(state: &ServiceState, client: PublicKey) -> Result<KemPublicKey, ShareError> {
    let contacts = state
        .peers()
        .list()
        .await
        .map_err(|e| ShareError::Share(e.to_string()))?;
    let contact = contacts
        .into_iter()
        .find(|entry| entry.identity.pubkey() == Some(client));
    if let Some(kem_pk) = contact.as_ref().and_then(|entry| entry.kem_pk.clone()) {
        return Ok(kem_pk);
    }

    let fetch = state.peer().coord().fetch_kem_key(client);
    let kem_pk = tokio::time::timeout(KEM_FETCH_TIMEOUT, fetch)
        .await
        .map_err(|_| ShareError::NoKemKey(client.to_hex()))?
        .map_err(|_| ShareError::NoKemKey(client.to_hex()))?;
    if let Some(entry) = contact {
        // Best-effort cache; the share goes ahead either way.
        if let Err(e) = state.peers().set_kem_pk(&entry.identity, &kem_pk).await {
            tracing::debug!(peer = %entry.nick, "cache KEM key: {e}");
        }
    }
    Ok(kem_pk)
}

#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    #[error(transparent)]
    Vault(#[from] VaultLookupError),
    #[error("invalid peer: {0}")]
    BadPeer(String),
    /// A share is sealed to the peer's key agreement key, which a bare
    /// `did:key` does not carry.
    #[error(
        "no key agreement key known for {0}: the peer must be reachable once \
         (or added with `zim peers add --kem-key`) before a vault can be shared to it"
    )]
    NoKemKey(String),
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
            ShareError::NoKemKey(_) => {
                (http::StatusCode::CONFLICT, self.to_string()).into_response()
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
