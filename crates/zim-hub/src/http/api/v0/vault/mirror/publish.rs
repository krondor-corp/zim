//! `PUT /api/v0/vaults/{vault_id}/mirror` — publish the vault through the
//! gateway with a detached share sealed to the hub.
//!
//! Publishing is out of band of the sync protocol: the share goes in
//! no manifest and the hub joins no roster. It also makes the hub *hold*
//! the vault: it pulls it right away from the caller's daemons (a
//! daemon-only vault has never been pushed here), and pushes from the
//! publisher's devices are accepted (see [`crate::accept`]).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use zim_api::hub::PublishBody;
use zim_core::vault::VaultId;
use zim_peer::{Effect, VaultLog};

use crate::database::models::{PeerKind, UserPeer, VaultMirror};
use crate::http::api::body::ApiJson;
use crate::http::auth::RequireUser;
use crate::http::gateway::open_grant;
use crate::state::AppState;

pub async fn handler(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Path(vault_id): Path<VaultId>,
    ApiJson(body): ApiJson<PublishBody>,
) -> Response {
    // A vault the hub already holds is checked now: the share must
    // resolve a head for the hub, and the caller must be a member in
    // the roster it decrypts. One the hub doesn't hold yet is checked the
    // same way when it's served.
    let held = state
        .peer
        .coord()
        .log()
        .exists(vault_id)
        .await
        .unwrap_or(false);
    let grant = VaultMirror {
        user_id: user.id(),
        share: body.share,
        anchor: None,
    };
    if held && open_grant(&state, vault_id, &grant).await.is_none() {
        return (
            StatusCode::BAD_REQUEST,
            "share does not open this vault for the hub, or you are not a member of it",
        )
            .into_response();
    }
    if let Err(e) = VaultMirror::publish(vault_id, user.id(), &grant.share, &state.db).await {
        tracing::error!(%vault_id, "record mirror grant: {e}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    pull_from_daemons(&state, user.id(), vault_id).await;
    StatusCode::NO_CONTENT.into_response()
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
