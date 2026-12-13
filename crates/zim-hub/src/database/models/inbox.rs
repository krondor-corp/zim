//! Invites waiting for an account's web key. Opaque to the hub; see the
//! migration.

use uuid::Uuid;

use crate::database::types::DbUuid;
use crate::database::Database;

/// The most invites the hub holds for one account. A full inbox refuses
/// new ones until the web key reads it.
pub const MAX_INVITES: i64 = 256;

pub struct Invite {
    pub id: String,
    pub blob: Vec<u8>,
}

impl Invite {
    /// Hold `blob` for `user_id`. False when their inbox is full.
    pub async fn deliver(user_id: Uuid, blob: &[u8], db: &Database) -> Result<bool, sqlx::Error> {
        let (held,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM inbox WHERE user_id = ?")
            .bind(DbUuid::from(user_id))
            .fetch_one(&**db)
            .await?;
        if held >= MAX_INVITES {
            return Ok(false);
        }
        sqlx::query("INSERT INTO inbox (id, user_id, blob) VALUES (?, ?, ?)")
            .bind(Uuid::new_v4().to_string())
            .bind(DbUuid::from(user_id))
            .bind(blob)
            .execute(&**db)
            .await?;
        Ok(true)
    }

    /// `user_id`'s invites, oldest first.
    pub async fn list(user_id: Uuid, db: &Database) -> Result<Vec<Self>, sqlx::Error> {
        let rows = sqlx::query_as::<_, (String, Vec<u8>)>(
            "SELECT id, blob FROM inbox WHERE user_id = ? ORDER BY created_at, rowid",
        )
        .bind(DbUuid::from(user_id))
        .fetch_all(&**db)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, blob)| Self { id, blob })
            .collect())
    }

    /// Drop one of `user_id`'s invites. Someone else's id matches
    /// nothing.
    pub async fn dismiss(user_id: Uuid, id: &str, db: &Database) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM inbox WHERE id = ? AND user_id = ?")
            .bind(id)
            .bind(DbUuid::from(user_id))
            .execute(&**db)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::user;

    #[tokio::test]
    async fn alice_drops_bob_an_invite_only_bob_can_dismiss() {
        let db = Database::in_memory().await;
        let bob = user(&db, "bob").await;
        let mallory = user(&db, "mallory").await;

        assert!(Invite::deliver(bob.id(), b"sealed to bob", &db)
            .await
            .unwrap());
        assert!(Invite::deliver(bob.id(), b"another", &db).await.unwrap());

        let invites = Invite::list(bob.id(), &db).await.unwrap();
        assert_eq!(invites.len(), 2);
        assert_eq!(invites[0].blob, b"sealed to bob");
        assert!(Invite::list(mallory.id(), &db).await.unwrap().is_empty());

        // Mallory guesses the id; nothing happens.
        Invite::dismiss(mallory.id(), &invites[0].id, &db)
            .await
            .unwrap();
        assert_eq!(Invite::list(bob.id(), &db).await.unwrap().len(), 2);

        // Bob reads it and clears it.
        Invite::dismiss(bob.id(), &invites[0].id, &db)
            .await
            .unwrap();
        let left = Invite::list(bob.id(), &db).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].blob, b"another");
    }

    #[tokio::test]
    async fn a_full_inbox_refuses_more() {
        let db = Database::in_memory().await;
        let bob = user(&db, "bob").await;
        for _ in 0..MAX_INVITES {
            assert!(Invite::deliver(bob.id(), b"spam", &db).await.unwrap());
        }
        assert!(!Invite::deliver(bob.id(), b"one too many", &db)
            .await
            .unwrap());
    }
}
