//! `POST /api/v0/vaults/{vault_id}/prune` — stop serving the caller
//! entries it found invalid.
//!
//! A prune is the caller's own verdict and is applied to the caller's
//! account only (see [`VaultPrune`]). The hub cannot check it: if one
//! account's prune hid a branch from everyone, any signed-in user who
//! knew a vault id could hide its valid head from every reader.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use zim_api::hub::vault::{PruneBody, MAX_PRUNE_LINKS};
use zim_core::vault::VaultId;

use crate::database::models::VaultPrune;
use crate::http::auth::RequireUser;
use crate::state::AppState;

pub async fn handler(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Path(vault_id): Path<VaultId>,
    Json(body): Json<PruneBody>,
) -> Response {
    if body.links.len() > MAX_PRUNE_LINKS {
        return (StatusCode::BAD_REQUEST, "too many links in one prune").into_response();
    }
    match VaultPrune::add(user.id(), vault_id, &body.links, &state.db).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => {
            tracing::error!(%vault_id, "record prune: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
