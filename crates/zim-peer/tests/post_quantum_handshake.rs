//! Post-quantum TLS handshake between two peers.
//!
//! zim's iroh endpoints run rustls on the aws-lc-rs provider with
//! `prefer-post-quantum`, so the hybrid X25519MLKEM768 group is offered
//! first, and an endpoint hook refuses any connection that settled on
//! anything else. Two zim peers must negotiate the hybrid group; a
//! dialer that only offers classical X25519 must be turned away.
//!
//! Uses the public `zim_peer::Peer` builder. Discovery is off; peers
//! learn about each other via explicit `introduce()`.

use std::sync::Arc;
use std::time::Duration;

use zim_crypto::PrivateKey;
use zim_peer::iroh::{self, Endpoint};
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
    assert_eq!(
        iroh::negotiated_key_exchange_group(&conn),
        Some(NamedGroup::X25519MLKEM768)
    );

    conn.close(0u32.into(), b"done");
    alice.shutdown().await;
    bob.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bob_turns_away_a_classical_only_dialer() {
    let bob = make_peer().await.expect("bob");

    // ── Carol runs a plain iroh endpoint that only offers classical
    //    X25519, without zim's own post-quantum requirement ──
    let mut classical = rustls::crypto::aws_lc_rs::default_provider();
    classical
        .kx_groups
        .retain(|group| group.name() == NamedGroup::X25519);
    let carol = Endpoint::builder(::iroh::endpoint::presets::Empty)
        .crypto_provider(Arc::new(classical))
        .bind()
        .await
        .expect("carol binds");

    // ── She dials Bob; the TLS handshake itself can complete on X25519,
    //    but Bob closes the connection before serving anything ──
    let refusal = match carol.connect(bob.node_addr(), ALPN).await {
        Ok(conn) => {
            assert_eq!(
                iroh::negotiated_key_exchange_group(&conn),
                Some(NamedGroup::X25519)
            );
            tokio::time::timeout(Duration::from_secs(10), conn.closed())
                .await
                .expect("bob closes the classical connection")
                .to_string()
        }
        Err(e) => format!("{e:#}"),
    };
    assert!(
        refusal.contains("post-quantum key exchange required"),
        "unexpected refusal: {refusal}"
    );

    carol.close().await;
    bob.shutdown().await;
}
