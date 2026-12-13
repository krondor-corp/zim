//! `/api/v0/vaults/{vault_id}/...` — a vault's tips, head writes and
//! prunes, and its public-gateway grant.

pub mod heads;
pub mod mirror;
pub mod prune;
pub mod write_head;

use axum::routing::{get, post};
use axum::Router;

use crate::state::AppState;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/:vault_id/heads", get(heads::handler))
        .route("/:vault_id/head", post(write_head::handler))
        .route("/:vault_id/prune", post(prune::handler))
        .route(
            "/:vault_id/mirror",
            get(mirror::status::handler)
                .put(mirror::publish::handler)
                .delete(mirror::unpublish::handler),
        )
        .with_state(state)
}
