use serde::Serialize;
use uuid::Uuid;
use zim_crypto::{KemPublicKey, PublicKey, Signed};

use crate::database::types::{DbSigned, DbUuid};
use crate::database::Database;

/// Device-class tag. Stored as TEXT in the `user_peers.kind` column.
///
/// - `Web` — browser-resident ed25519 keypair, passphrase-wrapped
///   in escrow. At most one per user (enforced by a partial unique
///   index). Drives the web-UI onboarding gate.
/// - `Daemon` — a `zim` daemon's identity key. Many per user,
///   enrolled via the OAuth-from-daemon flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PeerKind {
    Web,
    Daemon,
}

impl From<PeerKind> for zim_api::hub::DeviceKind {
    fn from(k: PeerKind) -> Self {
        match k {
            PeerKind::Web => Self::Web,
            PeerKind::Daemon => Self::Daemon,
        }
    }
}

impl From<zim_api::hub::DeviceKind> for PeerKind {
    fn from(k: zim_api::hub::DeviceKind) -> Self {
        match k {
            zim_api::hub::DeviceKind::Web => Self::Web,
            zim_api::hub::DeviceKind::Daemon => Self::Daemon,
        }
    }
}

impl PeerKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            PeerKind::Web => "web",
            PeerKind::Daemon => "daemon",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "web" => Some(PeerKind::Web),
            "daemon" => Some(PeerKind::Daemon),
            _ => None,
        }
    }
}

/// One peer (daemon or browser) registered to a user. The pubkey is
/// the primary key — a given pubkey can only belong to one user.
/// Vault access checks JOIN on this: a user can read vault V iff
/// one of their `UserPeer.peer_pubkey` entries matches a
/// shareholder on V's head manifest.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct UserPeer {
    peer_pubkey: String,
    user_id: DbUuid,
    /// Human label. `None` for a web key (the account's single master
    /// identity needs no name); daemons set one to tell devices apart.
    label: Option<String>,
    /// 'web' | 'daemon'. Stored as text — see [`PeerKind`].
    kind: String,
    created_at: String,
    /// RFC 7638 JWK thumbprint — `None` for rows enrolled before the
    /// thumbprint migration. These peers use the pubkey-hex JWT path.
    peer_thumbprint: Option<String>,
    /// The device's X-Wing public key, signed by `peer_pubkey`.
    /// Verified at enrollment.
    kem_key: DbSigned<KemPublicKey>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct UserPeerListItem {
    peer_pubkey: String,
    user_id: DbUuid,
    label: Option<String>,
    kind: String,
    created_at: String,
    kem_key: DbSigned<KemPublicKey>,
}

impl UserPeerListItem {
    pub fn peer_pubkey_hex(&self) -> &str {
        &self.peer_pubkey
    }
    pub fn peer_pubkey(&self) -> Option<PublicKey> {
        PublicKey::from_hex(&self.peer_pubkey).ok()
    }
    pub fn user_id(&self) -> Uuid {
        self.user_id.into()
    }
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    pub fn kind(&self) -> &str {
        &self.kind
    }
    pub fn peer_kind(&self) -> Option<PeerKind> {
        PeerKind::parse(&self.kind)
    }
    pub fn created_at(&self) -> &str {
        &self.created_at
    }
    /// The device's signed KEM key. A row whose key does not decode
    /// never gets this far: reading it is an error.
    pub fn kem_key(&self) -> &Signed<KemPublicKey> {
        &self.kem_key
    }
}

impl UserPeer {
    pub fn peer_pubkey_hex(&self) -> &str {
        &self.peer_pubkey
    }
    pub fn peer_pubkey(&self) -> Option<PublicKey> {
        PublicKey::from_hex(&self.peer_pubkey).ok()
    }
    pub fn user_id(&self) -> Uuid {
        self.user_id.into()
    }
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    pub fn kind(&self) -> &str {
        &self.kind
    }
    pub fn peer_kind(&self) -> Option<PeerKind> {
        PeerKind::parse(&self.kind)
    }
    pub fn created_at(&self) -> &str {
        &self.created_at
    }
    pub fn peer_thumbprint(&self) -> Option<&str> {
        self.peer_thumbprint.as_deref()
    }

    /// Register `pubkey` as belonging to `user_id` with the given
    /// device class, along with the KEM key it signed. The caller has
    /// already verified `kem_key` against `pubkey`. The PK constraint on `peer_pubkey` blocks
    /// cross-user duplicates; the partial unique index on
    /// `(user_id) WHERE kind = 'web'` blocks a user from registering
    /// a second web key. Both surface as sqlx `Database` errors the
    /// caller can map to 409.
    pub async fn create(
        user_id: Uuid,
        pubkey: &PublicKey,
        kem_key: &Signed<KemPublicKey>,
        label: Option<&str>,
        kind: PeerKind,
        db: &Database,
    ) -> Result<Self, sqlx::Error> {
        let thumbprint = pubkey.jwk_thumbprint();
        sqlx::query_as::<_, UserPeer>(
            r#"
            INSERT INTO user_peers (peer_pubkey, user_id, label, kind, peer_thumbprint, kem_key)
            VALUES (?, ?, ?, ?, ?, ?)
            RETURNING *
            "#,
        )
        .bind(pubkey.to_hex())
        .bind(DbUuid::from(user_id))
        .bind(label)
        .bind(kind.as_str())
        .bind(thumbprint)
        .bind(DbSigned::<KemPublicKey>::from(kem_key.clone()))
        // `fetch_all`, not `fetch_one`: the insert commits when its
        // statement runs to the end, and `fetch_one` stops at the first
        // row. A process that exits straight after (the dev seeder) then
        // sometimes loses the row.
        .fetch_all(&**db)
        .await?
        .pop()
        .ok_or(sqlx::Error::RowNotFound)
    }

    /// Look up a peer by its JWK thumbprint. Used by the browser JWT
    /// bearer path (`kid` = thumbprint, not pubkey hex).
    pub async fn find_by_thumbprint(
        thumbprint: &str,
        db: &Database,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, UserPeer>("SELECT * FROM user_peers WHERE peer_thumbprint = ?")
            .bind(thumbprint)
            .fetch_optional(&**db)
            .await
    }

    pub async fn delete_for_user(
        user_id: Uuid,
        pubkey: &PublicKey,
        db: &Database,
    ) -> Result<bool, sqlx::Error> {
        let res = sqlx::query("DELETE FROM user_peers WHERE peer_pubkey = ? AND user_id = ?")
            .bind(pubkey.to_hex())
            .bind(DbUuid::from(user_id))
            .execute(&**db)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn list_for_user(
        user_id: Uuid,
        db: &Database,
    ) -> Result<Vec<UserPeerListItem>, sqlx::Error> {
        sqlx::query_as::<_, UserPeerListItem>(
            "SELECT * FROM user_peers WHERE user_id = ? ORDER BY created_at DESC",
        )
        .bind(DbUuid::from(user_id))
        .fetch_all(&**db)
        .await
    }

    /// Lookup by pubkey alone. Used by the JWT bearer path: the
    /// signed token names a pubkey, and we need its owning user.
    pub async fn find_by_pubkey(
        pubkey: &PublicKey,
        db: &Database,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, UserPeer>("SELECT * FROM user_peers WHERE peer_pubkey = ?")
            .bind(pubkey.to_hex())
            .fetch_optional(&**db)
            .await
    }

    /// Hot-path check used by the vault gate: does `user_id` own
    /// `pubkey`?
    pub async fn user_owns_pubkey(
        user_id: Uuid,
        pubkey: &PublicKey,
        db: &Database,
    ) -> Result<bool, sqlx::Error> {
        let row =
            sqlx::query("SELECT 1 FROM user_peers WHERE peer_pubkey = ? AND user_id = ? LIMIT 1")
                .bind(pubkey.to_hex())
                .bind(DbUuid::from(user_id))
                .fetch_optional(&**db)
                .await?;
        Ok(row.is_some())
    }

    /// Used by the onboarding gate: does this user have a web key?
    /// Daemon-only users aren't considered "onboarded" for the web
    /// UI — they have to mint a browser-resident key first to
    /// satisfy the controller role.
    pub async fn user_has_web_key(user_id: Uuid, db: &Database) -> Result<bool, sqlx::Error> {
        let row =
            sqlx::query("SELECT 1 FROM user_peers WHERE user_id = ? AND kind = 'web' LIMIT 1")
                .bind(DbUuid::from(user_id))
                .fetch_optional(&**db)
                .await?;
        Ok(row.is_some())
    }
}

#[cfg(test)]
mod tests {
    use zim_crypto::PrivateKey;

    use super::*;
    use crate::test_fixtures::user;

    #[tokio::test]
    async fn bobs_devices_keep_the_kem_keys_they_enrolled_with() {
        let db = Database::in_memory().await;
        let bob = user(&db, "bob").await;

        // Bob enrolls his web key and his laptop; each registers the
        // X-Wing key it signed.
        let web = PrivateKey::generate();
        let laptop = PrivateKey::generate();
        for (key, kind) in [(&web, PeerKind::Web), (&laptop, PeerKind::Daemon)] {
            UserPeer::create(
                bob.id(),
                &key.public(),
                &key.signed_kem_key(),
                None,
                kind,
                &db,
            )
            .await
            .unwrap();
        }

        // The roster (what the DID document and device list are built
        // from) hands each key back, still verifiable against the device
        // that signed it — and against no other.
        let roster = UserPeer::list_for_user(bob.id(), &db).await.unwrap();
        assert_eq!(roster.len(), 2);
        for row in &roster {
            let owner = row.peer_pubkey().unwrap();
            let signer = if owner == web.public() { &web } else { &laptop };
            assert_eq!(
                *row.kem_key().verify(&owner).unwrap(),
                signer.kem().public()
            );
        }
        let web_row = roster
            .iter()
            .find(|r| r.peer_pubkey() == Some(web.public()))
            .unwrap();
        assert!(web_row.kem_key().verify(&laptop.public()).is_err());
    }

    #[tokio::test]
    async fn a_device_row_with_a_corrupt_kem_key_is_an_error_not_a_keyless_device() {
        let db = Database::in_memory().await;
        let bob = user(&db, "bob").await;

        // Bob enrolls his laptop.
        let laptop = PrivateKey::generate();
        UserPeer::create(
            bob.id(),
            &laptop.public(),
            &laptop.signed_kem_key(),
            None,
            PeerKind::Daemon,
            &db,
        )
        .await
        .unwrap();

        // Something truncates the stored key.
        sqlx::query("UPDATE user_peers SET kem_key = ? WHERE peer_pubkey = ?")
            .bind(vec![7u8; 12])
            .bind(laptop.public().to_hex())
            .execute(&*db)
            .await
            .unwrap();

        // The roster does not hand out a device with no key, or with a
        // key that was never signed: reading the row fails.
        let roster = UserPeer::list_for_user(bob.id(), &db).await;
        assert!(
            matches!(roster, Err(sqlx::Error::ColumnDecode { .. })),
            "{roster:?}"
        );
        let found = UserPeer::find_by_pubkey(&laptop.public(), &db).await;
        assert!(
            matches!(found, Err(sqlx::Error::ColumnDecode { .. })),
            "{found:?}"
        );
    }
}
