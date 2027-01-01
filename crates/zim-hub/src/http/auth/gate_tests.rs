//! The bootstrap token, end to end through the hub's real router: it
//! reaches the routes that set up a web key and nothing else, while
//! cookies and web-key JWTs work everywhere as before.
//!
//! "Everywhere" is read off the router itself ([`served_routes`]), so a
//! route added later is covered without touching these tests.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use tower::ServiceExt;
use uuid::Uuid;
use zim_api::hub::{DeviceKind, EnrollChallenge, Kdf, Me, PutEscrowBody, SelfEnrollBody};
use zim_crypto::PrivateKey;

use super::bootstrap::{self, mint_bootstrap};
use super::{jwt, session};
use crate::database::models::User;
use crate::http::build_router;
use crate::test_fixtures::{admin, app_state, auth_config, daemon_key};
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

/// The methods probed on every path; a `405` means the path doesn't
/// serve that one.
const METHODS: &[Method] = &[
    Method::GET,
    Method::POST,
    Method::PUT,
    Method::PATCH,
    Method::DELETE,
];

/// How a request says who it is.
enum Credential {
    Anonymous,
    Bearer(String),
    Cookie(String),
}

struct Hub {
    app: Router,
    state: AppState,
}

impl Hub {
    async fn new() -> Self {
        let state = app_state(&Database::in_memory().await).await;
        Self {
            app: build_router(state.clone()),
            state,
        }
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
            Credential::Anonymous => req,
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

/// Every path the hub routes, read from the router's `Debug` output —
/// axum 0.7 has no other way to list them. Nested routers are already
/// flattened into full paths there.
fn served_routes(app: &Router) -> Vec<String> {
    let debug = format!("{app:?}");
    let mut paths: Vec<String> = debug
        .split("RouteId(")
        .filter_map(|s| s.split_once("): \"")?.1.split('"').next())
        .filter(|p| p.starts_with('/') && !p.contains("__private__"))
        .map(str::to_string)
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// A route template with every parameter filled in by something that
/// parses: a fresh uuid for ids, a fresh key's hex for the rest.
fn concrete(path: &str) -> String {
    path.split('/')
        .map(|seg| match seg.strip_prefix(':') {
            Some("id" | "user_id") => Uuid::new_v4().to_string(),
            Some(_) => PrivateKey::generate().public().to_hex(),
            None if seg.starts_with('*') => "x".to_string(),
            None => seg.to_string(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn is_bootstrap_route(method: &Method, path: &str) -> bool {
    BOOTSTRAP_ROUTES
        .iter()
        .any(|(m, p)| m == method && *p == path)
}

/// Each `(method, concrete uri, template)` the hub serves, with what an
/// anonymous caller gets there.
async fn every_route(hub: &Hub) -> Vec<(Method, String, String, StatusCode)> {
    let mut out = Vec::new();
    for path in served_routes(&hub.app) {
        let uri = concrete(&path);
        for method in METHODS {
            let anonymous = hub
                .status(method.clone(), &uri, &Credential::Anonymous)
                .await;
            if anonymous != StatusCode::METHOD_NOT_ALLOWED {
                out.push((method.clone(), uri.clone(), path.clone(), anonymous));
            }
        }
    }
    out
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

// ── ...and nothing else ───────────────────────────────────────────

#[tokio::test]
async fn alices_bootstrap_token_counts_for_nothing_on_any_other_route() {
    let hub = Hub::new().await;
    // An admin, so a refusal on `/api/v0/admin` is the token's doing,
    // not her role's.
    let alice = admin(&hub.state.db, "alice").await;
    let token = hub.bootstrap_for(&alice);

    let mut gated = Vec::new();
    for (method, uri, path, anonymous) in every_route(&hub).await {
        if is_bootstrap_route(&method, &path) {
            continue;
        }
        let with_token = hub.status(method.clone(), &uri, &token).await;
        // Whatever an anonymous caller gets, the token gets too: 401 on
        // every gated route, the public answer everywhere else.
        assert_eq!(
            with_token, anonymous,
            "{method} {path}: bootstrap token got {with_token}, anonymous {anonymous}"
        );
        if anonymous == StatusCode::UNAUTHORIZED {
            gated.push(format!("{method} {path}"));
        }
    }

    // The sweep really did cover the gated surface.
    for route in [
        "GET /api/v0/devices",
        "DELETE /api/v0/devices/:pubkey",
        "DELETE /api/v0/escrow",
        "GET /api/v0/admin/users",
        "POST /api/v0/admin/users/:id/promote",
        "PUT /api/v0/blob",
        "POST /api/v0/vaults/:vault_id/head",
        "GET /api/v0/index",
    ] {
        assert!(gated.contains(&route.to_string()), "{route} not swept");
    }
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

// ── Cookies and web-key JWTs, as before ───────────────────────────

#[tokio::test]
async fn alices_cookie_and_daemon_jwt_still_open_every_gated_route() {
    let hub = Hub::new().await;
    let alice = admin(&hub.state.db, "alice").await;
    let cookie = hub.cookie_for(&alice);
    let daemon = hub.web_key_jwt(&daemon_key(&hub.state.db, &alice).await);

    for (method, uri, path, anonymous) in every_route(&hub).await {
        if anonymous != StatusCode::UNAUTHORIZED {
            continue;
        }
        for (name, who) in [("cookie", &cookie), ("web-key jwt", &daemon)] {
            let status = hub.status(method.clone(), &uri, who).await;
            assert!(
                status != StatusCode::UNAUTHORIZED && status != StatusCode::FORBIDDEN,
                "{method} {path} with a {name}: {status}"
            );
        }
    }
}
