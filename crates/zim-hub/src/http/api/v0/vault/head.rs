//! `GET /api/v0/vaults/{vault_id}/head` — current canonical head + height.
//!
//! Open to any signed-in user who knows the vault id (see
//! [`crate::access`]): the hub cannot tell members from non-members,
//! and what this returns is a link to ciphertext. Reads from
//! `coord.log()` directly — the hub holds no share, so it cannot open
//! the vault.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use zim_core::vault::VaultId;
use zim_peer::VaultLog;
// Shared wire type — mirrored by `zim_api::hub::vault::HeadRequest`.
use zim_api::hub::vault::HeadResponse;

use crate::http::auth::RequireUser;
use crate::state::AppState;

pub async fn handler(
    State(state): State<AppState>,
    RequireUser(_user): RequireUser,
    Path(vault_id): Path<VaultId>,
) -> Response {
    let log = state.peer.coord().log();
    match log.head(vault_id, None).await {
        Ok(head) => (
            StatusCode::OK,
            Json(HeadResponse {
                link: head.link,
                height: head.height,
            }),
        )
            .into_response(),
        Err(e) => {
            tracing::warn!("vault {vault_id} head: {e}");
            (StatusCode::NOT_FOUND, "vault not found").into_response()
        }
    }
}
