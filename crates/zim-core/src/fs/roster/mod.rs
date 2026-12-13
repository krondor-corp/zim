//! The [`Roster`]: who is in a vault and who else holds it.
//!
//! - **Members** can read and write. Each is an Ed25519 identity
//!   (`sign_id`) paired with the X-Wing key (`kem_pk`) the root ratchet
//!   is sealed to — kept here so revocation can re-seal to everyone
//!   remaining without resolving anybody again.
//! - **Sync peers** hold the vault's ciphertext without being members:
//!   hubs and mirrors. Members push to and pull from them. They cannot
//!   read anything and are not consulted for validation.
//!
//! The roster is encrypted inside the manifest (see
//! [`Manifest`](super::Manifest)); only members ever see one.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use zim_crypto::{KemPublicKey, PublicKey};

/// One member: its signing identity and the key shares are sealed to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub sign_id: PublicKey,
    pub kem_pk: KemPublicKey,
}

/// A vault's members and sync peers. Serialized as two sorted lists.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "RosterWire", into = "RosterWire")]
pub struct Roster {
    members: BTreeMap<PublicKey, KemPublicKey>,
    sync: BTreeSet<PublicKey>,
}

#[derive(Serialize, Deserialize)]
struct RosterWire {
    members: Vec<Member>,
    sync: Vec<PublicKey>,
}

impl From<RosterWire> for Roster {
    fn from(wire: RosterWire) -> Self {
        Self {
            members: wire
                .members
                .into_iter()
                .map(|m| (m.sign_id, m.kem_pk))
                .collect(),
            sync: wire.sync.into_iter().collect(),
        }
    }
}

impl From<Roster> for RosterWire {
    fn from(roster: Roster) -> Self {
        Self {
            members: roster.members().collect(),
            sync: roster.sync.into_iter().collect(),
        }
    }
}

impl Roster {
    pub fn new() -> Self {
        Self::default()
    }

    /// Members, in `sign_id` order.
    pub fn members(&self) -> impl Iterator<Item = Member> + '_ {
        self.members.iter().map(|(sign_id, kem_pk)| Member {
            sign_id: *sign_id,
            kem_pk: kem_pk.clone(),
        })
    }

    pub fn member_ids(&self) -> impl Iterator<Item = &PublicKey> {
        self.members.keys()
    }

    pub fn is_member(&self, sign_id: &PublicKey) -> bool {
        self.members.contains_key(sign_id)
    }

    pub fn kem_pk(&self, sign_id: &PublicKey) -> Option<&KemPublicKey> {
        self.members.get(sign_id)
    }

    /// Add (or re-key) a member. Returns whether it is new.
    pub fn add_member(&mut self, sign_id: PublicKey, kem_pk: KemPublicKey) -> bool {
        self.members.insert(sign_id, kem_pk).is_none()
    }

    /// Returns whether `sign_id` was a member.
    pub fn remove_member(&mut self, sign_id: &PublicKey) -> bool {
        self.members.remove(sign_id).is_some()
    }

    /// Sync peers, in key order.
    pub fn sync(&self) -> impl Iterator<Item = &PublicKey> {
        self.sync.iter()
    }

    /// Returns whether `node_id` is new.
    pub fn add_sync(&mut self, node_id: PublicKey) -> bool {
        self.sync.insert(node_id)
    }

    /// Returns whether `node_id` was a sync peer.
    pub fn remove_sync(&mut self, node_id: &PublicKey) -> bool {
        self.sync.remove(node_id)
    }

    pub fn is_sync(&self, node_id: &PublicKey) -> bool {
        self.sync.contains(node_id)
    }

    /// Everyone to push a new head to and pull from: every sync peer
    /// and every member, minus `me`, each once. A member with no
    /// endpoint (a web key) is included — the roster does not record
    /// which kind a member is, and a push to it simply fails.
    pub fn peers(&self, me: &PublicKey) -> Vec<PublicKey> {
        let all: BTreeSet<&PublicKey> = self.sync.iter().chain(self.members.keys()).collect();
        all.into_iter().filter(|p| *p != me).copied().collect()
    }

    /// Members present in `self` but gone from `next` — who a manifest
    /// carrying `next` removed, given `self` was the roster before it.
    pub fn removed_in(&self, next: &Roster) -> Vec<PublicKey> {
        self.members
            .keys()
            .filter(|id| !next.is_member(id))
            .copied()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use zim_crypto::PrivateKey;

    use super::*;
    use crate::linked_data::BlockEncoded;

    fn member(roster: &mut Roster, key: &PrivateKey) {
        roster.add_member(key.public(), key.kem().public());
    }

    #[test]
    fn alice_pushes_to_the_hub_and_to_bob_but_never_to_herself() {
        let alice = PrivateKey::generate();
        let bob = PrivateKey::generate();
        let hub = PrivateKey::generate().public();

        let mut roster = Roster::new();
        member(&mut roster, &alice);
        member(&mut roster, &bob);
        roster.add_sync(hub);

        let peers = roster.peers(&alice.public());
        assert_eq!(peers.len(), 2);
        assert!(peers.contains(&bob.public()) && peers.contains(&hub));
        assert!(!peers.contains(&alice.public()));

        // The hub holds the vault but is no member of it.
        assert!(!roster.is_member(&hub));
        assert_eq!(roster.sync().collect::<Vec<_>>(), vec![&hub]);
    }

    #[test]
    fn removing_mallory_shows_up_as_a_removal_between_two_rosters() {
        let alice = PrivateKey::generate();
        let mallory = PrivateKey::generate();
        let mut before = Roster::new();
        member(&mut before, &alice);
        member(&mut before, &mallory);

        let mut after = before.clone();
        assert!(after.remove_member(&mallory.public()));
        assert!(!after.remove_member(&mallory.public()), "already gone");

        assert_eq!(before.removed_in(&after), vec![mallory.public()]);
        assert!(
            after.removed_in(&before).is_empty(),
            "an add is not a removal"
        );
        assert_eq!(after.kem_pk(&alice.public()), Some(&alice.kem().public()));
    }

    #[test]
    fn a_roster_encodes_the_same_bytes_whatever_order_it_was_built_in() {
        let alice = PrivateKey::generate();
        let bob = PrivateKey::generate();
        let hub = PrivateKey::generate().public();

        let mut one = Roster::new();
        member(&mut one, &alice);
        member(&mut one, &bob);
        one.add_sync(hub);
        let mut other = Roster::new();
        other.add_sync(hub);
        member(&mut other, &bob);
        member(&mut other, &alice);

        let bytes = one.encode().unwrap();
        assert_eq!(bytes, other.encode().unwrap());
        assert_eq!(Roster::decode(&bytes).unwrap(), one);
    }
}
