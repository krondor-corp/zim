//! The bootstrap token, end to end: through the hub's real router it
//! sets up a web key, and at each extractor it opens only
//! [`RequireBootstrap`], while cookies and web-key JWTs pass as before.
//!
//! Routes are covered by the extractor they use, so the extractors are
//! what is tested here; no handler reads `Authorization` itself.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use tower::ServiceExt;
use zim_api::hub::{DeviceKind, EnrollChallenge, Kdf, Me, PutEscrowBody, SelfEnrollBody};
use zim_crypto::PrivateKey;

use super::bootstrap::{self, mint_bootstrap};
use super::{
    jwt, session, OptionalUser, RequireAdmin, RequireBootstrap, RequireOnboardedUser, RequireUser,
};
use crate::database::models::User;
use crate::http::build_router;
use crate::test_fixtures::{admin, app_state, auth_config, daemon_key, enroll_web_key};
use crate::{AppState, Database};

/// The routes a bootstrap token opens, as the router spells them.
const BOOTSTRAP_ROUTES: &[(Method, &str)] = &[
    (Method::GET, "/api/v0/me"),
    (Method::GET, "/api/v0/escrow/list"),
    (Method::GET, "/api/v0/escrow"),
    (Method::PUT, "/api/v0/escrow"),
    (Method::GET, "/api/v0/devices/enroll-challenge"),
    (Method::POST, "/api/v0/devices/self"),
];

/// How a request says who it is.
enum Credential {
    Bearer(String),
    Cookie(String),
}

struct Hub {
    app: Router,
    state: AppState,
}

impl Hub {
    /// The hub's real router.
    async fn new() -> Self {
        let state = app_state(&Database::in_memory().await).await;
        Self {
            app: build_router(state.clone()),
            state,
        }
    }

    /// One route per extractor, each answering with the email it saw.
    async fn gates() -> Self {
        let state = app_state(&Database::in_memory().await).await;
        let app = Router::new()
            .route(
                "/user",
                get(|RequireUser(u): RequireUser| async move { u.email().to_string() }),
            )
            .route(
                "/admin",
                get(|RequireAdmin(u): RequireAdmin| async move { u.email().to_string() }),
            )
            .route(
                "/onboarded",
                get(|RequireOnboardedUser(u): RequireOnboardedUser| async move {
                    u.email().to_string()
                }),
            )
            .route(
                "/bootstrap",
                get(|RequireBootstrap(u): RequireBootstrap| async move { u.email().to_string() }),
            )
            .route(
                "/optional",
                get(|OptionalUser(u): OptionalUser| async move {
                    u.map_or("anonymous".to_string(), |u| u.email().to_string())
                }),
            )
            .with_state(state.clone());
        Self { app, state }
    }

    /// Status and body text of `GET uri` as `who`.
    async fn get(&self, uri: &str, who: &Credential) -> (StatusCode, String) {
        let res = self.call(Method::GET, uri, who, None).await;
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    async fn call(
        &self,
        method: Method,
        uri: &str,
        who: &Credential,
        body: Option<serde_json::Value>,
    ) -> Response {
        let mut req = Request::builder().method(method).uri(uri);
        req = match who {
            Credential::Bearer(token) => {
                req.header(header::AUTHORIZATION, format!("Bearer {token}"))
            }
            Credential::Cookie(cookie) => req.header(header::COOKIE, cookie),
        };
        let req = match body {
            Some(json) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json.to_string())),
            None => req.body(Body::empty()),
        };
        self.app.clone().oneshot(req.unwrap()).await.unwrap()
    }

    async fn status(&self, method: Method, uri: &str, who: &Credential) -> StatusCode {
        self.call(method, uri, who, None).await.status()
    }

    fn bootstrap_for(&self, user: &User) -> Credential {
        Credential::Bearer(mint_bootstrap(&self.state.auth, user).unwrap().0)
    }

    fn cookie_for(&self, user: &User) -> Credential {
        let set_cookie = session::session_cookie(&self.state.auth, user).unwrap();
        let pair = set_cookie.split(';').next().unwrap().to_string();
        Credential::Cookie(pair)
    }

    fn web_key_jwt(&self, key: &PrivateKey) -> Credential {
        Credential::Bearer(jwt::mint(key, &self.state.auth.host_name))
    }
}

async fn json<T: serde::de::DeserializeOwned>(res: Response) -> T {
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

// ── The bootstrap routes ──────────────────────────────────────────

#[tokio::test]
async fn alice_sets_up_her_web_key_with_only_a_bootstrap_token() {
    let hub = Hub::new().await;
    let alice = admin(&hub.state.db, "alice").await;
    let token = hub.bootstrap_for(&alice);

    // Her web app on another origin has no cookie and no key — just the
    // bootstrap token. First: who is she?
    let res = hub.call(Method::GET, "/api/v0/me", &token, None).await;
    assert_eq!(res.status(), StatusCode::OK);
    let me: Me = json(res).await;
    assert_eq!(me.email, "alice@example.com");
    assert!(!me.has_web_key);

    // Nothing escrowed yet.
    let res = hub
        .call(Method::GET, "/api/v0/escrow/list", &token, None)
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    // She mints a web key in the browser and escrows it under her passphrase.
    let web_key = PrivateKey::generate();
    let did = format!("{}:u:{}#web", hub.state.did, alice.id());
    let escrow = PutEscrowBody {
        did: did.parse().unwrap(),
        salt: vec![1; 16],
        kdf: Kdf::Argon2idChaCha20Poly1305,
        wrapped_secret: vec![2; 48],
    };
    let res = hub
        .call(
            Method::PUT,
            "/api/v0/escrow",
            &token,
            Some(serde_json::to_value(&escrow).unwrap()),
        )
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);

    // ...and can read it back, as a recovering browser would.
    let query: String = url::form_urlencoded::byte_serialize(did.as_bytes()).collect();
    let res = hub
        .call(
            Method::GET,
            &format!("/api/v0/escrow?did={query}"),
            &token,
            None,
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    // Then she enrolls it: challenge, sign, self-enroll.
    let res = hub
        .call(
            Method::GET,
            "/api/v0/devices/enroll-challenge",
            &token,
            None,
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let challenge: EnrollChallenge = json(res).await;
    let mut payload = hex::decode(&challenge.challenge).unwrap();
    payload.extend_from_slice(&web_key.public().to_bytes());
    let enroll = SelfEnrollBody {
        pubkey: web_key.public(),
        label: String::new(),
        kind: DeviceKind::Web,
        challenge: challenge.challenge,
        signature: web_key.sign(&payload),
        kem_key: web_key.signed_kem_key(),
    };
    let res = hub
        .call(
            Method::POST,
            "/api/v0/devices/self",
            &token,
            Some(serde_json::to_value(&enroll).unwrap()),
        )
        .await;
    assert_eq!(res.status(), StatusCode::CREATED);

    // From here on her web key speaks for her.
    let res = hub.call(Method::GET, "/api/v0/me", &token, None).await;
    let me: Me = json(res).await;
    assert!(me.has_web_key);
}

#[tokio::test]
async fn alices_bootstrap_token_is_no_session_cookie() {
    let hub = Hub::new().await;
    let alice = admin(&hub.state.db, "alice").await;
    let (token, _) = mint_bootstrap(&hub.state.auth, &alice).unwrap();

    // Smuggled into the cookie slot, it is not a session.
    let cookie = Credential::Cookie(format!("{}={token}", hub.state.auth.session_cookie()));
    for route in ["/api/v0/me", "/api/v0/devices"] {
        assert_eq!(
            hub.status(Method::GET, route, &cookie).await,
            StatusCode::UNAUTHORIZED
        );
    }
}

// ── Bad tokens ────────────────────────────────────────────────────

#[tokio::test]
async fn an_expired_a_foreign_and_a_forged_token_are_all_refused() {
    let hub = Hub::new().await;
    let alice = admin(&hub.state.db, "alice").await;

    // Expired ten minutes ago.
    let expired = bootstrap::tests::expired(&hub.state.auth, &alice);
    // Minted by another hub (same secret, other host).
    let mut other_hub = auth_config(&[]);
    other_hub.host_name = "https://other.example".into();
    let foreign = mint_bootstrap(&other_hub, &alice).unwrap().0;
    // Signed by Mallory, who doesn't have the hub's secret.
    let mut mallory = auth_config(&[]);
    mallory.service_secret = "mallory-secret".into();
    let forged = mint_bootstrap(&mallory, &alice).unwrap().0;

    for token in [expired, foreign, forged] {
        let who = Credential::Bearer(token);
        for (method, route) in BOOTSTRAP_ROUTES {
            assert_eq!(
                hub.status(method.clone(), route, &who).await,
                StatusCode::UNAUTHORIZED,
                "{method} {route}"
            );
        }
    }
}

// ── Each extractor, on its own ────────────────────────────────────

#[tokio::test]
async fn alices_bootstrap_token_opens_only_require_bootstrap() {
    let hub = Hub::gates().await;
    // An admin with a web key, so a refusal is the token's doing, not
    // her role's or her onboarding's.
    let alice = admin(&hub.state.db, "alice").await;
    enroll_web_key(&hub.state.db, &alice).await;
    let token = hub.bootstrap_for(&alice);

    for gate in ["/user", "/admin", "/onboarded"] {
        let (status, _) = hub.get(gate, &token).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{gate}");
    }
    assert_eq!(
        hub.get("/optional", &token).await,
        (StatusCode::OK, "anonymous".to_string())
    );
    assert_eq!(
        hub.get("/bootstrap", &token).await,
        (StatusCode::OK, "alice@example.com".to_string())
    );
}

#[tokio::test]
async fn alices_cookie_and_daemon_jwt_pass_as_before() {
    let hub = Hub::gates().await;
    let alice = admin(&hub.state.db, "alice").await;
    enroll_web_key(&hub.state.db, &alice).await;
    let cookie = hub.cookie_for(&alice);
    let daemon = hub.web_key_jwt(&daemon_key(&hub.state.db, &alice).await);

    for who in [&cookie, &daemon] {
        for gate in ["/user", "/admin", "/onboarded", "/bootstrap", "/optional"] {
            assert_eq!(
                hub.get(gate, who).await,
                (StatusCode::OK, "alice@example.com".to_string()),
                "{gate}"
            );
        }
    }
}
