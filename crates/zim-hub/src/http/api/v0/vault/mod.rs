//! `/api/v0/vaults/{vault_id}/...` — per-vault ciphertext + log endpoints,
//! and the vault's public-gateway grant.

pub mod head;
pub mod log;
pub mod mirror;
pub mod write_head;

use axum::routing::{get, post};
use axum::Router;

use crate::state::AppState;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/:vault_id/head", get(head::handler))
        .route("/:vault_id/head", post(write_head::handler))
        .route("/:vault_id/log", get(log::handler))
        .route(
            "/:vault_id/mirror",
            get(mirror::status::handler)
                .put(mirror::publish::handler)
                .delete(mirror::unpublish::handler),
        )
        .with_state(state)
}
