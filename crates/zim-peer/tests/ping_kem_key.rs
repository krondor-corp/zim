//! Learning a peer's X-Wing public key from its pong.
//!
//! A `did:key` names only an Ed25519 identity; the KEM key a
//! vault share is sealed to cannot be derived from it. The sharer pings
//! the peer and accepts the key in the pong only if the identity it
//! dialed signed it.

use zim_crypto::PrivateKey;
use zim_did::KeyReach;
use zim_peer::{
    BlobsProvider, KeySource, MemoryPeerStore, MemoryVaultLog, Peer, PeerEntry, PeerStore,
};

async fn make_peer() -> Peer<MemoryVaultLog> {
    Peer::builder()
        .with_secret(PrivateKey::generate())
        .with_log(MemoryVaultLog::new())
        .with_blobs(BlobsProvider::memory().await.expect("blobs"))
        .build()
        .await
        .expect("peer")
}

#[tokio::test(flavor = "multi_thread")]
async fn alice_pings_bob_and_stores_him_with_the_kem_key_in_his_pong() {
    let alice = make_peer().await;
    let bob = make_peer().await;
    alice.introduce(bob.node_addr()).unwrap();

    // Alice knows Bob only by his Ed25519 identity, which is not yet
    // enough to put him in her book.
    let contacts = MemoryPeerStore::new();

    // She pings his daemon. The pong carries his KEM key, signed by the
    // identity she dialed, so it verifies.
    let (pong, kem_pk) = alice.coord().ping(bob.id()).await.unwrap();
    assert_eq!(kem_pk, bob.secret().kem().public());
    assert!(pong.kem_key.verify(&bob.id()).is_ok());

    // It is Bob's and nobody else's: Mallory cannot pass it off as hers.
    let mallory = PrivateKey::generate().public();
    assert!(pong.kem_key.verify(&mallory).is_err());

    // Bob goes into her book in one write, key included: next time
    // she can share with him while he is offline.
    let bob_entry = PeerEntry {
        sign_id: bob.id(),
        kem_pk,
        reach: KeyReach::Peer,
        source: KeySource::Peer,
        trusted: false,
        label: "bob".into(),
    };
    contacts.upsert(bob_entry.clone()).await.unwrap();
    assert_eq!(contacts.get(&bob.id()).await.unwrap(), Some(bob_entry));
}

#[tokio::test(flavor = "multi_thread")]
async fn each_peer_pongs_with_its_own_key() {
    let alice = make_peer().await;
    let bob = make_peer().await;
    let carol = make_peer().await;
    alice.introduce(bob.node_addr()).unwrap();
    alice.introduce(carol.node_addr()).unwrap();

    let bobs = alice.coord().fetch_kem_key(bob.id()).await.unwrap();
    let carols = alice.coord().fetch_kem_key(carol.id()).await.unwrap();
    assert_eq!(bobs, bob.secret().kem().public());
    assert_eq!(carols, carol.secret().kem().public());
    assert_ne!(bobs, carols);
}
