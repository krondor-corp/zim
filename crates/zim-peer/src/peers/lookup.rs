//! Finding the keys behind a DID: the local store first, the hub only
//! for an account never seen before.
//!
//! The store answers without the network. Only a `did:web` with no
//! stored keys is resolved, and what it resolved to is stored before
//! it is used — the next lookup is local. An account's relayed key is
//! pinned by that first resolution: [`write_account`] refuses a later
//! resolution that names a different one, and writes nothing.

use std::fmt::{Debug, Display};

use zim_did::{
    resolve_members, Did, DidResolver, ResolveError, ResolvedMember, ResolvedMembers, WebDid,
};

use super::{KeySource, PeerEntry, PeerStore, PeerStoreError};

#[derive(Debug, thiserror::Error)]
pub enum PeerLookupError<E: Display + Debug> {
    /// A device's key agreement key comes from pairing; a bare
    /// `did:key` that was never paired has none to find.
    #[error(
        "{0} is not one of your peers: pair with this peer first \
         (`zim peers add <nick> {0}`), then share by its nick"
    )]
    NotPaired(String),
    #[error("{0} is neither a did:key nor a did:web")]
    Unsupported(String),
    #[error(transparent)]
    Resolve(#[from] ResolveError),
    /// One account's document lists a key the book already holds as
    /// another account's. Taking it would let the second account move
    /// the first one's keys.
    #[error("{did} lists key {key}, which is already a key of {held_by}")]
    KeyOfAnotherAccount {
        did: String,
        key: String,
        held_by: String,
    },
    #[error("peers: {0}")]
    Store(PeerStoreError<E>),
}

/// The keys `did` names, each with its KEM key and reach.
///
/// 1. The local store. No network.
/// 2. Only if nothing is stored, and only for a `did:web`: resolve it,
///    store what it resolved to (labelled with its DID, untrusted), and
///    return that.
///
/// A `did:key` that is not in the store is
/// [`PeerLookupError::NotPaired`].
pub async fn keys_for<S, R>(
    store: &S,
    resolver: &R,
    did: &Did,
) -> Result<Vec<PeerEntry>, PeerLookupError<S::Error>>
where
    S: PeerStore,
    R: DidResolver + ?Sized,
{
    if let Some(key) = did.pubkey() {
        let stored = store.get(&key).await.map_err(PeerLookupError::Store)?;
        return stored
            .map(|entry| vec![entry])
            .ok_or_else(|| PeerLookupError::NotPaired(did.to_string()));
    }
    let account =
        WebDid::try_from(did.clone()).map_err(|_| PeerLookupError::Unsupported(did.to_string()))?;
    let stored = store
        .resolved_from(&account)
        .await
        .map_err(PeerLookupError::Store)?;
    if !stored.is_empty() {
        return Ok(stored);
    }
    refresh_account(store, resolver, &account, account.as_str(), false).await
}

/// Resolve the account `did` now and store what it resolved to.
///
/// This is the explicit path: adding an account, or adding it again to
/// pick up the dialed keys it has gained or lost. See
/// [`write_account`] for what is checked before anything is written.
pub async fn refresh_account<S, R>(
    store: &S,
    resolver: &R,
    did: &WebDid,
    label: &str,
    trusted: bool,
) -> Result<Vec<PeerEntry>, PeerLookupError<S::Error>>
where
    S: PeerStore,
    R: DidResolver + ?Sized,
{
    let resolved = resolve_members(did, resolver).await?;
    write_account(store, did, resolved, |_| label.to_string(), trusted).await
}

/// Store `resolved` as the keys of the account `did`: every key
/// written as `Resolved { did }` with its own reach, and every key
/// the account no longer lists removed. `label` names each key.
///
/// Both checks run before the first write, so a refusal leaves the
/// book exactly as it was:
///
/// - The relayed key is pinned and never rotates. If the book holds
///   one for `did` and `resolved` names another (or none), this is
///   [`ResolveError::WebKeyChanged`]. The only way past is removing
///   the account and adding it again.
/// - A key already held as another account's is not taken over.
pub async fn write_account<S: PeerStore>(
    store: &S,
    did: &WebDid,
    resolved: ResolvedMembers,
    label: impl Fn(&ResolvedMember) -> String,
    trusted: bool,
) -> Result<Vec<PeerEntry>, PeerLookupError<S::Error>> {
    let stored = store
        .resolved_from(did)
        .await
        .map_err(PeerLookupError::Store)?;
    let pinned = stored
        .iter()
        .find(|entry| entry.reach.relay().is_some())
        .map(|entry| entry.sign_id);
    resolved.check_pinned(did, pinned)?;

    for member in &resolved.members {
        let held = store
            .get(&member.sign_id)
            .await
            .map_err(PeerLookupError::Store)?;
        if let Some(other) = held.as_ref().and_then(PeerEntry::account) {
            if other != did {
                return Err(PeerLookupError::KeyOfAnotherAccount {
                    did: did.to_string(),
                    key: member.sign_id.to_hex(),
                    held_by: other.to_string(),
                });
            }
        }
    }

    for gone in stored
        .iter()
        .filter(|entry| resolved.members.iter().all(|m| m.sign_id != entry.sign_id))
    {
        store
            .remove(&gone.sign_id)
            .await
            .map_err(PeerLookupError::Store)?;
    }
    let mut written = Vec::with_capacity(resolved.members.len());
    for member in resolved.members {
        let label = label(&member);
        let entry = PeerEntry {
            sign_id: member.sign_id,
            kem_pk: member.kem_pk,
            reach: member.reach,
            source: KeySource::Resolved { did: did.clone() },
            trusted,
            label,
        };
        store
            .upsert(entry.clone())
            .await
            .map_err(PeerLookupError::Store)?;
        written.push(entry);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use zim_crypto::{PrivateKey, PublicKey};
    use zim_did::{DidDocument, KeyReach, StaticResolver};

    use super::*;
    use crate::peers::SqlitePeerStore;

    const BOB: &str = "did:web:hub.example.com:u:bob";
    const MALLORY: &str = "did:web:hub.example.com:u:mallory";

    fn bob() -> WebDid {
        WebDid::parse(BOB).unwrap()
    }

    /// A hub serving one account document: `relayed` behind `hub`, and
    /// `dialed` reached directly.
    fn hub_serving(
        account: &str,
        hub: PublicKey,
        relayed: &PrivateKey,
        dialed: &[&PrivateKey],
    ) -> StaticResolver {
        let key = |key: &PrivateKey, reach| (key.public(), key.signed_kem_key(), reach);
        let mut keys = vec![key(relayed, KeyReach::Relay { peer: hub })];
        keys.extend(dialed.iter().map(|d| key(d, KeyReach::Peer)));
        let doc = DidDocument::new(Did::parse(account).unwrap(), keys).unwrap();
        StaticResolver::new(HashMap::from([(account.to_string(), doc)]))
    }

    /// A hub that answers nothing.
    fn hub_down() -> StaticResolver {
        StaticResolver::default()
    }

    fn sign_ids(keys: &[PeerEntry]) -> Vec<PublicKey> {
        keys.iter().map(|k| k.sign_id).collect()
    }

    #[tokio::test]
    async fn alice_shares_to_bob_from_the_store_with_the_hub_down() {
        let alice = SqlitePeerStore::in_memory().unwrap();
        let hub = PrivateKey::generate().public();
        let browser = PrivateKey::generate();
        let laptop = PrivateKey::generate();

        // The first time Alice shares with Bob, his account is not in
        // her book: it is resolved through the hub and stored, one row
        // per key, each saying where it came from and how to reach it.
        let online = hub_serving(BOB, hub, &browser, &[&laptop]);
        let first = keys_for(&alice, &online, bob().as_did()).await.unwrap();
        assert_eq!(sign_ids(&first), [browser.public(), laptop.public()]);
        assert_eq!(first[0].reach, KeyReach::Relay { peer: hub });
        assert_eq!(first[0].kem_pk, browser.kem().public());
        assert_eq!(first[1].reach, KeyReach::Peer);
        assert!(first
            .iter()
            .all(|k| k.source == KeySource::Resolved { did: bob() }));

        // Then the hub goes down. Alice shares with Bob again and gets
        // the same keys, from her own store.
        let again = keys_for(&alice, &hub_down(), bob().as_did()).await.unwrap();
        assert_eq!(again, first);

        // Her daemon also recognises a push from Bob's laptop, or from
        // his hub, without asking anyone.
        assert!(alice.knows(&laptop.public()).await.unwrap());
        assert!(alice.knows(&hub).await.unwrap());
        assert!(!alice.knows(&PrivateKey::generate().public()).await.unwrap());
    }

    #[tokio::test]
    async fn mallorys_hub_serves_a_new_relay_key_for_bob_and_alice_refuses() {
        let alice = SqlitePeerStore::in_memory().unwrap();
        let hub = PrivateKey::generate().public();
        let browser = PrivateKey::generate();
        let laptop = PrivateKey::generate();

        // Alice has Bob in her book, his relayed key pinned.
        let honest = hub_serving(BOB, hub, &browser, &[&laptop]);
        let pinned = keys_for(&alice, &honest, bob().as_did()).await.unwrap();

        // Mallory takes over the hub and serves her own key as Bob's
        // relayed key. Alice re-adds Bob to refresh his keys.
        let mallory = PrivateKey::generate();
        let hijacked = hub_serving(BOB, hub, &mallory, &[&laptop]);
        let refused = refresh_account(&alice, &hijacked, &bob(), "bob", false).await;

        // It fails hard: there are no keys to seal anything to.
        assert!(matches!(
            refused,
            Err(PeerLookupError::Resolve(ResolveError::WebKeyChanged(_)))
        ));

        // Nothing was stored. Bob's keys are exactly as they were, so
        // a share still goes to his real keys, and Mallory's is nowhere
        // in the book.
        let after = keys_for(&alice, &hijacked, bob().as_did()).await.unwrap();
        assert_eq!(after, pinned);
        assert_eq!(alice.list().await.unwrap(), pinned);
        assert!(!alice.knows(&mallory.public()).await.unwrap());

        // The only way past is to remove Bob and add him again.
        alice.remove_resolved(&bob()).await.unwrap();
        let readded = keys_for(&alice, &hijacked, bob().as_did()).await.unwrap();
        assert_eq!(readded[0].sign_id, mallory.public());
    }

    #[tokio::test]
    async fn mallorys_account_cannot_claim_bobs_pinned_key() {
        let alice = SqlitePeerStore::in_memory().unwrap();
        let hub = PrivateKey::generate().public();
        let browser = PrivateKey::generate();
        let honest = hub_serving(BOB, hub, &browser, &[]);
        let pinned = keys_for(&alice, &honest, bob().as_did()).await.unwrap();

        // Mallory's own account document lists Bob's browser key as
        // one of her dialed keys. If Alice took that, the key would
        // become Mallory's and Bob's pin would be gone.
        let mallory = PrivateKey::generate();
        let greedy = hub_serving(MALLORY, hub, &mallory, &[&browser]);
        let did = Did::parse(MALLORY).unwrap();
        let refused = keys_for(&alice, &greedy, &did).await;

        assert!(matches!(
            refused,
            Err(PeerLookupError::KeyOfAnotherAccount { .. })
        ));
        assert_eq!(alice.list().await.unwrap(), pinned);
    }

    #[tokio::test]
    async fn bob_gains_a_dialed_key_and_alice_picks_it_up_when_she_re_adds_him() {
        let alice = SqlitePeerStore::in_memory().unwrap();
        let hub = PrivateKey::generate().public();
        let browser = PrivateKey::generate();
        let laptop = PrivateKey::generate();
        let desktop = PrivateKey::generate();

        let before = hub_serving(BOB, hub, &browser, &[&laptop]);
        keys_for(&alice, &before, bob().as_did()).await.unwrap();

        // Bob retires his laptop and enrolls a desktop. A plain lookup
        // does not go looking: the store still answers.
        let after = hub_serving(BOB, hub, &browser, &[&desktop]);
        let stale = keys_for(&alice, &after, bob().as_did()).await.unwrap();
        assert_eq!(sign_ids(&stale), [browser.public(), laptop.public()]);

        // Re-adding him resolves again. The relayed key is the pinned
        // one, so the new dialed keys are accepted, the retired laptop
        // is dropped, and every key takes the name she gave.
        let fresh = refresh_account(&alice, &after, &bob(), "bob", false)
            .await
            .unwrap();
        assert_eq!(sign_ids(&fresh), [browser.public(), desktop.public()]);
        assert!(!alice.knows(&laptop.public()).await.unwrap());
        assert_eq!(alice.labelled("bob").await.unwrap(), fresh);
    }

    #[tokio::test]
    async fn an_unpaired_device_is_not_looked_up_anywhere() {
        let alice = SqlitePeerStore::in_memory().unwrap();
        let carol = Did::from_key(&PrivateKey::generate().public());

        // A did:key names an identity and no key agreement key; only
        // pairing supplies one.
        let refused = keys_for(&alice, &hub_down(), &carol).await;
        assert!(matches!(refused, Err(PeerLookupError::NotPaired(_))));
    }
}
