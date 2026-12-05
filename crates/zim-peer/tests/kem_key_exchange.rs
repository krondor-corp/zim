//! Fetching a peer's X-Wing public key over the sync wire.
//!
//! A `did:key` contact names only an Ed25519 identity; the KEM key a
//! vault share is sealed to cannot be derived from it. The sharer asks
//! the peer (`KemKey` request) and accepts the answer only if the
//! identity it dialed signed it.

use zim_crypto::PrivateKey;
use zim_did::Did;
use zim_peer::{BlobsProvider, MemoryPeerStore, MemoryVaultLog, Peer, PeerStore};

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
async fn alice_fetches_bobs_kem_key_over_the_wire_and_caches_it() {
    let alice = make_peer().await;
    let bob = make_peer().await;
    alice.introduce(bob.node_addr()).unwrap();

    // Alice knows Bob only by his Ed25519 identity.
    let contacts = MemoryPeerStore::new();
    let bob_did = Did::from_key(&bob.id());
    contacts
        .upsert("bob", bob_did.clone(), false, None)
        .await
        .unwrap();
    assert_eq!(contacts.get("bob").await.unwrap().unwrap().kem_pk, None);

    // She asks his daemon for the KEM key; it comes back signed by the
    // identity she dialed, so it verifies.
    let kem_pk = alice.coord().fetch_kem_key(bob.id()).await.unwrap();
    assert_eq!(kem_pk, bob.secret().kem().public());

    // Cached: next time she can share with Bob while he is offline.
    contacts.set_kem_pk(&bob_did, &kem_pk).await.unwrap();
    assert_eq!(
        contacts.get("bob").await.unwrap().unwrap().kem_pk,
        Some(kem_pk)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn each_peer_answers_with_its_own_key() {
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
