//! Hub inbound acceptance policy.
//!
//! The hub holds ciphertext for its tenants. A push tells it who sent
//! it and which vault it is for, and nothing else: who the vault's
//! members are is in the encrypted roster, which the hub cannot read.
//! So the hub gates on the **sender** alone, against its `user_peers`
//! registry (a different "peer book" from the daemon's contacts):
//!
//! - **sender ∈ enrolled devices** — the pusher is a device enrolled
//!   to this hub, by any user.
//!
//! Or, for a vault published through the gateway: the sender is a device
//! of a user who published it. That is a service policy of the gateway,
//! stated separately so it holds whatever the general rule becomes; it
//! does not make the hub a member of the vault or a party to validation.
//!
//! Accepting a push means storing what it leads to. The hub never
//! judges a chain — it keeps no per-vault list of members or of peers
//! to forward to, and leaves validity to members.

use async_trait::async_trait;
use zim_crypto::PublicKey;
use zim_peer::{AcceptPolicy, IncomingSync};

use crate::database::models::{UserPeer, VaultMirror};
use crate::database::Database;

pub struct HubAcceptPolicy {
    db: Database,
}

impl HubAcceptPolicy {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    /// Whether `pk` is a device the hub controls/hosts (enrolled in
    /// `user_peers`, any user). A lookup failure is treated as "no".
    async fn enrolled(&self, pk: &PublicKey) -> bool {
        match UserPeer::find_by_pubkey(pk, &self.db).await {
            Ok(found) => found.is_some(),
            Err(e) => {
                tracing::warn!(pubkey = %pk.to_hex(), "user_peers lookup failed: {e}");
                false
            }
        }
    }
}

impl HubAcceptPolicy {
    /// Whether the sender's owner published this vault through the
    /// gateway. A lookup failure is treated as "no".
    async fn published_by(&self, sync: &IncomingSync) -> bool {
        match VaultMirror::published_by_device(sync.vault_id, &sync.sender, &self.db).await {
            Ok(published) => published,
            Err(e) => {
                tracing::warn!(vault_id = %sync.vault_id, "vault_mirrors lookup failed: {e}");
                false
            }
        }
    }
}

#[async_trait]
impl AcceptPolicy for HubAcceptPolicy {
    async fn accept_blob(&self, sender: &PublicKey) -> bool {
        // Ciphertext blobs are served only to enrolled devices (any
        // user) — the mirror is for its tenants, not the open internet.
        self.enrolled(sender).await
    }

    async fn accept_sync(&self, sync: &IncomingSync) -> bool {
        let sender_ok = self.enrolled(&sync.sender).await;
        let accepted = sender_ok || self.published_by(sync).await;
        if !accepted {
            tracing::info!(
                sender = %sync.sender.to_hex(),
                vault_id = %sync.vault_id,
                "hub dropped push (sender not enrolled)"
            );
        }
        accepted
    }
}

#[cfg(test)]
mod tests {
    use zim_core::linked_data::Hash;
    use zim_core::vault::VaultId;
    use zim_crypto::PrivateKey;

    use super::*;
    use crate::test_fixtures::{enroll_daemon, enroll_web_key, user};

    fn push(sender: PublicKey, known_vault: bool) -> IncomingSync {
        IncomingSync {
            sender,
            vault_id: VaultId::from_hash(Hash::new(b"bob's notes")),
            known_vault,
        }
    }

    #[tokio::test]
    async fn the_hub_stores_a_push_from_any_enrolled_device_and_none_from_a_stranger() {
        let db = Database::in_memory().await;
        let alice = user(&db, "alice").await;
        let alices_laptop = enroll_daemon(&db, &alice).await;
        let policy = HubAcceptPolicy::new(db);

        // Alice's laptop pushes a vault the hub has never seen. The hub
        // has no way to know whose vault it is, or who it is for: the
        // sender being enrolled is all it asks.
        assert!(policy.accept_sync(&push(alices_laptop, false)).await);
        assert!(policy.accept_sync(&push(alices_laptop, true)).await);

        // Mallory's daemon is enrolled nowhere. Even for a vault the hub
        // already holds, her push is dropped.
        let mallory = PrivateKey::generate().public();
        assert!(!policy.accept_sync(&push(mallory, false)).await);
        assert!(!policy.accept_sync(&push(mallory, true)).await);
    }

    #[tokio::test]
    async fn ciphertext_blobs_go_to_enrolled_devices_of_any_kind() {
        let db = Database::in_memory().await;
        let alice = user(&db, "alice").await;
        let bob = user(&db, "bob").await;
        let alices_laptop = enroll_daemon(&db, &alice).await;
        let bobs_browser = enroll_web_key(&db, &bob).await;
        let policy = HubAcceptPolicy::new(db);

        assert!(policy.accept_blob(&alices_laptop).await);
        assert!(policy.accept_blob(&bobs_browser).await);
        assert!(!policy.accept_blob(&PrivateKey::generate().public()).await);
    }
}
