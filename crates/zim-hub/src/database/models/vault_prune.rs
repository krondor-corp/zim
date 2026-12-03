//! Log entries an account asked the hub to stop serving it. See the
//! migration for why a prune is scoped to the account that made it.

use std::str::FromStr;

use uuid::Uuid;
use zim_core::linked_data::{Hash, Link, LD_CBOR_CODEC};
use zim_core::vault::VaultId;

use crate::database::types::DbUuid;
use crate::database::Database;

pub struct VaultPrune;

impl VaultPrune {
    /// Record that `user_id` wants `links` of `vault_id` hidden.
    /// Repeats are ignored.
    pub async fn add(
        user_id: Uuid,
        vault_id: VaultId,
        links: &[Link],
        db: &Database,
    ) -> Result<(), sqlx::Error> {
        for link in links {
            sqlx::query(
                "INSERT OR IGNORE INTO vault_prunes (user_id, vault_id, link) VALUES (?, ?, ?)",
            )
            .bind(DbUuid::from(user_id))
            .bind(vault_id.to_string())
            .bind(link.hash().to_string())
            .execute(&**db)
            .await?;
        }
        Ok(())
    }

    /// Everything `user_id` has pruned from `vault_id`.
    pub async fn for_user(
        user_id: Uuid,
        vault_id: VaultId,
        db: &Database,
    ) -> Result<Vec<Link>, sqlx::Error> {
        let rows = sqlx::query_as::<_, (String,)>(
            "SELECT link FROM vault_prunes WHERE user_id = ? AND vault_id = ?",
        )
        .bind(DbUuid::from(user_id))
        .bind(vault_id.to_string())
        .fetch_all(&**db)
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|(hash,)| Hash::from_str(&hash).ok())
            .map(|hash| Link::new(LD_CBOR_CODEC, hash))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::user;

    fn link(seed: &[u8]) -> Link {
        Link::new(LD_CBOR_CODEC, Hash::new(seed))
    }

    #[tokio::test]
    async fn bobs_prune_is_bobs_alone() {
        let db = Database::in_memory().await;
        let bob = user(&db, "bob").await;
        let mallory = user(&db, "mallory").await;
        let vault = VaultId::from_hash(Hash::new(b"shared"));
        let (junk, valid) = (link(b"junk"), link(b"alice's head"));

        // Bob prunes Mallory's junk, twice over.
        VaultPrune::add(bob.id(), vault, std::slice::from_ref(&junk), &db)
            .await
            .unwrap();
        VaultPrune::add(bob.id(), vault, std::slice::from_ref(&junk), &db)
            .await
            .unwrap();
        // Mallory prunes Alice's valid head.
        VaultPrune::add(mallory.id(), vault, std::slice::from_ref(&valid), &db)
            .await
            .unwrap();

        // Each sees only their own verdict.
        let bobs = VaultPrune::for_user(bob.id(), vault, &db).await.unwrap();
        assert_eq!(bobs, vec![junk]);
        let mallorys = VaultPrune::for_user(mallory.id(), vault, &db)
            .await
            .unwrap();
        assert_eq!(mallorys, vec![valid]);

        // And only for that vault.
        let other = VaultId::from_hash(Hash::new(b"other"));
        assert!(VaultPrune::for_user(bob.id(), other, &db)
            .await
            .unwrap()
            .is_empty());
    }
}
