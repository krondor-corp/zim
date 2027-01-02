//! Multi-user login gate. Login providers (Google OAuth; with the
//! `dev-login` feature, the [`dev`] trust-mode form) are enabled via
//! `ZIM_HUB_AUTH`, can run side by side, and all mint sessions through
//! [`session`]. [`login`] is the server-rendered sign-in page; the
//! wasm app is only served to users who already have a session.
//! [`device`] approves a daemon's `zim hub login` the same way.
//!
//! Extractors layered by access level:
//!
//! - [`OptionalUser`] — never rejects. Reads the session cookie if
//!   present and looks up the matching DB row.
//! - [`RequireUser`] — handler runs only for authorized (or admin)
//!   users. Anonymous → redirect to login (401 for non-HTML).
//!   Authenticated-but-pending → redirect to `/auth/pending`.
//! - [`RequireBootstrap`] — [`RequireUser`] that also takes a
//!   [`bootstrap`] token. Only on the routes that set up a web key.
//! - [`RequireAdmin`] — `is_admin` only. Anonymous → login,
//!   non-admin signed-in → 403.
//!
//! Only [`RequireBootstrap`] accepts a bootstrap token; every other
//! extractor treats one as no credential at all (401).
//!
//! That rule lives in the extractors alone, so a handler must never read
//! `Authorization` (or the session cookie) itself: it takes one of the
//! extractors above, and a new route is covered by the one it picks.
//!
//! Session cookies are HS256 JWTs. Email is the load-bearing claim;
//! the user row is looked up fresh on every gated request so role
//! changes take effect immediately.

pub mod bootstrap;
#[cfg(feature = "dev-login")]
pub mod dev;
pub mod device;
#[cfg(test)]
mod gate_tests;
pub mod google;
pub mod login;
// Both ends of the JWT format (mint + verify) live in `zim_api::hub::jwt`
// so they can't drift; re-exported here to keep the old import path.
pub use zim_api::hub::jwt;
pub mod logout;
pub mod mobile;
pub mod return_to;
pub mod session;

use askama::Template;
use axum::async_trait;
use axum::extract::{FromRequestParts, OriginalUri};
use axum::http::request::Parts;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::Router;
use jsonwebtoken::{decode, DecodingKey, Validation};
use serde::{Deserialize, Serialize};

use crate::config::{AuthConfig, AuthProvider};
use crate::database::models::{User, UserPeer};
use crate::state::AppState;

/// The sign-in page ([`login`]). Use [`return_to::login_url`] to come
/// back to the current page afterwards.
pub const LOGIN_PATH: &str = "/auth/login";
pub const PENDING_PATH: &str = "/auth/pending";
/// Where to send an authenticated-but-not-onboarded HTML client: the SPA
/// root, which shows the web-key gate.
pub const ONBOARDING_PATH: &str = "/";

pub fn router(state: AppState) -> Router<AppState> {
    let mut r = Router::new()
        .route("/login", get(login::handler))
        .route("/logout", post(logout::handler))
        .route("/pending", get(pending_page))
        .route("/device", get(device::page))
        .route("/device/approve", post(device::approve))
        .route("/mobile/complete", get(mobile::complete));
    // Each enabled provider mounts its own routes; disabled ones 404.
    for provider in &state.auth.providers {
        r = match provider {
            AuthProvider::Google(_) => r.nest("/google", google::router()),
            #[cfg(feature = "dev-login")]
            AuthProvider::DevTrust => r.nest("/dev", dev::router()),
        };
    }
    r.with_state(state)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub email: String,
    pub name: String,
    pub iat: usize,
    pub exp: usize,
}

pub struct OptionalUser(pub Option<User>);

#[async_trait]
impl FromRequestParts<AppState> for OptionalUser {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(OptionalUser(resolve_user(parts, state).await))
    }
}

pub struct RequireUser(pub User);

#[async_trait]
impl FromRequestParts<AppState> for RequireUser {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = resolve_user(parts, state).await;
        authorized(user)
            .map(RequireUser)
            .map_err(|r| r.response(parts))
    }
}

/// [`RequireUser`], plus a [`bootstrap`] token: what a web app without a
/// web key yet may call to create, recover and enroll one. Use it on
/// those routes only.
pub struct RequireBootstrap(pub User);

#[async_trait]
impl FromRequestParts<AppState> for RequireBootstrap {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = resolve(parts, state, Bootstrap::Accepted).await;
        authorized(user)
            .map(RequireBootstrap)
            .map_err(|r| r.response(parts))
    }
}

/// The gate [`RequireUser`] and [`RequireBootstrap`] share: signed in,
/// and authorized (or admin).
fn authorized(user: Option<User>) -> Result<User, Refusal> {
    let user = user.ok_or(Refusal::Anonymous)?;
    if !user.can_use_app() {
        return Err(Refusal::Pending);
    }
    Ok(user)
}

/// Why [`authorized`] turned a request away.
enum Refusal {
    Anonymous,
    Pending,
}

impl Refusal {
    fn response(self, parts: &Parts) -> Response {
        match self {
            Refusal::Anonymous => unauthorized(parts),
            Refusal::Pending if wants_html(parts) => Redirect::to(PENDING_PATH).into_response(),
            Refusal::Pending => StatusCode::FORBIDDEN.into_response(),
        }
    }
}

/// Authenticated, authorized, AND has at least one device
/// registered. Used by every "real" workspace page so a fresh user
/// can't bypass the onboarding flow by typing a URL.
///
/// Pre-onboarding users (zero devices) get redirected to
/// [`ONBOARDING_PATH`] for HTML clients, 403 for JSON clients.
///
/// Routes the user needs in order to *finish* onboarding (the
/// `/app/devices` page, the onboarding page itself) use the plain
/// [`RequireUser`] instead so they don't loop.
pub struct RequireOnboardedUser(pub User);

#[async_trait]
impl FromRequestParts<AppState> for RequireOnboardedUser {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = authorized(resolve_user(parts, state).await).map_err(|r| r.response(parts))?;
        // Web-key gate — applies to EVERYONE, admins included. You can't
        // use the workspace (create/open vaults needs a browser key) until
        // you've minted one, so a keyless user is bounced to onboarding.
        //
        // Admins are NOT locked out of the panel by this: `/_admin` routes
        // gate on `RequireAdmin` (a separate extractor that never checks
        // for a web key), so the first admin can still manage users before
        // setting up their own browser key.
        match UserPeer::user_has_web_key(user.id(), &state.db).await {
            Ok(true) => {}
            Ok(false) => {
                return Err(if wants_html(parts) {
                    Redirect::to(ONBOARDING_PATH).into_response()
                } else {
                    StatusCode::FORBIDDEN.into_response()
                });
            }
            Err(e) => {
                tracing::error!("web-key lookup failed: {e}");
                return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
            }
        }
        Ok(RequireOnboardedUser(user))
    }
}

pub struct RequireAdmin(pub User);

#[async_trait]
impl FromRequestParts<AppState> for RequireAdmin {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let Some(user) = resolve_user(parts, state).await else {
            return Err(unauthorized(parts));
        };
        if !user.is_admin() {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        Ok(RequireAdmin(user))
    }
}

/// Whether the route takes a [`bootstrap`] token.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bootstrap {
    Accepted,
    Refused,
}

/// The requesting user, for every extractor but [`RequireBootstrap`]:
/// a bootstrap token counts as no credential.
async fn resolve_user(parts: &Parts, state: &AppState) -> Option<User> {
    resolve(parts, state, Bootstrap::Refused).await
}

/// Resolve the requesting user from a bearer token
/// (`Authorization: Bearer <jwt>`) or the HS256 session cookie
/// (browsers). A bearer is either an Ed25519 self-signed web-key JWT
/// (daemons, web keys) or, where `bootstrap` allows, a [`bootstrap`]
/// token — told apart by header. Bearer wins when both are present —
/// daemons hitting the API shouldn't accidentally pick up a stale
/// cookie.
async fn resolve(parts: &Parts, state: &AppState, bootstrap: Bootstrap) -> Option<User> {
    if let Some(token) = bearer_token(parts) {
        if !bootstrap::is_bootstrap(&token) {
            return resolve_user_by_jwt(&token, state).await;
        }
        if bootstrap == Bootstrap::Refused {
            tracing::debug!("bootstrap token refused outside the bootstrap routes");
            return None;
        }
        return resolve_user_by_bootstrap(&token, state).await;
    }
    let claims = extract_claims(parts, &state.auth)?;
    match User::find_by_email(&claims.email, &state.db).await {
        Ok(u) => {
            if u.is_none() {
                tracing::warn!(
                    email = %claims.email,
                    "session valid but user row missing"
                );
            }
            u
        }
        Err(e) => {
            tracing::error!(email = %claims.email, "user lookup failed: {e}");
            None
        }
    }
}

/// Verify a self-signed Ed25519 JWT against the `user_peers` table.
///
/// Two kid formats are supported:
///
/// - **64-char hex pubkey** (daemon-enrolled): extract pubkey from
///   `kid`, verify signature, look up peer by pubkey.
/// - **JWK thumbprint** (browser-enrolled): look up peer by
///   thumbprint, then verify signature with the stored pubkey.
///
/// In both cases the signature is verified before the peer is trusted.
async fn resolve_user_by_jwt(token: &str, state: &AppState) -> Option<User> {
    let kid = match jwt::peek_kid(token) {
        Ok(k) => k,
        Err(e) => {
            tracing::debug!("jwt peek_kid: {e}");
            return None;
        }
    };

    let peer = match kid {
        jwt::Kid::Pubkey(pk) => {
            // Daemon path: kid IS the pubkey, verify then look up.
            if let Err(e) = jwt::verify(token, &state.auth.host_name) {
                tracing::debug!("jwt verify (pubkey path): {e}");
                return None;
            }
            match UserPeer::find_by_pubkey(&pk, &state.db).await {
                Ok(Some(p)) => p,
                Ok(None) => {
                    tracing::debug!(pubkey = %pk.to_hex(), "jwt signed by unenrolled pubkey");
                    return None;
                }
                Err(e) => {
                    tracing::error!("user_peers lookup by pubkey: {e}");
                    return None;
                }
            }
        }
        jwt::Kid::Thumbprint(ref t) => {
            // Browser path: look up by thumbprint first, then verify.
            let peer = match UserPeer::find_by_thumbprint(t, &state.db).await {
                Ok(Some(p)) => p,
                Ok(None) => {
                    tracing::debug!(thumbprint = %t, "jwt kid not a registered thumbprint");
                    return None;
                }
                Err(e) => {
                    tracing::error!("user_peers lookup by thumbprint: {e}");
                    return None;
                }
            };
            let pk = peer.peer_pubkey();
            if let Err(e) = jwt::verify_with_pubkey(token, &state.auth.host_name, &pk) {
                tracing::debug!("jwt verify (thumbprint path): {e}");
                return None;
            }
            peer
        }
    };

    User::find_by_id(peer.user_id(), &state.db)
        .await
        .ok()
        .flatten()
}

/// Verify a [`bootstrap`] token and look up the user it names.
async fn resolve_user_by_bootstrap(token: &str, state: &AppState) -> Option<User> {
    let claims = match bootstrap::verify_bootstrap(&state.auth, token) {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!("bootstrap token: {e}");
            return None;
        }
    };
    match User::find_by_id(claims.sub, &state.db).await {
        Ok(u) => u,
        Err(e) => {
            tracing::error!(user = %claims.sub, "user lookup failed: {e}");
            None
        }
    }
}

fn bearer_token(parts: &Parts) -> Option<String> {
    let auth = parts
        .headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    let token = auth.strip_prefix("Bearer ")?.trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

fn unauthorized(parts: &Parts) -> Response {
    if wants_html(parts) {
        // Nested routers see a prefix-stripped `uri`; `OriginalUri` has
        // the path the browser actually asked for.
        let here = parts
            .extensions
            .get::<OriginalUri>()
            .map(|OriginalUri(u)| u)
            .unwrap_or(&parts.uri);
        let path = here.path_and_query().map(|p| p.as_str()).unwrap_or("/");
        Redirect::to(&return_to::login_url(path)).into_response()
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

fn wants_html(parts: &Parts) -> bool {
    parts
        .headers
        .get(axum::http::header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.contains("text/html"))
}

/// Value of cookie `name` from the request's `Cookie` header.
pub(crate) fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(axum::http::header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| k.trim() == name)
        .map(|(_, v)| v.trim().to_string())
}

fn extract_claims(parts: &Parts, auth: &AuthConfig) -> Option<Claims> {
    let token = cookie(&parts.headers, &auth.session_cookie())?;
    let secret = &auth.service_secret;
    if secret.is_empty() {
        return None;
    }
    let decoded = decode::<Claims>(
        &token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &Validation::new(jsonwebtoken::Algorithm::HS256),
    )
    .ok()?;
    Some(decoded.claims)
}

/// `templates/auth/pending.html`: signed in, not yet authorized.
#[derive(Template)]
#[template(path = "auth/pending.html")]
struct PendingPage<'a> {
    heading: &'static str,
    email: &'a str,
}

async fn pending_page(OptionalUser(user): OptionalUser) -> Response {
    let email = user.as_ref().map(|u| u.email()).unwrap_or("you");
    PendingPage {
        heading: "Access pending",
        email,
    }
    .into_response()
}
