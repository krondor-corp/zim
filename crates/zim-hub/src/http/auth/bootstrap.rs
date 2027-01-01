//! Bootstrap tokens: a short-lived bearer for a web app that has no web
//! key yet.
//!
//! A web app on another origin can't send the hub's `SameSite=Lax`
//! session cookie, and before it holds a web key it can't sign a web-key
//! JWT either. The bootstrap token bridges that gap: an HS256 JWT signed
//! with the session secret, scoped to `bootstrap`, bound to this hub
//! (`aud`), and good for [`TTL_SECS`].
//!
//! It opens exactly the routes that set up a key — `GET /api/v0/me`,
//! escrow list/get/put and the enroll challenge + self-enroll — via
//! [`super::RequireBootstrap`]. Every other extractor refuses it, so a
//! bootstrap token sets up a key and does nothing more.
//!
//! On the wire it is `Authorization: Bearer <token>`, told apart from a
//! web-key JWT by its header ([`is_bootstrap`]): `alg: HS256` and no
//! `kid`. A web-key JWT is EdDSA and always carries a `kid`.

use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{decode, decode_header, encode, Algorithm, DecodingKey, EncodingKey, Header};
use jsonwebtoken::{TokenData, Validation};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::AuthConfig;
use crate::database::models::User;

/// The only `scope` a bootstrap token carries.
pub const SCOPE: &str = "bootstrap";
/// How long a bootstrap token lives: long enough to create (or recover)
/// a web key and enroll it.
pub const TTL_SECS: i64 = 600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapClaims {
    /// The user's id.
    pub sub: Uuid,
    pub email: String,
    /// The hub's `host_name`: a token for one hub is no good at another.
    pub aud: String,
    /// Always [`SCOPE`].
    pub scope: String,
    pub iat: i64,
    pub exp: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum BootstrapError {
    #[error("the hub has no service secret")]
    NoSecret,
    #[error("token scope `{0}` is not `{SCOPE}`")]
    Scope(String),
    #[error(transparent)]
    Jwt(#[from] jsonwebtoken::errors::Error),
}

/// Sign a bootstrap token for `user`. Returns the token and when it
/// expires.
pub fn mint_bootstrap(
    auth: &AuthConfig,
    user: &User,
) -> Result<(String, DateTime<Utc>), BootstrapError> {
    mint_at(auth, user, Utc::now())
}

/// [`mint_bootstrap`] as of `now`; tests mint already-expired tokens.
fn mint_at(
    auth: &AuthConfig,
    user: &User,
    now: DateTime<Utc>,
) -> Result<(String, DateTime<Utc>), BootstrapError> {
    if auth.service_secret.is_empty() {
        return Err(BootstrapError::NoSecret);
    }
    let exp = now + Duration::seconds(TTL_SECS);
    let claims = BootstrapClaims {
        sub: user.id(),
        email: user.email().to_string(),
        aud: auth.host_name.clone(),
        scope: SCOPE.to_string(),
        iat: now.timestamp(),
        exp: exp.timestamp(),
    };
    let token = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(auth.service_secret.as_bytes()),
    )?;
    Ok((token, exp))
}

/// Check a bootstrap token's signature, audience, expiry and scope.
pub fn verify_bootstrap(auth: &AuthConfig, token: &str) -> Result<BootstrapClaims, BootstrapError> {
    if auth.service_secret.is_empty() {
        return Err(BootstrapError::NoSecret);
    }
    let mut validation = Validation::new(Algorithm::HS256);
    validation.set_audience(&[&auth.host_name]);
    validation.set_required_spec_claims(&["exp", "aud", "sub"]);
    validation.leeway = 0;
    let TokenData { claims, .. } = decode::<BootstrapClaims>(
        token,
        &DecodingKey::from_secret(auth.service_secret.as_bytes()),
        &validation,
    )?;
    if claims.scope != SCOPE {
        return Err(BootstrapError::Scope(claims.scope));
    }
    Ok(claims)
}

/// Whether a bearer token is shaped like a bootstrap token (HS256, no
/// `kid`) rather than a web-key JWT. Shape only: nothing is verified.
pub fn is_bootstrap(token: &str) -> bool {
    decode_header(token).is_ok_and(|h| h.alg == Algorithm::HS256 && h.kid.is_none())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_fixtures::{auth_config, user};
    use crate::Database;

    /// A bootstrap token for `user` that expired a while ago.
    pub(crate) fn expired(auth: &AuthConfig, user: &User) -> String {
        let long_ago = Utc::now() - Duration::seconds(2 * TTL_SECS);
        mint_at(auth, user, long_ago).unwrap().0
    }

    #[tokio::test]
    async fn alices_bootstrap_token_names_her_and_this_hub_for_ten_minutes() {
        let db = Database::in_memory().await;
        let alice = user(&db, "alice").await;
        let hub = auth_config(&[]);

        let (token, expires_at) = mint_bootstrap(&hub, &alice).unwrap();

        assert!(is_bootstrap(&token));
        let claims = verify_bootstrap(&hub, &token).unwrap();
        assert_eq!(claims.sub, alice.id());
        assert_eq!(claims.email, "alice@example.com");
        assert_eq!(claims.aud, hub.host_name);
        assert_eq!(claims.scope, SCOPE);
        assert_eq!(claims.exp - claims.iat, TTL_SECS);
        assert_eq!(claims.exp, expires_at.timestamp());
    }

    #[tokio::test]
    async fn an_expired_token_is_refused() {
        let db = Database::in_memory().await;
        let alice = user(&db, "alice").await;
        let hub = auth_config(&[]);

        let stale = expired(&hub, &alice);

        assert!(verify_bootstrap(&hub, &stale).is_err());
    }

    #[tokio::test]
    async fn a_token_for_another_hub_is_refused() {
        let db = Database::in_memory().await;
        let alice = user(&db, "alice").await;
        // Same secret, different host: the `aud` doesn't match.
        let mut other = auth_config(&[]);
        other.host_name = "https://other.example".into();

        let (theirs, _) = mint_bootstrap(&other, &alice).unwrap();

        assert!(verify_bootstrap(&auth_config(&[]), &theirs).is_err());
    }

    #[tokio::test]
    async fn a_token_signed_with_another_secret_is_refused() {
        let db = Database::in_memory().await;
        let alice = user(&db, "alice").await;
        // Mallory signs a token for Alice with a secret of her own.
        let mut mallory = auth_config(&[]);
        mallory.service_secret = "mallory-secret".into();

        let (forged, _) = mint_bootstrap(&mallory, &alice).unwrap();

        assert!(verify_bootstrap(&auth_config(&[]), &forged).is_err());
    }

    #[test]
    fn a_session_cookie_is_not_a_bootstrap_token() {
        // Same secret and algorithm, but no `aud` or `scope`.
        let hub = auth_config(&[]);
        let session = encode(
            &Header::default(),
            &serde_json::json!({
                "sub": "alice-sub",
                "email": "alice@example.com",
                "name": "alice",
                "iat": Utc::now().timestamp(),
                "exp": Utc::now().timestamp() + 60,
            }),
            &EncodingKey::from_secret(hub.service_secret.as_bytes()),
        )
        .unwrap();

        assert!(verify_bootstrap(&hub, &session).is_err());
    }
}
