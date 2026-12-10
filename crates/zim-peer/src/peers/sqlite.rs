//! SQLite-backed [`PeerStore`] — the daemon's peer book.
//!
//! Lives in the same `log.sqlite` as the vault log (one DB, one
//! migration set; see [`crate::db`]): one row per key in `peers`.
//! Cheap to open standalone (the CLI does this for `hub peers sync`) —
//! opening runs migrations idempotently, so the table exists whether or
//! not the daemon has started.

use async_trait::async_trait;
use rusqlite::{params, OptionalExtension};
use zim_crypto::PublicKey;

use std::path::Path;

use crate::db::{Database, DatabaseError, DbKemPublicKey, DbKeyReach, DbKeySource, DbPublicKey};
use crate::peers::{PeerEntry, PeerStore, PeerStoreError};

type StoreError = PeerStoreError<DatabaseError>;

#[derive(Debug, Clone)]
pub struct SqlitePeerStore {
    db: Database,
}

impl SqlitePeerStore {
    /// Open (and migrate) the peer book at `path`. The daemon and the
    /// CLI both call this against the same `log.sqlite`; WAL mode
    /// handles the concurrent access.
    pub fn open(path: &Path) -> Result<Self, DatabaseError> {
        Ok(Self {
            db: Database::new(path)?,
        })
    }

    /// In-memory book for tests.
    pub fn in_memory() -> Result<Self, DatabaseError> {
        Ok(Self {
            db: Database::in_memory()?,
        })
    }
}

/// Columns selected for every key, in order — kept in one place so
/// [`read_row`] and the `SELECT`s can't drift.
const COLS: &str = "sign_id, kem_pk, reach, source, trusted, label";

/// Read one row into a [`PeerEntry`]. Every column is typed, so a row
/// that does not describe a whole key fails here rather than coming
/// back half-filled.
fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PeerEntry> {
    Ok(PeerEntry {
        sign_id: row.get::<_, DbPublicKey>(0)?.into(),
        kem_pk: row.get::<_, DbKemPublicKey>(1)?.into(),
        reach: row.get::<_, DbKeyReach>(2)?.into(),
        source: row.get::<_, DbKeySource>(3)?.into(),
        trusted: row.get(4)?,
        label: row.get(5)?,
    })
}

#[async_trait]
impl PeerStore for SqlitePeerStore {
    type Error = DatabaseError;

    async fn list(&self) -> Result<Vec<PeerEntry>, StoreError> {
        let conn = self.db.conn();
        let mut stmt = conn
            .prepare(&format!("SELECT {COLS} FROM peers ORDER BY rowid"))
            .map_err(backend)?;
        let rows = stmt
            .query_map([], read_row)
            .map_err(backend)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(backend)?;
        Ok(rows)
    }

    async fn upsert(&self, entry: PeerEntry) -> Result<(), StoreError> {
        let conn = self.db.conn();
        conn.execute(
            "INSERT INTO peers (sign_id, kem_pk, reach, source, trusted, label)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(sign_id) DO UPDATE SET
                 kem_pk = excluded.kem_pk,
                 reach = excluded.reach,
                 source = excluded.source,
                 trusted = excluded.trusted,
                 label = excluded.label",
            params![
                DbPublicKey::from(entry.sign_id),
                DbKemPublicKey::from(entry.kem_pk),
                DbKeyReach::from(entry.reach),
                DbKeySource::from(entry.source),
                entry.trusted,
                entry.label,
            ],
        )
        .map_err(backend)?;
        Ok(())
    }

    async fn remove(&self, sign_id: &PublicKey) -> Result<PeerEntry, StoreError> {
        let existing = self
            .get(sign_id)
            .await?
            .ok_or_else(|| PeerStoreError::NotFound(sign_id.to_hex()))?;
        let conn = self.db.conn();
        conn.execute(
            "DELETE FROM peers WHERE sign_id = ?1",
            params![DbPublicKey::from(*sign_id)],
        )
        .map_err(backend)?;
        Ok(existing)
    }

    async fn get(&self, sign_id: &PublicKey) -> Result<Option<PeerEntry>, StoreError> {
        let conn = self.db.conn();
        conn.query_row(
            &format!("SELECT {COLS} FROM peers WHERE sign_id = ?1"),
            params![DbPublicKey::from(*sign_id)],
            read_row,
        )
        .optional()
        .map_err(backend)
    }
}

fn backend(e: rusqlite::Error) -> StoreError {
    PeerStoreError::Backend(DatabaseError::Client(e))
}

#[cfg(test)]
mod tests {
    use zim_crypto::PrivateKey;
    use zim_did::{KeyReach, WebDid};

    use super::*;
    use crate::peers::KeySource;

    /// Bob as Alice records him after pairing: his own key, dialed.
    fn paired(key: &PrivateKey, label: &str) -> PeerEntry {
        PeerEntry {
            sign_id: key.public(),
            kem_pk: key.kem().public(),
            reach: KeyReach::Peer,
            source: KeySource::Peer,
            trusted: false,
            label: label.to_string(),
        }
    }

    fn bobs_account() -> WebDid {
        WebDid::parse("did:web:hub.example.com:u:bob").unwrap()
    }

    #[tokio::test]
    async fn alice_stores_bob_with_his_kem_key_in_one_write() {
        let store = SqlitePeerStore::in_memory().unwrap();
        let bob = PrivateKey::generate();

        // Alice pairs with Bob: his record arrives whole, key included.
        store.upsert(paired(&bob, "bob")).await.unwrap();
        let stored = store.get(&bob.public()).await.unwrap().unwrap();
        assert_eq!(stored, paired(&bob, "bob"));
        assert_eq!(store.labelled("bob").await.unwrap(), [stored]);

        // Writing him again replaces the record: one row per key.
        let mut trusted = paired(&bob, "bobby");
        trusted.trusted = true;
        store.upsert(trusted.clone()).await.unwrap();
        assert_eq!(store.list().await.unwrap(), [trusted]);
    }

    #[tokio::test]
    async fn bobs_account_is_the_keys_resolved_from_his_did() {
        let store = SqlitePeerStore::in_memory().unwrap();
        let hub = PrivateKey::generate().public();
        let browser = PrivateKey::generate();
        let laptop = PrivateKey::generate();
        let carol = PrivateKey::generate();
        let resolved = |key: &PrivateKey, reach| PeerEntry {
            reach,
            source: KeySource::Resolved {
                did: bobs_account(),
            },
            ..paired(key, "bob")
        };

        // Bob's account resolved to a browser key behind his hub and a
        // laptop that is dialed. Carol is just a paired peer.
        let relay = KeyReach::Relay { peer: hub };
        store.upsert(resolved(&browser, relay)).await.unwrap();
        store
            .upsert(resolved(&laptop, KeyReach::Peer))
            .await
            .unwrap();
        store.upsert(paired(&carol, "carol")).await.unwrap();

        // Each key keeps its own reach and says where it came from.
        let account = store.resolved_from(&bobs_account()).await.unwrap();
        assert_eq!(
            account,
            [resolved(&browser, relay), resolved(&laptop, KeyReach::Peer)]
        );

        // A push from either key, or from the hub the browser key is
        // reached through, is someone Alice knows.
        assert!(store.knows(&laptop.public()).await.unwrap());
        assert!(store.knows(&browser.public()).await.unwrap());
        assert!(store.knows(&hub).await.unwrap());
        assert!(!store.knows(&PrivateKey::generate().public()).await.unwrap());

        // Removing the account drops every key resolved from it, and
        // nobody else.
        let dropped = store.remove_resolved(&bobs_account()).await.unwrap();
        assert_eq!(dropped.len(), 2);
        assert_eq!(store.list().await.unwrap(), [paired(&carol, "carol")]);
        assert!(!store.knows(&hub).await.unwrap());
    }

    #[tokio::test]
    async fn a_row_that_is_not_a_whole_key_fails_to_load() {
        // Alice has paired with Bob and holds his key.
        let store = SqlitePeerStore::in_memory().unwrap();
        let bob = PrivateKey::generate();
        store.upsert(paired(&bob, "bob")).await.unwrap();

        // Something truncates the stored KEM key, or scribbles over
        // the reach or the source. Bob does not come back as a peer
        // with a hole in him: the row is reported as broken.
        for corruption in [
            "UPDATE peers SET kem_pk = x'070707'",
            "UPDATE peers SET reach = 'web'",
            "UPDATE peers SET source = 'resolved:did:key:z6Mk'",
        ] {
            store.upsert(paired(&bob, "bob")).await.unwrap();
            store.db.conn().execute(corruption, []).unwrap();
            assert!(matches!(
                store.get(&bob.public()).await,
                Err(PeerStoreError::Backend(_))
            ));
            assert!(matches!(
                store.list().await,
                Err(PeerStoreError::Backend(_))
            ));
        }
    }

    #[tokio::test]
    async fn removing_a_key_returns_it_then_it_is_gone() {
        let store = SqlitePeerStore::in_memory().unwrap();
        let bob = PrivateKey::generate();
        store.upsert(paired(&bob, "gone")).await.unwrap();

        let removed = store.remove(&bob.public()).await.unwrap();
        assert_eq!(removed.label, "gone");
        assert!(store.get(&bob.public()).await.unwrap().is_none());
        assert!(matches!(
            store.remove(&bob.public()).await,
            Err(PeerStoreError::NotFound(_))
        ));
    }
}
