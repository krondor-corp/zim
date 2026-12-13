pub mod account;
pub mod admin;
pub mod auth;
pub mod blob;
pub mod devices;
pub mod escrow;
pub mod me;
pub mod vault;

use axum::routing::get;
use axum::Router;

use crate::state::AppState;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/me", get(me::handler))
        // `/vaults/:id/…` = the per-vault mirror surface. There is no
        // account vault list: the hub cannot tell whose a vault is.
        // `/index` + `/inbox`: how a web key finds its vaults instead.
        .merge(account::router(state.clone()))
        .nest("/blob", blob::router(state.clone()))
        .nest("/vaults", vault::router(state.clone()))
        .nest("/escrow", escrow::router(state.clone()))
        .nest("/devices", devices::router(state.clone()))
        .nest("/admin", admin::router(state.clone()))
        .nest("/auth", auth::router(state))
}
