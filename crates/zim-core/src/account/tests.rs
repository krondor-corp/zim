//! Bob's web key keeps its vault list on a hub that cannot read it.

use std::sync::{Arc, Mutex};

use super::*;
use crate::linked_data::{Hash, Link};

/// The hub's side: one index slot and an inbox, opaque bytes only.
#[derive(Debug, Clone, Default)]
struct MemStore {
    index: Arc<Mutex<Option<StoredIndex>>>,
    inbox: Arc<Mutex<Vec<StoredInvite>>>,
    /// Lose the next N compare-and-swaps, as if another tab wrote.
    lose: Arc<Mutex<usize>>,
}

impl MemStore {
    fn drop_invite(&self, blob: Vec<u8>) {
        let mut inbox = self.inbox.lock().unwrap();
        let id = format!("invite-{}", inbox.len());
        inbox.push(StoredInvite { id, blob });
    }
}

#[async_trait]
impl AccountStore for MemStore {
    type Error = String;

    async fn load_index(&self) -> Result<Option<StoredIndex>, String> {
        Ok(self.index.lock().unwrap().clone())
    }

    async fn store_index(&self, replaces: u64, blob: Vec<u8>) -> Result<bool, String> {
        let mut lose = self.lose.lock().unwrap();
        if *lose > 0 {
            *lose -= 1;
            return Ok(false);
        }
        let mut index = self.index.lock().unwrap();
        let current = index.as_ref().map_or(0, |i| i.version);
        if current != replaces {
            return Ok(false);
        }
        *index = Some(StoredIndex {
            version: current + 1,
            blob,
        });
        Ok(true)
    }

    async fn invites(&self) -> Result<Vec<StoredInvite>, String> {
        Ok(self.inbox.lock().unwrap().clone())
    }

    async fn dismiss_invite(&self, id: &str) -> Result<(), String> {
        self.inbox.lock().unwrap().retain(|i| i.id != id);
        Ok(())
    }
}

fn vault(name: &[u8]) -> VaultId {
    VaultId::from_hash(Hash::new(name))
}

#[tokio::test]
async fn bob_names_a_vault_and_finds_it_again_from_another_browser() {
    let hub = MemStore::default();
    let bob = PrivateKey::generate();
    let notes = vault(b"notes");

    // Bob creates a vault in one browser.
    let laptop = Account::new(hub.clone(), bob.clone());
    assert!(laptop.index().await.unwrap().vaults().is_empty());
    laptop
        .update(|index| index.add(notes, "notes".into()))
        .await
        .unwrap();

    // The same web key in another browser sees it, and records the
    // head it validated.
    let phone = Account::new(hub.clone(), bob.clone());
    let head = Head::new(Link::default(), 3);
    phone
        .update(|index| index.set_anchor(notes, head.clone()))
        .await
        .unwrap();
    phone
        .update(|index| index.set_label(notes, "work notes".into()))
        .await
        .unwrap();

    let entry = laptop.index().await.unwrap().get(notes).cloned().unwrap();
    assert_eq!(entry.label, "work notes");
    assert_eq!(entry.anchor, Some(head));

    // The hub holds bytes that open for nobody else.
    let stored = hub.index.lock().unwrap().clone().unwrap();
    assert!(AccountIndex::open(&stored.blob, &PrivateKey::generate()).is_err());
}

#[tokio::test]
async fn alice_invites_bob_and_the_vault_shows_up_in_his_list() {
    let hub = MemStore::default();
    let bob = PrivateKey::generate();
    let shared = vault(b"shared");

    // Alice added Bob's web key to her vault and drops him an invite.
    let invite = Invite {
        vault_id: shared,
        label: "trip plans".into(),
    };
    hub.drop_invite(invite.seal(&bob.kem().public()).unwrap());
    // Mallory drops something sealed to the wrong key, and plain junk.
    hub.drop_invite(invite.seal(&PrivateKey::generate().kem().public()).unwrap());
    hub.drop_invite(b"junk".to_vec());

    let account = Account::new(hub.clone(), bob);
    let index = account.accept_invites().await.unwrap();

    // The vault is listed under Alice's suggested name, not yet opened.
    let entry = index.get(shared).unwrap();
    assert_eq!(entry.label, "trip plans");
    assert_eq!(entry.anchor, None);
    assert_eq!(index.vaults().len(), 1);
    // The inbox is empty again.
    assert!(hub.inbox.lock().unwrap().is_empty());

    // A second invite for a vault Bob already has does not rename it.
    hub.drop_invite(
        Invite {
            vault_id: shared,
            label: "something else".into(),
        }
        .seal(&account.key.kem().public())
        .unwrap(),
    );
    let index = account.accept_invites().await.unwrap();
    assert_eq!(index.get(shared).unwrap().label, "trip plans");
}

#[tokio::test]
async fn two_tabs_racing_for_the_index_both_land() {
    let hub = MemStore::default();
    let bob = PrivateKey::generate();
    let account = Account::new(hub.clone(), bob);

    account
        .update(|index| index.add(vault(b"a"), "a".into()))
        .await
        .unwrap();

    // The next write loses its race once, reloads, and goes through.
    *hub.lose.lock().unwrap() = 1;
    let index = account
        .update(|index| index.add(vault(b"b"), "b".into()))
        .await
        .unwrap();
    assert_eq!(index.vaults().len(), 2);
    assert_eq!(account.index().await.unwrap().vaults().len(), 2);

    // A writer that never wins gives up instead of spinning.
    *hub.lose.lock().unwrap() = usize::MAX;
    let result = account
        .update(|index| index.add(vault(b"c"), "c".into()))
        .await;
    assert!(matches!(result, Err(AccountError::Contended)));
}

#[tokio::test]
async fn an_index_written_under_another_key_is_reported_not_overwritten() {
    let hub = MemStore::default();
    let old = Account::new(hub.clone(), PrivateKey::generate());
    old.update(|index| index.add(vault(b"a"), "a".into()))
        .await
        .unwrap();

    let new = Account::new(hub.clone(), PrivateKey::generate());
    assert!(matches!(new.index().await, Err(AccountError::Unreadable)));
    let result = new.update(|index| index.add(vault(b"b"), "b".into())).await;
    assert!(matches!(result, Err(AccountError::Unreadable)));
}
