//! SQLite-backed [`PeerStore`] — the daemon's contacts address book.
//!
//! Lives in the same `log.sqlite` as the vault log (one DB, one
//! migration set; see [`crate::db`]). Replaces the old
//! `peers.toml`-backed store: a contact is a `nick → DID` row with a
//! `trusted` flag. Cheap to open standalone (the CLI does this for
//! `hub peers sync`) — opening runs migrations idempotently, so the
//! table exists whether or not the daemon has started.

use async_trait::async_trait;
use rusqlite::{params, OptionalExtension};
use zim_crypto::KemPublicKey;
use zim_did::Did;

use std::path::Path;

use crate::db::{Database, DatabaseError, DbKemPublicKey};
use crate::peers::{PeerEntry, PeerStore, PeerStoreError};

type StoreError = PeerStoreError<DatabaseError>;

#[derive(Debug, Clone)]
pub struct SqlitePeerStore {
    db: Database,
}

impl SqlitePeerStore {
    /// Open (and migrate) the contacts book at `path`. The daemon and
    /// the CLI both call this against the same `log.sqlite`; WAL mode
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

    /// Insert or replace a contact, stamping its `via` (the relay host it
    /// is reached through). The trait [`upsert`](PeerStore::upsert)
    /// delegates here with `via = None`; `hub peers sync` calls this
    /// directly with the hub for `kind = web` devices.
    ///
    /// `added_at` survives a re-add (the `ON CONFLICT` branch leaves it);
    /// `notes` is preserved when the new value is `NULL`. A DID already
    /// enrolled under a *different* nick trips the `did UNIQUE`
    /// constraint, surfacing as a backend error — one contact, one name.
    pub async fn upsert_via(
        &self,
        nick: &str,
        identity: Did,
        via: Option<Did>,
        trusted: bool,
        notes: Option<String>,
    ) -> Result<(), StoreError> {
        let now = chrono::Utc::now().timestamp();
        let did = identity.to_string();
        let via = via.map(|v| v.to_string());
        let conn = self.db.conn();
        conn.execute(
            "INSERT INTO contacts (nick, did, trusted, added_at, notes, via)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(nick) DO UPDATE SET
                 did = excluded.did,
                 trusted = excluded.trusted,
                 notes = COALESCE(excluded.notes, contacts.notes),
                 via = excluded.via,
                 kem_pk = CASE WHEN contacts.did = excluded.did
                               THEN contacts.kem_pk ELSE NULL END",
            params![nick, did, trusted, now, notes, via],
        )
        .map_err(backend)?;
        Ok(())
    }
}

/// Columns selected for every contact, in order — kept in one place so
/// the row mapper and the three `SELECT`s can't drift.
const COLS: &str = "nick, did, trusted, added_at, notes, via, kem_pk";

/// A raw contact row in `COLS` order: `(nick, did, trusted, added_at,
/// notes, via, kem_pk)`. Fed to [`row_to_entry`].
type ContactRow = (
    String,
    String,
    bool,
    i64,
    Option<String>,
    Option<String>,
    Option<DbKemPublicKey>,
);

/// Map a `(nick, did, trusted, added_at, notes, via, kem_pk)` row into a
/// [`PeerEntry`], parsing the stored DID strings back into
/// [`Identity`]s. A row whose DID/via no longer parses is a corrupt
/// write, surfaced as a backend error rather than silently skipped.
fn row_to_entry(
    (nick, did, trusted, added_at, notes, via, kem_pk): ContactRow,
) -> Result<PeerEntry, StoreError> {
    let parse = |s: &str| -> Result<Did, StoreError> {
        Did::parse(s).map_err(|e| {
            PeerStoreError::Backend(DatabaseError::Deserialize(anyhow::anyhow!(
                "contact `{nick}` has unparseable DID `{s}`: {e}"
            )))
        })
    };
    let identity = parse(&did)?;
    let via = via.as_deref().map(parse).transpose()?;
    Ok(PeerEntry {
        nick,
        identity,
        via,
        kem_pk: kem_pk.map(Into::into),
        trusted,
        added_at,
        notes,
    })
}

/// Read every column of a contact row into the tuple `row_to_entry`
/// wants. Shared by `list`, `get`, and `list_trusted`.
fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ContactRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
    ))
}

#[async_trait]
impl PeerStore for SqlitePeerStore {
    type Error = DatabaseError;

    async fn list(&self) -> Result<Vec<PeerEntry>, StoreError> {
        let conn = self.db.conn();
        let mut stmt = conn
            .prepare(&format!("SELECT {COLS} FROM contacts ORDER BY added_at"))
            .map_err(backend)?;
        let rows = stmt
            .query_map([], read_row)
            .map_err(backend)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(backend)?;
        rows.into_iter().map(row_to_entry).collect()
    }

    async fn get(&self, nick: &str) -> Result<Option<PeerEntry>, StoreError> {
        let conn = self.db.conn();
        let row = conn
            .query_row(
                &format!("SELECT {COLS} FROM contacts WHERE nick = ?1"),
                params![nick],
                read_row,
            )
            .optional()
            .map_err(backend)?;
        row.map(row_to_entry).transpose()
    }

    async fn upsert(
        &self,
        nick: &str,
        identity: Did,
        trusted: bool,
        notes: Option<String>,
    ) -> Result<(), StoreError> {
        // Direct contact (no relay). For a hosted (browser) contact, the
        // caller uses [`Self::upsert_via`] to stamp the hub.
        self.upsert_via(nick, identity, None, trusted, notes).await
    }

    async fn set_kem_pk(&self, identity: &Did, kem_pk: &KemPublicKey) -> Result<(), StoreError> {
        let conn = self.db.conn();
        let changed = conn
            .execute(
                "UPDATE contacts SET kem_pk = ?1 WHERE did = ?2",
                params![DbKemPublicKey::from(kem_pk.clone()), identity.to_string()],
            )
            .map_err(backend)?;
        if changed == 0 {
            return Err(PeerStoreError::NotFound(identity.to_string()));
        }
        Ok(())
    }

    async fn remove(&self, nick: &str) -> Result<PeerEntry, StoreError> {
        let existing = self
            .get(nick)
            .await?
            .ok_or_else(|| PeerStoreError::NotFound(nick.to_string()))?;
        let conn = self.db.conn();
        conn.execute("DELETE FROM contacts WHERE nick = ?1", params![nick])
            .map_err(backend)?;
        Ok(existing)
    }

    async fn set_trusted(&self, nick: &str, trusted: bool) -> Result<(), StoreError> {
        let conn = self.db.conn();
        let changed = conn
            .execute(
                "UPDATE contacts SET trusted = ?1 WHERE nick = ?2",
                params![trusted, nick],
            )
            .map_err(backend)?;
        if changed == 0 {
            return Err(PeerStoreError::NotFound(nick.to_string()));
        }
        Ok(())
    }

    async fn list_trusted(&self) -> Result<Vec<PeerEntry>, StoreError> {
        let conn = self.db.conn();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {COLS} FROM contacts WHERE trusted = 1 ORDER BY added_at"
            ))
            .map_err(backend)?;
        let rows = stmt
            .query_map([], read_row)
            .map_err(backend)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(backend)?;
        rows.into_iter().map(row_to_entry).collect()
    }
}

fn backend(e: rusqlite::Error) -> StoreError {
    PeerStoreError::Backend(DatabaseError::Client(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn did_key() -> Did {
        // A deterministic did:key for a fixed pubkey.
        let pk = zim_crypto::PrivateKey::generate().public();
        Did::from_key(&pk)
    }

    #[tokio::test]
    async fn upsert_then_get_roundtrips_and_preserves_added_at() {
        let store = SqlitePeerStore::in_memory().unwrap();
        let id = did_key();

        store
            .upsert("laptop", id.clone(), true, Some("my macbook".into()))
            .await
            .unwrap();
        let first = store.get("laptop").await.unwrap().unwrap();
        assert!(first.trusted);
        assert_eq!(first.identity, id);
        assert_eq!(first.notes.as_deref(), Some("my macbook"));

        // Re-add with notes=None: notes survive, added_at sticks, trust flips.
        store
            .upsert("laptop", id.clone(), false, None)
            .await
            .unwrap();
        let second = store.get("laptop").await.unwrap().unwrap();
        assert!(!second.trusted);
        assert_eq!(second.notes.as_deref(), Some("my macbook"));
        assert_eq!(second.added_at, first.added_at);
    }

    #[tokio::test]
    async fn upsert_via_roundtrips_the_relay_host() {
        let store = SqlitePeerStore::in_memory().unwrap();
        let browser = did_key();
        let hub = did_key();

        // A web device is reached via the hub.
        store
            .upsert_via("browser", browser.clone(), Some(hub.clone()), true, None)
            .await
            .unwrap();
        let entry = store.get("browser").await.unwrap().unwrap();
        assert_eq!(entry.identity, browser);
        assert_eq!(entry.via.as_ref(), Some(&hub), "via host round-trips");

        // A plain `upsert` (the trait path) is a direct contact — no via.
        store.upsert("daemon", did_key(), true, None).await.unwrap();
        assert!(store.get("daemon").await.unwrap().unwrap().via.is_none());

        // list_trusted carries via too.
        let trusted = store.list_trusted().await.unwrap();
        let b = trusted.iter().find(|e| e.nick == "browser").unwrap();
        assert_eq!(b.via.as_ref(), Some(&hub));
    }

    #[tokio::test]
    async fn alice_caches_bobs_kem_key_and_it_follows_his_identity_not_his_nick() {
        let store = SqlitePeerStore::in_memory().unwrap();
        let bob = zim_crypto::PrivateKey::generate();
        let bob_did = Did::from_key(&bob.public());

        // Alice adds Bob; she has not learned his KEM key yet.
        store
            .upsert("bob", bob_did.clone(), false, None)
            .await
            .unwrap();
        assert_eq!(store.get("bob").await.unwrap().unwrap().kem_pk, None);

        // She fetches and verifies it, then caches it.
        let kem_pk = bob.kem().public();
        store.set_kem_pk(&bob_did, &kem_pk).await.unwrap();
        assert_eq!(
            store.get("bob").await.unwrap().unwrap().kem_pk,
            Some(kem_pk.clone())
        );

        // Re-adding the same Bob (e.g. to trust him) keeps the cached key…
        store
            .upsert("bob", bob_did.clone(), true, None)
            .await
            .unwrap();
        let trusted = store.list_trusted().await.unwrap();
        assert_eq!(trusted[0].kem_pk, Some(kem_pk));

        // …but pointing the nick at a different identity drops it: the
        // key was Bob's, not the nick's.
        store.upsert("bob", did_key(), true, None).await.unwrap();
        assert_eq!(store.get("bob").await.unwrap().unwrap().kem_pk, None);

        // And a key for someone Alice never added has nowhere to go.
        assert!(matches!(
            store.set_kem_pk(&did_key(), &bob.kem().public()).await,
            Err(PeerStoreError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn a_contact_whose_stored_kem_key_is_corrupt_fails_to_load() {
        // Alice has paired with Bob and holds his key.
        let store = SqlitePeerStore::in_memory().unwrap();
        let bob = zim_crypto::PrivateKey::generate();
        let bob_did = Did::from_key(&bob.public());
        store
            .upsert("bob", bob_did.clone(), false, None)
            .await
            .unwrap();
        store
            .set_kem_pk(&bob_did, &bob.kem().public())
            .await
            .unwrap();

        // Something truncates the stored key.
        store
            .db
            .conn()
            .execute(
                "UPDATE contacts SET kem_pk = ?1 WHERE nick = 'bob'",
                params![vec![7u8; 12]],
            )
            .unwrap();

        // Bob does not come back as a contact with no key, which would
        // read as "pair again": the row is reported as broken.
        assert!(matches!(
            store.get("bob").await,
            Err(PeerStoreError::Backend(_))
        ));
        assert!(matches!(
            store.list().await,
            Err(PeerStoreError::Backend(_))
        ));
    }

    #[tokio::test]
    async fn set_trusted_and_list_trusted_filter() {
        let store = SqlitePeerStore::in_memory().unwrap();
        store.upsert("a", did_key(), false, None).await.unwrap();
        store.upsert("b", did_key(), true, None).await.unwrap();

        assert_eq!(store.list_trusted().await.unwrap().len(), 1);
        store.set_trusted("a", true).await.unwrap();
        assert_eq!(store.list_trusted().await.unwrap().len(), 2);

        assert!(matches!(
            store.set_trusted("missing", true).await,
            Err(PeerStoreError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn remove_returns_entry_then_absent() {
        let store = SqlitePeerStore::in_memory().unwrap();
        store.upsert("gone", did_key(), false, None).await.unwrap();
        let removed = store.remove("gone").await.unwrap();
        assert_eq!(removed.nick, "gone");
        assert!(store.get("gone").await.unwrap().is_none());
        assert!(matches!(
            store.remove("gone").await,
            Err(PeerStoreError::NotFound(_))
        ));
    }
}
