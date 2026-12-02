//! `DELETE /api/v0/vaults/{vault_id}/mirror` — stop publishing: drop the
//! caller's grant. The gateway stops serving once no grant remains.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use zim_core::vault::VaultId;

use crate::database::models::VaultMirror;
use crate::http::auth::RequireUser;
use crate::state::AppState;

pub async fn handler(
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
