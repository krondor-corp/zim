//! Post-quantum TLS handshake between two peers.
//!
//! zim's iroh endpoints run rustls on the aws-lc-rs provider with
//! `prefer-post-quantum`, so the hybrid X25519MLKEM768 group is offered
//! first and a handshake between two zim peers must settle on it. The
//! second scenario is the control: a dialer that only offers classical
//! X25519 still connects, and the assertion can tell the two apart.
//!
//! Uses the public `zim_peer::Peer` builder. Discovery is off; peers
//! learn about each other via explicit `introduce()`.

use std::sync::Arc;

use zim_crypto::PrivateKey;
use zim_peer::iroh::{self, Connection, Endpoint};
use zim_peer::{BlobsProvider, MemoryVaultLog, Peer, ALPN};

use rustls::NamedGroup;

async fn make_peer() -> anyhow::Result<Peer<MemoryVaultLog>> {
    Peer::builder()
        .with_secret(PrivateKey::generate())
        .with_log(MemoryVaultLog::new())
        .with_blobs(BlobsProvider::memory().await?)
        .with_sync_interval(None)
        .build()
        .await
}

/// The key-exchange group the connection's TLS handshake settled on.
fn negotiated_group(conn: &Connection) -> NamedGroup {
    conn.handshake_data()
        .expect("handshake completed")
        .downcast::<noq::crypto::rustls::HandshakeData>()
        .expect("rustls handshake data")
        .negotiated_key_exchange_group
        .expect("a negotiated key exchange group")
}

#[test]
fn zim_offers_the_post_quantum_group_first() {
    let provider = iroh::crypto_provider();
    let first = provider.kx_groups.first().expect("at least one group");
    assert_eq!(first.name(), NamedGroup::X25519MLKEM768);
}

#[tokio::test(flavor = "multi_thread")]
async fn alice_and_bob_negotiate_the_post_quantum_group() {
    let alice = make_peer().await.expect("alice");
    let bob = make_peer().await.expect("bob");
    alice.introduce(bob.node_addr()).unwrap();

    // ── Alice dials Bob on the sync protocol ──
    let conn = alice
        .endpoint()
        .connect(iroh::to_iroh_public_key(&bob.id()), ALPN)
        .await
        .expect("alice connects to bob");

    // ── The handshake used the hybrid post-quantum key exchange ──
    assert_eq!(negotiated_group(&conn), NamedGroup::X25519MLKEM768);

    conn.close(0u32.into(), b"done");
    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_classical_only_dialer_still_reaches_bob() {
    let bob = make_peer().await.expect("bob");

    // ── Carol runs an endpoint that only offers classical X25519 ──
    let mut classical = rustls::crypto::aws_lc_rs::default_provider();
    classical
        .kx_groups
        .retain(|group| group.name() == NamedGroup::X25519);
    let carol: Endpoint = iroh::endpoint_builder(&PrivateKey::generate())
        .crypto_provider(Arc::new(classical))
        .bind()
        .await
        .expect("carol binds");

    // ── She dials Bob; they fall back to the group both support ──
    let conn = carol
        .connect(bob.node_addr(), ALPN)
        .await
        .expect("carol connects to bob");
    assert_eq!(negotiated_group(&conn), NamedGroup::X25519);

    conn.close(0u32.into(), b"done");
    carol.close().await;
    bob.shutdown().await;
}
