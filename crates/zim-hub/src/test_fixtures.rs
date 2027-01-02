//! Shared test fixtures: an in-memory hub database with named users,
//! auth config, and a whole hub's state to route requests through. Tests read as stories — Alice and Bob are tenants
//! of one hub — so the setup lives here instead of in every test.

use zim_crypto::{PrivateKey, PublicKey};
use zim_peer::{BlobsProvider, Peer, SqliteVaultLog};

use crate::config::{AuthConfig, AuthProvider, GoogleOAuth};
use crate::database::models::{PeerKind, User, UserPeer};
use crate::database::types::DbAuthProvider;
use crate::{AppState, Database};

/// The Google provider with placeholder credentials.
pub fn google() -> AuthProvider {
    AuthProvider::Google(GoogleOAuth {
        client_id: "client-id".into(),
        client_secret: "client-secret".into(),
    })
}

/// A dev hub's auth config: Google sign-in, `admin_emails` bootstrap list.
pub fn auth_config(admin_emails: &[&str]) -> AuthConfig {
    AuthConfig {
        host_name: "http://127.0.0.1:17190".into(),
        admin_emails: admin_emails.iter().map(|e| e.to_string()).collect(),
        providers: vec![google()],
        service_secret: "service-secret".into(),
    }
}

/// A dev hub over `db` — [`auth_config`] with no bootstrap admins, and an
/// offline peer with in-memory blobs and log — ready for
/// [`crate::http::build_router`].
pub async fn app_state(db: &Database) -> AppState {
    let peer = Peer::builder()
        .with_secret(PrivateKey::generate())
        .with_log(SqliteVaultLog::in_memory().expect("in-memory log"))
        .with_blobs(BlobsProvider::memory().await.expect("in-memory blobs"))
        .build()
        .await
        .expect("offline peer");
    AppState {
        listen_address: "127.0.0.1:17190".parse().expect("listen address"),
        did: "did:web:127.0.0.1%3A17190".into(),
        host: "127.0.0.1%3A17190".into(),
        peer,
        db: db.clone(),
        auth: auth_config(&[]),
    }
}

/// An admin to create: an authorized admin Google user
/// `<name>@example.com`.
pub async fn admin(db: &Database, name: &str) -> User {
    let email = format!("{name}@example.com");
    let sub = format!("{name}-sub");
    User::create(
        &email,
        name,
        true,
        true,
        DbAuthProvider::Google,
        Some(&sub),
        db,
    )
    .await
    .expect("create fixture admin")
}

/// A user to create: `user(&db, "alice").await` is an approved,
/// non-admin Google user `alice@example.com`. Awaiting it inserts the
/// row.
pub fn user<'a>(db: &'a Database, name: &'a str) -> UserFixture<'a> {
    UserFixture { db, name }
}

pub struct UserFixture<'a> {
    db: &'a Database,
    name: &'a str,
}

impl<'a> std::future::IntoFuture for UserFixture<'a> {
    type Output = User;
    type IntoFuture = std::pin::Pin<Box<dyn std::future::Future<Output = User> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let email = format!("{}@example.com", self.name);
            let sub = format!("{}-sub", self.name);
            User::create(
                &email,
                self.name,
                false,
                true,
                DbAuthProvider::Google,
                Some(&sub),
                self.db,
            )
            .await
            .expect("create fixture user")
        })
    }
}

/// Enroll a fresh browser web key for `user`; returns its public key.
pub async fn enroll_web_key(db: &Database, user: &User) -> PublicKey {
    let key = PrivateKey::generate();
    UserPeer::create(
        user.id(),
        &key.public(),
        &key.signed_kem_key(),
        None,
        PeerKind::Web,
        db,
    )
    .await
    .expect("enroll web key");
    key.public()
}

/// Enroll a fresh daemon for `user`; returns its public key (what the
/// hub sees as the sender of that daemon's pushes).
pub async fn enroll_daemon(db: &Database, user: &User) -> PublicKey {
    daemon_key(db, user).await.public()
}

/// Enroll a fresh daemon for `user`; returns its secret key, to sign
/// web-key JWTs as that daemon.
pub async fn daemon_key(db: &Database, user: &User) -> PrivateKey {
    let key = PrivateKey::generate();
    UserPeer::create(
        user.id(),
        &key.public(),
        &key.signed_kem_key(),
        None,
        PeerKind::Daemon,
        db,
    )
    .await
    .expect("enroll daemon");
    key
}
