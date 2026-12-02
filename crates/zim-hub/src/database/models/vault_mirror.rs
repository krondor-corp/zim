//! A user's grant to publish a vault through the hub's public gateway.
//! See the migration for why grants live here and not on the manifest.

use uuid::Uuid;
use zim_core::fs::Share;
use zim_core::vault::VaultId;
use zim_crypto::PublicKey;

use crate::database::types::DbUuid;
use crate::database::Database;

/// One user's grant on a vault: the root state sealed to the hub's key.
pub struct VaultMirror {
    pub user_id: Uuid,
    pub share: Share,
}

impl VaultMirror {
    /// Record `user_id`'s grant on `vault_id`, replacing any earlier one
    /// (a re-publish after a revocation re-seeded the vault).
    pub async fn publish(
        vault_id: VaultId,
        user_id: Uuid,
        share: &Share,
        db: &Database,
    ) -> Result<(), sqlx::Error> {
        let share = serde_json::to_string(share).map_err(|e| sqlx::Error::Encode(e.into()))?;
        sqlx::query(
            "INSERT INTO vault_mirrors (vault_id, user_id, share) VALUES (?, ?, ?) \
             ON CONFLICT (vault_id, user_id) DO UPDATE SET share = excluded.share",
        )
        .bind(vault_id.to_string())
        .bind(DbUuid::from(user_id))
        .bind(share)
        .execute(&**db)
        .await?;
        Ok(())
    }

    /// Drop `user_id`'s grant on `vault_id`. True when there was one.
    pub async fn unpublish(
        vault_id: VaultId,
        user_id: Uuid,
        db: &Database,
    ) -> Result<bool, sqlx::Error> {
        let done = sqlx::query("DELETE FROM vault_mirrors WHERE vault_id = ? AND user_id = ?")
            .bind(vault_id.to_string())
            .bind(DbUuid::from(user_id))
            .execute(&**db)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Whether `user_id` holds a grant on `vault_id`.
    pub async fn is_published_by(
        vault_id: VaultId,
        user_id: Uuid,
        db: &Database,
    ) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT 1 FROM vault_mirrors WHERE vault_id = ? AND user_id = ?")
            .bind(vault_id.to_string())
            .bind(DbUuid::from(user_id))
            .fetch_optional(&**db)
            .await?;
        Ok(row.is_some())
    }

    /// Every grant on `vault_id`, oldest first.
    pub async fn for_vault(vault_id: VaultId, db: &Database) -> Result<Vec<Self>, sqlx::Error> {
        let rows = sqlx::query_as::<_, (DbUuid, String)>(
            "SELECT user_id, share FROM vault_mirrors WHERE vault_id = ? ORDER BY created_at",
        )
        .bind(vault_id.to_string())
        .fetch_all(&**db)
        .await?;
        rows.into_iter()
            .map(|(user_id, share)| {
                let share =
                    serde_json::from_str(&share).map_err(|e| sqlx::Error::Decode(e.into()))?;
                Ok(Self {
                    user_id: user_id.into(),
                    share,
                })
            })
            .collect()
    }

    /// Whether `device` belongs to a user who published `vault_id` — the
    /// hub then accepts that device's pushes for the vault even though
    /// no hosted key is the recipient.
    pub async fn published_by_device(
        vault_id: VaultId,
        device: &PublicKey,
        db: &Database,
    ) -> Result<bool, sqlx::Error> {
        let row = sqlx::query(
            "SELECT 1 FROM vault_mirrors m JOIN user_peers p ON p.user_id = m.user_id \
             WHERE m.vault_id = ? AND p.peer_pubkey = ? LIMIT 1",
        )
        .bind(vault_id.to_string())
        .bind(device.to_hex())
        .fetch_optional(&**db)
        .await?;
        Ok(row.is_some())
    }
}

#[cfg(test)]
mod tests {
    use zim_core::linked_data::Hash;
    use zim_crypto::{EntryRatchet, PrivateKey};

    use super::*;
    use crate::database::models::{PeerKind, UserPeer};
    use crate::test_fixtures::user;

    fn site() -> VaultId {
        VaultId::from_hash(Hash::new(b"alice's site"))
    }

    fn grant_to(hub: &PrivateKey) -> Share {
        Share::seal(&EntryRatchet::seed(), &hub.public(), 0, None).unwrap()
    }

    #[tokio::test]
    async fn alice_publishes_republishes_and_unpublishes_her_site() {
        let db = Database::in_memory().await;
        let alice = user(&db, "alice").await;
        let bob = user(&db, "bob").await;
        let hub = PrivateKey::generate();
        assert!(!VaultMirror::is_published_by(site(), alice.id(), &db)
            .await
            .unwrap());

        // -- Alice publishes; the hub keeps her grant, and it's hers alone --
        let first = grant_to(&hub);
        VaultMirror::publish(site(), alice.id(), &first, &db)
            .await
            .unwrap();
        let grants = VaultMirror::for_vault(site(), &db).await.unwrap();
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].user_id, alice.id());
        assert_eq!(grants[0].share, first);
        assert!(VaultMirror::is_published_by(site(), alice.id(), &db)
            .await
            .unwrap());
        assert!(!VaultMirror::is_published_by(site(), bob.id(), &db)
            .await
            .unwrap());

        // -- After a revocation she publishes again: one grant, the new one --
        let second = grant_to(&hub);
        VaultMirror::publish(site(), alice.id(), &second, &db)
            .await
            .unwrap();
        let grants = VaultMirror::for_vault(site(), &db).await.unwrap();
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].share, second);

        // -- She unpublishes; a second unpublish finds nothing --
        assert!(VaultMirror::unpublish(site(), alice.id(), &db)
            .await
            .unwrap());
        assert!(!VaultMirror::unpublish(site(), alice.id(), &db)
            .await
            .unwrap());
        assert!(VaultMirror::for_vault(site(), &db)
            .await
            .unwrap()
            .is_empty());
        assert!(!VaultMirror::is_published_by(site(), alice.id(), &db)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn the_hub_takes_pushes_for_a_published_site_only_from_its_publishers_devices() {
        let db = Database::in_memory().await;
        let alice = user(&db, "alice").await;
        let bob = user(&db, "bob").await;
        let hub = PrivateKey::generate();
        let alices_laptop = PrivateKey::generate().public();
        let bobs_laptop = PrivateKey::generate().public();
        UserPeer::create(alice.id(), &alices_laptop, None, PeerKind::Daemon, &db)
            .await
            .unwrap();
        UserPeer::create(bob.id(), &bobs_laptop, None, PeerKind::Daemon, &db)
            .await
            .unwrap();

        // Before Alice publishes, nobody's push counts as a publisher's.
        assert!(
            !VaultMirror::published_by_device(site(), &alices_laptop, &db)
                .await
                .unwrap()
        );

        VaultMirror::publish(site(), alice.id(), &grant_to(&hub), &db)
            .await
            .unwrap();

        assert!(
            VaultMirror::published_by_device(site(), &alices_laptop, &db)
                .await
                .unwrap()
        );
        assert!(!VaultMirror::published_by_device(site(), &bobs_laptop, &db)
            .await
            .unwrap());
    }
}
