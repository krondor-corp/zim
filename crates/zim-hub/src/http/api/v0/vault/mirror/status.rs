//! `GET /api/v0/vaults/{vault_id}/mirror` — whether the caller publishes
//! the vault.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use zim_api::hub::PublicationResponse;
use zim_core::vault::VaultId;

use crate::database::models::VaultMirror;
use crate::http::auth::RequireUser;
use crate::state::AppState;

pub async fn handler(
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
