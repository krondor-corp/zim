use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_crypto::{KemPublicKey, PublicKey, Signed};
use zim_did::{Did, KeyReach, ResolveError, WebDid};
use zim_peer::{refresh_account, KeySource, PeerEntry, PeerLookupError, PeerStore};

use crate::daemon::api::client::ApiRequest;
use crate::ServiceState;

/// How long `peers add` waits for a `did:key` peer to answer the ping
/// that carries its KEM key. A peer that does not answer is not added:
/// bring it online, or attach its key.
const KEM_FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AddRequest {
    pub nick: String,
    /// DID URL of the peer being added.
    pub did: String,
    /// Mark this peer trusted — auto-shared into the vaults you own.
    /// Defaults to `false` (shareable, but opt-in per vault).
    #[serde(default)]
    pub trusted: bool,
    /// The peer's signed X-Wing key, when it came with the peer (the
    /// `kem_key` its `/_status/identity` reports). Checked against
    /// `did` before it is stored. Without it the daemon pings the peer
    /// for it. Only a `did:key` has one to attach.
    #[serde(default)]
    pub kem_key: Option<Signed<KemPublicKey>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddResponse {
    pub nick: String,
    pub did: String,
}

pub async fn handler(
    State(state): State<ServiceState>,
    Json(req): Json<AddRequest>,
) -> Result<impl IntoResponse, AddError> {
    let did = Did::parse(&req.did).map_err(|e| AddError::BadDid(e.to_string()))?;
    match did.pubkey() {
        Some(sign_id) => add_key(&state, &req, sign_id).await?,
        None => add_account(&state, &req, did).await?,
    }
    Ok((
        http::StatusCode::OK,
        Json(AddResponse {
            nick: req.nick,
            did: req.did,
        }),
    )
        .into_response())
}

/// Pair with one key (`did:key`). Pairing is where its KEM key is
/// learned and checked — from the key attached to the request, else
/// from the peer's pong. Either way it must be signed by the identity
/// being added, and without it nothing is stored. The record is
/// written whole, as handed to us by the peer and dialed directly.
async fn add_key(
    state: &ServiceState,
    req: &AddRequest,
    sign_id: PublicKey,
) -> Result<(), AddError> {
    let held = state.peers().get(&sign_id).await.map_err(storage)?;
    if let Some(account) = held.as_ref().and_then(PeerEntry::account) {
        return Err(AddError::KeyOfAccount(req.did.clone(), account.to_string()));
    }
    nick_is_free(state, &req.nick, |entry| entry.sign_id == sign_id).await?;

    let kem_pk = match &req.kem_key {
        Some(key) => key
            .verify(&sign_id)
            .map_err(|e| AddError::BadKemKey(e.to_string()))?
            .clone(),
        None => {
            let ping = state.peer().coord().fetch_kem_key(sign_id);
            match tokio::time::timeout(KEM_FETCH_TIMEOUT, ping).await {
                Ok(Ok(kem_pk)) => kem_pk,
                Ok(Err(e)) => return Err(AddError::NoKemKey(req.did.clone(), e.to_string())),
                Err(_) => {
                    return Err(AddError::NoKemKey(
                        req.did.clone(),
                        "it did not answer".into(),
                    ))
                }
            }
        }
    };
    let entry = PeerEntry {
        sign_id,
        kem_pk,
        reach: KeyReach::Peer,
        source: KeySource::Peer,
        trusted: req.trusted,
        label: req.nick.clone(),
    };
    state.peers().upsert(entry).await.map_err(storage)
}

/// Add an account (`did:web`): resolved through its hub, here and now,
/// and stored as one record per key. Adding an account already in the
/// book is how its dialed keys are refreshed; its relayed key is
/// pinned, and a document naming a different one is refused with
/// nothing stored.
async fn add_account(state: &ServiceState, req: &AddRequest, did: Did) -> Result<(), AddError> {
    if req.kem_key.is_some() {
        return Err(AddError::BadKemKey(
            "a KEM key can only be attached to a did:key".into(),
        ));
    }
    let account = WebDid::try_from(did).map_err(|e| AddError::BadDid(e.to_string()))?;
    nick_is_free(state, &req.nick, |entry| entry.account() == Some(&account)).await?;

    refresh_account(
        state.peers(),
        state.resolver().as_ref(),
        &account,
        &req.nick,
        req.trusted,
    )
    .await
    .map(|_| ())
    .map_err(|e| match e {
        PeerLookupError::Resolve(e @ ResolveError::WebKeyChanged(_)) => {
            AddError::RelayKeyChanged(e.to_string())
        }
        e @ PeerLookupError::KeyOfAnotherAccount { .. } => AddError::RelayKeyChanged(e.to_string()),
        PeerLookupError::Store(e) => AddError::Storage(e.to_string()),
        e => AddError::Unresolved(account.to_string(), e.to_string()),
    })
}

/// A nick names one key or one account. Refuse to give `nick` to a
/// second one: `same` says which records it may already be on.
async fn nick_is_free(
    state: &ServiceState,
    nick: &str,
    same: impl Fn(&PeerEntry) -> bool,
) -> Result<(), AddError> {
    let named = state.peers().labelled(nick).await.map_err(storage)?;
    match named.iter().all(same) {
        true => Ok(()),
        false => Err(AddError::NickTaken(nick.to_string())),
    }
}

fn storage(e: impl std::fmt::Display) -> AddError {
    AddError::Storage(e.to_string())
}

#[derive(Debug, thiserror::Error)]
pub enum AddError {
    #[error("invalid DID: {0}")]
    BadDid(String),
    #[error("invalid KEM key: {0}")]
    BadKemKey(String),
    /// A key is stored with its KEM key or not at all.
    #[error(
        "could not get the KEM key of {0} from the peer: {1}. \
         Add it again while it is online, or attach its key with `--kem-key`"
    )]
    NoKemKey(String, String),
    /// An account is stored resolved or not at all.
    #[error("could not resolve {0}: {1}")]
    Unresolved(String, String),
    #[error("{0}")]
    RelayKeyChanged(String),
    #[error("`{0}` already names another peer: remove it first (`zim peers rm {0}`) or pick another nick")]
    NickTaken(String),
    #[error("{0} is already in the book as a key of {1}")]
    KeyOfAccount(String, String),
    #[error("peer book: {0}")]
    Storage(String),
}

impl IntoResponse for AddError {
    fn into_response(self) -> axum::response::Response {
        match self {
            AddError::BadDid(_) | AddError::BadKemKey(_) => {
                (http::StatusCode::BAD_REQUEST, self.to_string()).into_response()
            }
            AddError::NoKemKey(..) | AddError::Unresolved(..) => {
                (http::StatusCode::BAD_GATEWAY, self.to_string()).into_response()
            }
            AddError::RelayKeyChanged(_) | AddError::NickTaken(_) | AddError::KeyOfAccount(..) => {
                (http::StatusCode::CONFLICT, self.to_string()).into_response()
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
