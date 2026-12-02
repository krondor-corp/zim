//! `GET|PUT|DELETE /api/v0/vaults/{vault_id}/mirror` — whether the caller
//! publishes a vault through the public gateway (`/gw/{vault_id}/…`),
//! publish it, or stop.
//!
//! The body is a [`Share`](zim_core::fs::Share) sealed to the hub's own
//! key and kept off the manifest, so the hub can read but never author.
//!
//! Publishing also makes the hub *hold* the vault: it pulls it right away
//! from the caller's daemons (a daemon-only vault has never been pushed
//! here), then its periodic sweep keeps it current from the vault's
//! shareholders, and pushes from the publisher's devices are accepted
//! (see [`crate::accept`]).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use zim_api::hub::{PublicationResponse, PublishBody};
use zim_core::vault::VaultId;
use zim_did::Did;
use zim_peer::{Effect, VaultLog};

use crate::access::can_access_vault;
use crate::database::models::{PeerKind, UserPeer, VaultMirror};
use crate::http::auth::RequireUser;
use crate::state::AppState;

pub async fn status(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Path(vault_id): Path<VaultId>,
) -> Response {
    match VaultMirror::is_published_by(vault_id, user.id(), &state.db).await {
        Ok(published) => Json(PublicationResponse { published }).into_response(),
        Err(e) => {
            tracing::error!(%vault_id, "read mirror grant: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub async fn publish(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Path(vault_id): Path<VaultId>,
    Json(body): Json<PublishBody>,
) -> Response {
    let hub = Did::from_key(&state.peer.id());
    if body.share.identity() != &hub {
        return (StatusCode::BAD_REQUEST, "share is not sealed to this hub").into_response();
    }
    // A vault the hub already holds must be the caller's. One it doesn't
    // hold yet is checked when it's served: the grant counts only while
    // the user owns a shareholder key on the head.
    let held = state
        .peer
        .coord()
        .log()
        .exists(vault_id)
        .await
        .unwrap_or(false);
    if held && !can_access_vault(&state, &user, vault_id).await {
        return (StatusCode::NOT_FOUND, "vault not found").into_response();
    }
    if let Err(e) = VaultMirror::publish(vault_id, user.id(), &body.share, &state.db).await {
        tracing::error!(%vault_id, "record mirror grant: {e}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    pull_from_daemons(&state, user.id(), vault_id).await;
    StatusCode::NO_CONTENT.into_response()
}

pub async fn unpublish(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Path(vault_id): Path<VaultId>,
) -> Response {
    match VaultMirror::unpublish(vault_id, user.id(), &state.db).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, "vault not published").into_response(),
        Err(e) => {
            tracing::error!(%vault_id, "drop mirror grant: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Fetch the vault from each of the user's daemons now, rather than
/// waiting for the next sweep. Fire-and-forget: a daemon that's offline
/// is retried by the sweep once the vault is known.
async fn pull_from_daemons(state: &AppState, user_id: uuid::Uuid, vault_id: VaultId) {
    let devices = match UserPeer::list_for_user(user_id, &state.db).await {
        Ok(devices) => devices,
        Err(e) => {
            tracing::warn!(%vault_id, "list devices for mirror pull: {e}");
            return;
        }
    };
    for device in devices {
        if device.peer_kind() != Some(PeerKind::Daemon) {
            continue;
        }
        let Some(peer_id) = device.peer_pubkey() else {
            continue;
        };
        if let Err(e) = state
            .peer
            .coord()
            .submit(Effect::PullFromPeer { vault_id, peer_id })
            .await
        {
            tracing::warn!(%vault_id, peer = %peer_id.to_hex(), "enqueue mirror pull: {e}");
        }
    }
}
