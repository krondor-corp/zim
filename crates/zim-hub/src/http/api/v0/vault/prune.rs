//! `POST /api/v0/vaults/{vault_id}/prune` — drop log entries a member
//! found invalid.
//!
//! The hub keeps every branch it is pushed and cannot judge any of
//! them. A web key that validates a vault's tips tells the hub which
//! entries it could not validate, and the hub removes them from the
//! vault's log, for everyone.
//!
//! The hub cannot check the claim, so any signed-in account that knows
//! the vault id can prune a valid head. That heals itself: a member
//! daemon announces its head again on its next reconcile sweep, and
//! the hub pulls the missing entries back. Only log entries go. Blobs
//! stay, because a pruned branch may share them with a valid one;
//! reclaiming them belongs with a storage-quota design.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use zim_api::hub::vault::{PruneBody, MAX_PRUNE_LINKS};
use zim_core::vault::VaultId;
use zim_peer::VaultLog;

use crate::http::api::body::ApiJson;
use crate::http::auth::RequireUser;
use crate::state::AppState;

pub async fn handler(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Path(vault_id): Path<VaultId>,
    ApiJson(body): ApiJson<PruneBody>,
) -> Response {
    if body.links.len() > MAX_PRUNE_LINKS {
        return (StatusCode::BAD_REQUEST, "too many links in one prune").into_response();
    }
    match state.peer.coord().log().prune(vault_id, &body.links).await {
        Ok(()) => {
            tracing::info!(
                %vault_id,
                user = %user.id(),
                entries = body.links.len(),
                "vault log pruned"
            );
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => {
            tracing::error!(%vault_id, "prune: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
