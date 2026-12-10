use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};

use zim_peer::{PeerEntry, PeerStore, PeerStoreError};

use crate::daemon::api::client::ApiRequest;
use crate::ServiceState;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RmRequest {
    pub nick: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RmResponse {
    pub nick: String,
    /// The `did:key` of every key removed.
    pub removed: Vec<String>,
}

pub async fn handler(
    State(state): State<ServiceState>,
    Json(req): Json<RmRequest>,
) -> Result<impl IntoResponse, RmError> {
    let removed = remove_named(state.peers(), &req.nick).await?;
    Ok((
        http::StatusCode::OK,
        Json(RmResponse {
            nick: req.nick,
            removed: removed.iter().map(|e| e.did().to_string()).collect(),
        }),
    )
        .into_response())
}

/// Remove every key called `nick`. A key resolved from an account
/// takes the whole account with it: every key resolved from that DID
/// goes, its pinned relayed key included, so the account can be added
/// afresh.
async fn remove_named<S: PeerStore>(store: &S, nick: &str) -> Result<Vec<PeerEntry>, RmError> {
    let storage = |e: PeerStoreError<S::Error>| RmError::Storage(e.to_string());
    let named = store.labelled(nick).await.map_err(storage)?;
    if named.is_empty() {
        return Err(RmError::NotFound(nick.to_string()));
    }
    let mut removed = Vec::new();
    for entry in named {
        // An earlier key's account may already have taken this one.
        if removed.contains(&entry) {
            continue;
        }
        match entry.account() {
            Some(account) => removed.extend(store.remove_resolved(account).await.map_err(storage)?),
            None => removed.push(store.remove(&entry.sign_id).await.map_err(storage)?),
        }
    }
    Ok(removed)
}

#[derive(Debug, thiserror::Error)]
pub enum RmError {
    #[error("unknown peer: {0}")]
    NotFound(String),
    #[error("peer book: {0}")]
    Storage(String),
}

impl IntoResponse for RmError {
    fn into_response(self) -> axum::response::Response {
        match self {
            RmError::NotFound(_) => (http::StatusCode::NOT_FOUND, self.to_string()).into_response(),
            RmError::Storage(_) => {
                (http::StatusCode::INTERNAL_SERVER_ERROR, self.to_string()).into_response()
            }
        }
    }
}

impl ApiRequest for RmRequest {
    type Response = RmResponse;
    fn build_request(self, base_url: &Url, client: &Client) -> RequestBuilder {
        client
            .post(base_url.join("/api/v0/peers/rm").unwrap())
            .json(&self)
    }
}

#[cfg(test)]
mod tests {
    use zim_crypto::PrivateKey;
    use zim_did::{KeyReach, WebDid};
    use zim_peer::{KeySource, SqlitePeerStore};

    use super::*;

    fn key(owner: &PrivateKey, label: &str, source: KeySource, reach: KeyReach) -> PeerEntry {
        PeerEntry {
            sign_id: owner.public(),
            kem_pk: owner.kem().public(),
            reach,
            source,
            trusted: false,
            label: label.to_string(),
        }
    }

    #[tokio::test]
    async fn removing_bob_drops_every_key_resolved_from_his_account() {
        let alice = SqlitePeerStore::in_memory().unwrap();
        let hub = PrivateKey::generate().public();
        let bob = KeySource::Resolved {
            did: WebDid::parse("did:web:hub.example.com:u:bob").unwrap(),
        };
        let browser = PrivateKey::generate();
        let laptop = PrivateKey::generate();
        let carol = PrivateKey::generate();

        // Alice's book: Bob's account (a relayed browser key and a
        // dialed laptop), and Carol, paired directly.
        let relay = KeyReach::Relay { peer: hub };
        for entry in [
            key(&browser, "bob", bob.clone(), relay),
            key(&laptop, "bob", bob.clone(), KeyReach::Peer),
            key(&carol, "carol", KeySource::Peer, KeyReach::Peer),
        ] {
            alice.upsert(entry).await.unwrap();
        }

        // `zim peers rm bob` takes both of his keys, pin included.
        let removed = remove_named(&alice, "bob").await.unwrap();
        assert_eq!(removed.len(), 2);
        assert!(!alice.knows(&browser.public()).await.unwrap());
        assert!(!alice.knows(&hub).await.unwrap());

        // Carol is untouched, and Bob is no longer a name in the book.
        assert!(alice.knows(&carol.public()).await.unwrap());
        assert!(matches!(
            remove_named(&alice, "bob").await,
            Err(RmError::NotFound(_))
        ));
    }
}
