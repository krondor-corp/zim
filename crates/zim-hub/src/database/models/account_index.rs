//! An account's encrypted vault index. Opaque to the hub; see the
//! migration.

use uuid::Uuid;

use crate::database::types::DbUuid;
use crate::database::Database;

pub struct AccountIndex {
    pub version: u64,
    pub blob: Vec<u8>,
}

impl AccountIndex {
    pub async fn get(user_id: Uuid, db: &Database) -> Result<Option<Self>, sqlx::Error> {
        let row = sqlx::query_as::<_, (i64, Vec<u8>)>(
            "SELECT version, blob FROM account_indexes WHERE user_id = ?",
        )
        .bind(DbUuid::from(user_id))
        .fetch_optional(&**db)
        .await?;
        Ok(row.map(|(version, blob)| Self {
            version: version as u64,
            blob,
        }))
    }

    /// Replace the index at version `replaces` (0 = none stored) with
    /// `blob`. False when the stored version is something else: another
    /// session wrote first.
    pub async fn store(
        user_id: Uuid,
        replaces: u64,
        blob: &[u8],
        db: &Database,
    ) -> Result<bool, sqlx::Error> {
        let done = if replaces == 0 {
            sqlx::query(
                "INSERT OR IGNORE INTO account_indexes (user_id, version, blob) VALUES (?, 1, ?)",
            )
            .bind(DbUuid::from(user_id))
            .bind(blob)
            .execute(&**db)
            .await?
        } else {
            sqlx::query(
                "UPDATE account_indexes SET version = version + 1, blob = ?, \
                 updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') \
                 WHERE user_id = ? AND version = ?",
            )
            .bind(blob)
            .bind(DbUuid::from(user_id))
            .bind(replaces as i64)
            .execute(&**db)
            .await?
        };
        Ok(done.rows_affected() == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::user;

    #[tokio::test]
    async fn bobs_two_browsers_cannot_overwrite_each_other_blindly() {
        let db = Database::in_memory().await;
        let bob = user(&db, "bob").await;
        assert!(AccountIndex::get(bob.id(), &db).await.unwrap().is_none());

        // The first write creates version 1.
        assert!(AccountIndex::store(bob.id(), 0, b"one", &db).await.unwrap());
        // A second "first write" from another browser loses.
        assert!(!AccountIndex::store(bob.id(), 0, b"other", &db)
            .await
            .unwrap());

        // Both browsers read version 1; the laptop writes first.
        assert!(AccountIndex::store(bob.id(), 1, b"two", &db).await.unwrap());
        // The phone's write names the version it read, and is refused.
        assert!(!AccountIndex::store(bob.id(), 1, b"stale", &db)
            .await
            .unwrap());

        let stored = AccountIndex::get(bob.id(), &db).await.unwrap().unwrap();
        assert_eq!(stored.version, 2);
        assert_eq!(stored.blob, b"two");
    }
}
