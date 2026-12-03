//! `GET /api/v0/vaults/{vault_id}/heads` — every tip the hub holds.
//!
//! The hub keeps each branch it is pushed and cannot judge any of
//! them, so there is no "the head" to serve: the caller gets the tips
//! and resolves the valid one itself (`zim_core::vault::resolved`).
//! Entries the caller's account pruned are left out.
//!
//! Open to any signed-in user who knows the vault id: the hub cannot
//! tell members from non-members, and what this returns is links to
//! ciphertext.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use zim_api::hub::vault::HeadsResponse;
use zim_core::vault::VaultId;
use zim_peer::VaultLog;

use crate::database::models::VaultPrune;
use crate::http::auth::RequireUser;
use crate::state::AppState;

pub async fn handler(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Path(vault_id): Path<VaultId>,
) -> Response {
    let hidden = match VaultPrune::for_user(user.id(), vault_id, &state.db).await {
        Ok(hidden) => hidden,
        Err(e) => {
            tracing::error!(%vault_id, "load prunes: {e}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    match state.peer.coord().log().tips(vault_id, &hidden).await {
        Ok(tips) if tips.is_empty() => (StatusCode::NOT_FOUND, "vault not found").into_response(),
        Ok(tips) => (StatusCode::OK, Json(HeadsResponse { tips })).into_response(),
        Err(e) => {
            tracing::error!(%vault_id, "log tips: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
