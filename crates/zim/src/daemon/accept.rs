//! Daemon inbound acceptance policy.
//!
//! Implements [`zim_peer::AcceptPolicy`] against the daemon's contacts
//! book. A push about a vault we already mirror is always accepted (the
//! sender passed the chain-validity check at our last sync); a push
//! about a **new** vault is accepted only when the sender is someone we
//! know. The recipient is trivially ourselves, so it isn't checked —
//! that distinction matters for the hub, not a single-identity daemon.

use async_trait::async_trait;
use zim_crypto::PublicKey;
use zim_peer::{AcceptPolicy, IncomingSync, PeerStore, SqlitePeerStore};

pub struct ContactsAcceptPolicy {
    contacts: SqlitePeerStore,
}

impl ContactsAcceptPolicy {
    pub fn new(contacts: SqlitePeerStore) -> Self {
        Self { contacts }
    }

    /// Whether `sender` is in our peer book: a key we paired with, a
    /// key of an account we added, or the hub a stored key is reached
    /// through (`zim hub login` also records the hub's own key). This
    /// reads stored keys and never touches the network, however many
    /// pushes arrive.
    async fn knows(&self, sender: &PublicKey) -> bool {
        match self.contacts.knows(sender).await {
            Ok(known) => known,
            Err(e) => {
                tracing::warn!(sender = %sender.to_hex(), "contacts knows() failed: {e}");
                false
            }
        }
    }
}

#[async_trait]
impl AcceptPolicy for ContactsAcceptPolicy {
    async fn accept_blob(&self, sender: &PublicKey) -> bool {
        // Serve blobs only to contacts (DID-aware — a hosted contact
        // matches via the hub its key is reached through too). Known limitation: a
        // co-shareholder we never added to the book is denied here and
        // falls back to fetching from the author or the hub — the
        // download path tries every provider and tolerates refusals.
        let accepted = self.knows(sender).await;
        if !accepted {
            tracing::info!(
                sender = %sender.to_hex(),
                "blob fetch refused (sender not in contacts)"
            );
        }
        accepted
    }

    async fn accept_sync(&self, sync: &IncomingSync) -> bool {
        // A vault we already hold fast-forwards unconditionally.
        if sync.known_vault {
            return true;
        }
        let accepted = self.knows(&sync.sender).await;
        if !accepted {
            tracing::info!(
                sender = %sync.sender.to_hex(),
                vault_id = %sync.vault_id,
                "new-vault push dropped (sender not in contacts)"
            );
        }
        accepted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zim_crypto::PrivateKey;
    use zim_did::{KeyReach, WebDid};
    use zim_peer::{KeySource, PeerEntry};

    fn vault_id() -> zim_core::vault::VaultId {
        zim_core::vault::VaultId::from_hash(zim_core::linked_data::Hash::new(&[1u8; 32]))
    }

    fn sync(sender: PublicKey, known_vault: bool) -> IncomingSync {
        IncomingSync {
            sender,
            recipient: sender,
            vault_id: vault_id(),
            known_vault,
        }
    }

    fn key(owner: &PrivateKey, source: KeySource, reach: KeyReach) -> PeerEntry {
        PeerEntry {
            sign_id: owner.public(),
            kem_pk: owner.kem().public(),
            reach,
            source,
            trusted: false,
            label: "friend".into(),
        }
    }

    #[tokio::test]
    async fn known_vault_is_accepted_even_from_a_stranger() {
        let policy = ContactsAcceptPolicy::new(SqlitePeerStore::in_memory().unwrap());
        let stranger = PrivateKey::generate().public();
        assert!(policy.accept_sync(&sync(stranger, true)).await);
    }

    #[tokio::test]
    async fn new_vault_accepts_a_known_peer_rejects_a_stranger() {
        let peers = SqlitePeerStore::in_memory().unwrap();
        let friend = PrivateKey::generate();
        peers
            .upsert(key(&friend, KeySource::Peer, KeyReach::Peer))
            .await
            .unwrap();
        let policy = ContactsAcceptPolicy::new(peers);

        assert!(
            policy.accept_sync(&sync(friend.public(), false)).await,
            "a known peer bootstraps a new vault"
        );
        let stranger = PrivateKey::generate().public();
        assert!(
            !policy.accept_sync(&sync(stranger, false)).await,
            "a stranger is dropped"
        );
    }

    #[tokio::test]
    async fn bobs_hub_pushes_a_new_vault_and_alice_accepts_from_her_stored_keys() {
        // Alice added Bob's account; it was resolved and stored then.
        // The policy holds no resolver: there is nothing to ask.
        let peers = SqlitePeerStore::in_memory().unwrap();
        let hub = PrivateKey::generate().public();
        let browser = PrivateKey::generate();
        let laptop = PrivateKey::generate();
        let bob = KeySource::Resolved {
            did: WebDid::parse("did:web:hub.example.com:u:bob").unwrap(),
        };
        let relayed = key(&browser, bob.clone(), KeyReach::Relay { peer: hub });
        peers.upsert(relayed).await.unwrap();
        peers
            .upsert(key(&laptop, bob, KeyReach::Peer))
            .await
            .unwrap();
        let policy = ContactsAcceptPolicy::new(peers);

        // A push from Bob's laptop, or from the hub his browser key is
        // reached through.
        assert!(policy.accept_sync(&sync(laptop.public(), false)).await);
        assert!(policy.accept_sync(&sync(hub, false)).await);
    }
}
