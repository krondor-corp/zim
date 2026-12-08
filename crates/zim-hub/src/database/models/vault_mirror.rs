//! A user's grant to publish a vault through the hub's public gateway.
//! See the migration for why grants live here and not on the manifest.

use std::str::FromStr;

use uuid::Uuid;
use zim_core::linked_data::{Hash, Link, LD_CBOR_CODEC};
use zim_core::vault::VaultId;
use zim_crypto::{PublicKey, SealedShare};

use crate::database::types::{DbPublicKey, DbUuid};
use crate::database::Database;

/// One user's grant on a vault: the root state sealed to the hub's key
/// agreement key. Held here, out of band — it is in no manifest and the
/// hub is in no roster.
pub struct VaultMirror {
    pub user_id: Uuid,
    pub share: SealedShare,
    /// The head the gateway last validated through this grant: where
    /// its next resolution starts. `None` until the grant is first used.
    pub anchor: Option<Link>,
}

impl VaultMirror {
    /// Record `user_id`'s grant on `vault_id`, replacing any earlier one
    /// (a re-publish after a revocation re-seeded the vault). A new
    /// grant starts with no anchor: the old one may not open with it.
    pub async fn publish(
        vault_id: VaultId,
        user_id: Uuid,
        share: &SealedShare,
        db: &Database,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO vault_mirrors (vault_id, user_id, share) VALUES (?, ?, ?) \
             ON CONFLICT (vault_id, user_id) DO UPDATE SET share = excluded.share, anchor = NULL",
        )
        .bind(vault_id.to_string())
        .bind(DbUuid::from(user_id))
        .bind(share.to_string())
        .execute(&**db)
        .await?;
        Ok(())
    }

    /// Remember `head` as the last head the gateway validated through
    /// `user_id`'s grant.
    pub async fn set_anchor(
        vault_id: VaultId,
        user_id: Uuid,
        head: &Link,
        db: &Database,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE vault_mirrors SET anchor = ? WHERE vault_id = ? AND user_id = ?")
            .bind(head.hash().to_string())
            .bind(vault_id.to_string())
            .bind(DbUuid::from(user_id))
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
        let rows = sqlx::query_as::<_, (DbUuid, String, Option<String>)>(
            "SELECT user_id, share, anchor FROM vault_mirrors WHERE vault_id = ? \
             ORDER BY created_at",
        )
        .bind(vault_id.to_string())
        .fetch_all(&**db)
        .await?;
        rows.into_iter()
            .map(|(user_id, share, anchor)| {
                let share = share
                    .parse()
                    .map_err(|e: zim_crypto::SealedShareError| sqlx::Error::Decode(e.into()))?;
                let anchor = anchor
                    .and_then(|hash| Hash::from_str(&hash).ok())
                    .map(|hash| Link::new(LD_CBOR_CODEC, hash));
                Ok(Self {
                    user_id: user_id.into(),
                    share,
                    anchor,
                })
            })
            .collect()
    }

    /// Whether `device` belongs to a user who published `vault_id` — the
    /// hub then accepts that device's pushes for the vault.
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
        .bind(DbPublicKey::from(*device))
        .fetch_optional(&**db)
        .await?;
        Ok(row.is_some())
    }
}

#[cfg(test)]
mod tests {
    use zim_crypto::{EntryRatchet, PrivateKey, VaultNonce};

    use super::*;
    use crate::test_fixtures::{enroll_daemon, user};

    fn site() -> VaultId {
        VaultId::from_hash(Hash::new(b"alice's site"))
    }

    fn grant_to(hub: &PrivateKey) -> SealedShare {
        let site_nonce = VaultNonce::generate();
        SealedShare::seal(&EntryRatchet::seed(), 0, &hub.kem().public(), &site_nonce).unwrap()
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

        // -- The gateway serves through it and remembers the head it
        //    validated --
        assert_eq!(grants[0].anchor, None);
        let head = Link::new(LD_CBOR_CODEC, Hash::new(b"validated head"));
        VaultMirror::set_anchor(site(), alice.id(), &head, &db)
            .await
            .unwrap();
        let grants = VaultMirror::for_vault(site(), &db).await.unwrap();
        assert_eq!(grants[0].anchor, Some(head));

        // -- After a revocation she publishes again: one grant, the new
        //    one, with no anchor (the old head may not open with it) --
        let second = grant_to(&hub);
        VaultMirror::publish(site(), alice.id(), &second, &db)
            .await
            .unwrap();
        let grants = VaultMirror::for_vault(site(), &db).await.unwrap();
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].share, second);
        assert_eq!(grants[0].anchor, None);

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
        let alices_laptop = enroll_daemon(&db, &alice).await;
        let bobs_laptop = enroll_daemon(&db, &bob).await;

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
