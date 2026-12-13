//! `/api/v0/auth/*` — device-code OAuth flow for daemons.
//!
//! Two daemon-callable public endpoints. The browser-side approval
//! lives at `/auth/device` (see [`crate::http::auth::device`]).
//!
//! ```text
//!     daemon                                 browser           hub
//!       |   POST /api/v0/auth/device-code/start                  |
//!       |    { pubkey, label }                                   |
//!       | ----------------------------------------------------> |
//!       | <-------- { code, verification_url, expires_at } ---- |
//!       |                                                       |
//!       |   user opens verification_url:                        |
//!       |       GET /auth/device?code=…                         |
//!       |                                                       |
//!       |                          (signs in if needed)         |
//!       |                          verifies pubkey + label,     |
//!       |                          clicks Approve →             |
//!       |                          POST /auth/device/approve    |
//!       |                                                       |
//!       |   POST /api/v0/auth/device-code/poll                  |
//!       |    { code, signature, kem_key }                       |
//!       |    signature = sign(code_bytes || pubkey_bytes)       |
//!       | ----------------------------------------------------> |
//!       | <-- 200 {ok} / 202 pending / 410 gone / 401 bad sig -- |
//! ```
//!
//! Every poll carries the signature and the KEM key; the one that
//! arrives after approval enrolls. 200 from `poll` means the daemon's
//! `user_peers` row already exists (atomic with the poll). The daemon
//! authenticates every subsequent request by signing a short-lived
//! Ed25519 JWT with the same identity key — there's no long-lived
//! bearer token to leak or rotate.

mod poll;
mod start;

#[cfg(test)]
mod tests;

use axum::routing::post;
use axum::Router;

use crate::state::AppState;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/device-code/start", post(start::handler))
        .route("/device-code/poll", post(poll::handler))
        .with_state(state)
}
