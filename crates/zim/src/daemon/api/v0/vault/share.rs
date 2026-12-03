use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::fs::Member;
use zim_core::linked_data::Link;
use zim_crypto::PublicKey;
use zim_did::Did;
use zim_peer::PeerStore;

use crate::daemon::api::client::ApiRequest;
use crate::daemon::api::v0::vault::extractor::VaultHandle;
use crate::daemon::state::vault_lookup_response;
use crate::ServiceState;
use zim_peer::VaultLookupError;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShareRequest {
    #[serde(skip)]
    pub vault_id: zim_core::vault::VaultId,
    /// Who is granted access: an account (`did:web:hub.example.com:u:alice`),
    /// or the `did:key:z6Mk…` of a daemon already paired as a contact.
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
    let (members, host) = members_for(&state, &identity).await?;
    // Members reached through a hub: any of them may be a web key,
    // which finds the vault by invite, not by push.
    let hosted = if host.is_some() {
        members.clone()
    } else {
        Vec::new()
    };
    for member in members {
        vault
            .add_member(member)
            .map_err(|e| ShareError::Share(e.to_string()))?;
    }
    // The hub hosting an account joins the vault's sync list, so members
    // push ciphertext to where the account's devices will look for it.
    if let Some(host) = host {
        vault.add_sync(host);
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
    super::invite::invite(&state, vault.id(), vault.label(), &hosted).await;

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

/// Who a share to `identity` is sealed to, and the hub hosting them.
///
/// - An account (`did:web`) resolves to every device its document
///   lists, each with the key agreement key that device signed.
/// - A daemon (`did:key`) is shared with as a paired contact: the key
///   agreement key is the one `zim peers add` fetched and checked.
///   Nothing is fetched here, so an unpaired key is refused.
async fn members_for(
    state: &ServiceState,
    identity: &Did,
) -> Result<(Vec<Member>, Option<PublicKey>), ShareError> {
    let Some(sign_id) = identity.pubkey() else {
        let account = zim_did::resolve_members(identity, state.resolver().as_ref())
            .await
            .map_err(|e| ShareError::BadPeer(e.to_string()))?;
        let members = account
            .members
            .into_iter()
            .map(|device| Member {
                sign_id: device.sign_id,
                kem_pk: device.kem_pk,
            })
            .collect();
        return Ok((members, Some(account.host)));
    };

    let contacts = state
        .peers()
        .list()
        .await
        .map_err(|e| ShareError::Share(e.to_string()))?;
    let contact = contacts
        .into_iter()
        .find(|entry| entry.identity.pubkey() == Some(sign_id))
        .ok_or_else(|| ShareError::NotPaired(identity.to_string()))?;
    let kem_pk = contact.kem_pk.ok_or(ShareError::NoKemKey(contact.nick))?;
    Ok((vec![Member { sign_id, kem_pk }], None))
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
    /// Paired while the peer was unreachable, so its key was never
    /// fetched.
    #[error(
        "no key agreement key stored for peer `{0}`: it was unreachable when it was added. \
         Run `zim peers add` for it again while it is online (or with `--kem-key`)"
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
            ShareError::NotPaired(_) | ShareError::NoKemKey(_) => {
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
