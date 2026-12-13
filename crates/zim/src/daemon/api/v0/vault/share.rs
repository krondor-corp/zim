use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::fs::Member;
use zim_core::linked_data::Link;
use zim_crypto::PublicKey;
use zim_did::Did;

use crate::daemon::api::client::ApiRequest;
use crate::daemon::api::v0::vault::extractor::VaultHandle;
use crate::daemon::state::vault_lookup_response;
use crate::ServiceState;
use zim_peer::{keys_for, PeerLookupError, VaultLookupError};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShareRequest {
    #[serde(skip)]
    pub vault_id: zim_core::vault::VaultId,
    /// Who is granted access: an account (`did:web:hub.example.com:u:alice`),
    /// or the `did:key:z6Mk…` of a daemon already paired as a peer.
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
    let Recipients {
        members,
        hubs,
        relayed,
    } = recipients(&state, &identity).await?;
    for member in members {
        vault
            .add_member(member)
            .map_err(|e| ShareError::Share(e.to_string()))?;
    }
    // The hub a relayed key is reached through joins the vault's sync
    // list, so members push ciphertext to where that key will look for
    // it.
    for hub in hubs {
        vault.add_sync(hub);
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
    // A relayed key is not pushed to: it finds the vault by the invite
    // left in its inbox at the hub.
    super::invite::invite(&state, vault.id(), vault.label(), &relayed).await;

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

/// Who a share to `identity` is sealed to, and how each is told.
#[derive(Debug)]
struct Recipients {
    /// Every key the share is sealed to.
    members: Vec<Member>,
    /// The hubs relayed keys are reached through; they join the sync list.
    hubs: Vec<PublicKey>,
    /// The members reached through a hub, who get an inbox invite.
    relayed: Vec<Member>,
}

/// Who a share to `identity` is sealed to, and the hubs to deliver
/// through.
///
/// Both come from the peer book ([`zim_peer::keys_for`]): the local
/// store answers, and the hub is asked only for an account with
/// nothing stored yet — what it returns is stored, so the next share
/// is local.
///
/// - An account (`did:web`) is every key resolved from it, each with
///   the key agreement key it signed.
/// - A daemon (`did:key`) is shared with as a paired peer: the key
///   agreement key is the one `zim peers add` fetched and checked.
///   Nothing is fetched here, so an unpaired key is refused.
///
/// A dialed key is pushed to directly, as a member. A relayed key has
/// no endpoint: the hub it names joins the vault's sync list.
async fn recipients(state: &ServiceState, identity: &Did) -> Result<Recipients, ShareError> {
    let keys = keys_for(state.peers(), state.resolver().as_ref(), identity)
        .await
        .map_err(|e| match e {
            PeerLookupError::NotPaired(did) => ShareError::NotPaired(did),
            PeerLookupError::Store(e) => ShareError::Share(e.to_string()),
            e => ShareError::BadPeer(e.to_string()),
        })?;
    let mut recipients = Recipients {
        members: Vec::with_capacity(keys.len()),
        hubs: Vec::new(),
        relayed: Vec::new(),
    };
    for key in keys {
        let member = Member {
            sign_id: key.sign_id,
            kem_pk: key.kem_pk,
        };
        if let Some(hub) = key.reach.relay() {
            if !recipients.hubs.contains(&hub) {
                recipients.hubs.push(hub);
            }
            recipients.relayed.push(member.clone());
        }
        recipients.members.push(member);
    }
    Ok(recipients)
}

#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    #[error(transparent)]
    Vault(#[from] VaultLookupError),
    #[error("invalid peer: {0}")]
    BadPeer(String),
    /// A share is sealed to the peer's key agreement key, which a bare
    /// `did:key` does not carry: it comes from pairing.
    #[error(
        "{0} is not one of your peers: pair with this peer first \
         (`zim peers add <nick> {0}`), then share by its nick"
    )]
    NotPaired(String),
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
            ShareError::NotPaired(_) => {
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
