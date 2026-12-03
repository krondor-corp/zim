//! A removed member tries to get back in through sync.
//!
//! Alice, Bob and Mallory are daemons on one vault. Alice removes
//! Mallory. Mallory still holds everything from before her removal,
//! including her share of the old root lineage, and uses it to write
//! new versions on top of an old head. These stories check that the
//! coordinator validates before it appends: nothing Mallory writes
//! after the fork reaches an honest log, whatever order it arrives in.
//!
//! All peers share one in-memory blob store, so the stories are about
//! the sync protocol, not blob transfer.

use zim_core::fs::{AbsPath, Member};
use zim_core::vault::{Head, VaultId};
use zim_crypto::PrivateKey;
use zim_peer::{BlobsProvider, Effect, MemoryVaultLog, Peer, Vault, VaultLog};

type TestPeer = Peer<MemoryVaultLog>;

async fn peer(blobs: &BlobsProvider) -> TestPeer {
    Peer::builder()
        .with_secret(PrivateKey::generate())
        .with_log(MemoryVaultLog::new())
        .with_blobs(blobs.clone())
        .with_sync_interval(None)
        .build()
        .await
        .expect("peer")
}

fn member(peer: &TestPeer) -> Member {
    Member {
        sign_id: peer.id(),
        kem_pk: peer.secret().kem().public(),
    }
}

async fn open(peer: &TestPeer, id: VaultId) -> Vault<MemoryVaultLog> {
    peer.vault(id).await.expect("open vault")
}

async fn write(peer: &TestPeer, id: VaultId, path: &str, body: &'static [u8]) -> Head {
    let mut vault = open(peer, id).await;
    vault
        .fs()
        .add(&AbsPath::new(path).unwrap(), std::io::Cursor::new(body))
        .await
        .unwrap();
    vault.save().await.expect("save");
    vault.head().await.unwrap()
}

async fn read(peer: &TestPeer, id: VaultId, path: &str) -> Option<Vec<u8>> {
    open(peer, id)
        .await
        .fs()
        .cat(&AbsPath::new(path).unwrap())
        .await
        .ok()
}

async fn pull(to: &TestPeer, from: &TestPeer, id: VaultId) -> anyhow::Result<()> {
    to.coord()
        .execute(Effect::PullFromPeer {
            vault_id: id,
            peer_id: from.id(),
        })
        .await
}

async fn head(peer: &TestPeer, id: VaultId) -> Head {
    peer.coord().log().head(id, None).await.unwrap()
}

struct Cast {
    alice: TestPeer,
    bob: TestPeer,
    mallory: TestPeer,
    id: VaultId,
}

/// Alice creates a vault for the three of them; Bob and Mallory pick it
/// up from her and everyone stands on the same head.
async fn cast() -> Cast {
    let blobs = BlobsProvider::memory().await.expect("blobs");
    let alice = peer(&blobs).await;
    let bob = peer(&blobs).await;
    let mallory = peer(&blobs).await;
    for a in [&alice, &bob, &mallory] {
        for b in [&alice, &bob, &mallory] {
            if a.id() != b.id() {
                a.introduce(b.node_addr()).unwrap();
            }
        }
    }

    let vault = Vault::init_with(
        "shared".to_string(),
        alice.secret(),
        &[member(&bob), member(&mallory)],
        &[],
        alice.coord().blobs().clone(),
        alice.coord().log().clone(),
    )
    .await
    .expect("init");
    let id = vault.id();
    write(&alice, id, "/notes.md", b"shared era").await;

    for joiner in [&bob, &mallory] {
        pull(joiner, &alice, id).await.expect("first contact");
        assert_eq!(head(joiner, id).await, head(&alice, id).await);
    }
    Cast {
        alice,
        bob,
        mallory,
        id,
    }
}

async fn remove_mallory(cast: &Cast) -> Head {
    let mut vault = open(&cast.alice, cast.id).await;
    assert!(vault.remove_member(&cast.mallory.id()).unwrap());
    vault.save().await.expect("save removal");
    vault.head().await.unwrap()
}

async fn shutdown(cast: Cast) {
    for peer in [cast.alice, cast.bob, cast.mallory] {
        peer.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn bob_learns_a_vault_from_alice_under_a_default_label() {
    let cast = cast().await;

    // Alice's name for the vault stayed with Alice.
    assert_eq!(open(&cast.alice, cast.id).await.label(), "shared");
    let bobs = open(&cast.bob, cast.id).await;
    assert!(bobs.label().starts_with("vault-"));
    assert_eq!(
        read(&cast.bob, cast.id, "/notes.md").await.as_deref(),
        Some(&b"shared era"[..])
    );

    shutdown(cast).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mallorys_fork_from_before_her_removal_is_rejected_by_alice_and_bob() {
    let cast = cast().await;
    let id = cast.id;

    // -- Alice removes Mallory; Bob follows --
    let removal = remove_mallory(&cast).await;
    pull(&cast.bob, &cast.alice, id).await.expect("bob follows");
    assert_eq!(head(&cast.bob, id).await, removal);

    // -- Mallory cannot follow: the new head does not open for her --
    pull(&cast.mallory, &cast.alice, id)
        .await
        .expect("an unreadable head is ignored, not an error");
    assert_eq!(head(&cast.mallory, id).await.height, removal.height - 1);

    // -- so she forks from the last head she holds, taller than Alice's --
    write(&cast.mallory, id, "/notes.md", b"mallory was here").await;
    write(&cast.mallory, id, "/evil.md", b"twice").await;
    let forked = write(&cast.mallory, id, "/evil.md", b"three times").await;
    assert!(forked.height > removal.height);

    // -- neither Alice nor Bob takes any of it --
    for honest in [&cast.alice, &cast.bob] {
        pull(honest, &cast.mallory, id)
            .await
            .expect("nothing of the fork is valid; nothing to do");
        assert_eq!(head(honest, id).await, removal);
        assert!(
            honest
                .coord()
                .log()
                .has(id, forked.link.clone())
                .await
                .unwrap()
                .is_empty(),
            "mallory's head must not reach an honest log"
        );
        assert_eq!(
            read(honest, id, "/notes.md").await.as_deref(),
            Some(&b"shared era"[..])
        );
        assert_eq!(read(honest, id, "/evil.md").await, None);
    }

    shutdown(cast).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bob_who_followed_mallory_first_is_cut_back_when_the_removal_arrives() {
    let cast = cast().await;
    let id = cast.id;
    let fork = head(&cast.alice, id).await;

    // -- Alice removes Mallory, but Bob has not heard yet --
    let removal = remove_mallory(&cast).await;

    // -- Mallory races: Bob sees her branch first, and at that point it
    //    is a perfectly valid fast-forward --
    write(&cast.mallory, id, "/evil.md", b"one").await;
    let forked = write(&cast.mallory, id, "/evil.md", b"two").await;
    pull(&cast.bob, &cast.mallory, id)
        .await
        .expect("valid so far");
    assert_eq!(head(&cast.bob, id).await, forked);

    // -- then the removal arrives, shorter than what Bob holds. It
    //    overrides: Bob's log is cut back to the fork and follows Alice --
    assert!(removal.height < forked.height);
    pull(&cast.bob, &cast.alice, id)
        .await
        .expect("removal lands");
    assert_eq!(head(&cast.bob, id).await, removal);
    assert!(cast
        .bob
        .coord()
        .log()
        .has(id, forked.link)
        .await
        .unwrap()
        .is_empty());
    assert!(!cast
        .bob
        .coord()
        .log()
        .has(id, fork.link)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(read(&cast.bob, id, "/evil.md").await, None);

    shutdown(cast).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bobs_merge_keeps_mallory_out_after_alice_removed_her_concurrently() {
    let cast = cast().await;
    let id = cast.id;

    // -- Alice removes Mallory and writes; Bob, offline, writes too --
    remove_mallory(&cast).await;
    let alices = write(&cast.alice, id, "/alice.md", b"after the removal").await;
    let bobs = write(&cast.bob, id, "/bob.md", b"written offline").await;
    assert!(bobs.height < alices.height, "bob is behind, so bob merges");

    // -- Bob syncs: an honest divergence, so he merges on top of Alice --
    pull(&cast.bob, &cast.alice, id).await.expect("merge");
    let merged = head(&cast.bob, id).await;
    assert_eq!(merged.height, alices.height + 1);
    for (path, body) in [
        ("/alice.md", &b"after the removal"[..]),
        ("/bob.md", &b"written offline"[..]),
    ] {
        assert_eq!(read(&cast.bob, id, path).await.as_deref(), Some(body));
    }

    // -- the merge commit did not let Mallory back in --
    let vault = open(&cast.bob, id).await;
    assert!(!vault.roster().is_member(&cast.mallory.id()));
    assert_eq!(vault.manifest().shares().len(), 2);
    assert!(
        vault.manifest().open(cast.mallory.secret()).is_err(),
        "mallory must not be able to open bob's merge"
    );

    // -- and Alice adopts it as a plain fast-forward --
    pull(&cast.alice, &cast.bob, id)
        .await
        .expect("alice adopts");
    assert_eq!(head(&cast.alice, id).await, merged);
    assert_eq!(
        read(&cast.alice, id, "/bob.md").await.as_deref(),
        Some(&b"written offline"[..])
    );

    shutdown(cast).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chain_offered_under_another_vaults_id_is_not_adopted() {
    // Vault ids are self-certifying. Mallory answers a head request for
    // a vault of her own with the head of Alice's chain: the chain is
    // real and validly signed, but its genesis does not hash to the id
    // it was offered under.
    let cast = cast().await;
    let theirs = head(&cast.alice, cast.id).await;

    let decoy = Vault::init(
        "decoy".to_string(),
        cast.mallory.secret(),
        cast.mallory.coord().blobs().clone(),
        cast.mallory.coord().log().clone(),
    )
    .await
    .unwrap();
    // Mallory's log claims Alice's head as the decoy's next version.
    cast.mallory
        .coord()
        .log()
        .append(
            decoy.id(),
            "decoy".into(),
            theirs.link.clone(),
            None,
            theirs.height + 5,
        )
        .await
        .unwrap();

    let carol = peer(cast.alice.coord().blobs()).await;
    carol.introduce(cast.mallory.node_addr()).unwrap();
    cast.mallory.introduce(carol.node_addr()).unwrap();
    let result = pull(&carol, &cast.mallory, decoy.id()).await;

    // Carol is no member of Alice's vault, so she can only mirror — and
    // the mirror path checks the genesis too. Mallory's log offers two
    // tips for the decoy: the borrowed chain, which is refused, and the
    // decoy's own genesis, which is what it says it is.
    assert!(result.is_err(), "the borrowed chain must be rejected");
    let log = carol.coord().log();
    assert!(log.has(decoy.id(), theirs.link).await.unwrap().is_empty());
    assert_eq!(
        log.tips(decoy.id(), &[]).await.unwrap(),
        vec![Head::new(decoy.manifest_link().clone(), 0)]
    );

    carol.shutdown().await;
    shutdown(cast).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_keeps_mallorys_fork_and_bob_still_lands_on_alices_head() {
    let cast = cast().await;
    let id = cast.id;

    // -- A hub joins the picture. It is no member: it mirrors what it
    //    is pushed and cannot judge any of it. --
    let hub = peer(cast.alice.coord().blobs()).await;
    for daemon in [&cast.alice, &cast.bob, &cast.mallory] {
        hub.introduce(daemon.node_addr()).unwrap();
        daemon.introduce(hub.node_addr()).unwrap();
    }
    pull(&hub, &cast.alice, id).await.expect("hub mirrors");

    // -- Alice removes Mallory and the hub gets the removal --
    let removal = remove_mallory(&cast).await;
    pull(&hub, &cast.alice, id).await.expect("hub mirrors");

    // -- Mallory pushes a taller fork from before her removal --
    write(&cast.mallory, id, "/evil.md", b"once").await;
    write(&cast.mallory, id, "/evil.md", b"twice").await;
    let forked = write(&cast.mallory, id, "/evil.md", b"three times").await;
    pull(&hub, &cast.mallory, id)
        .await
        .expect("hub mirrors that too");

    // The hub holds both branches. Its highest entry is Mallory's.
    let tips = hub.coord().log().tips(id, &[]).await.unwrap();
    assert_eq!(tips, vec![forked.clone(), removal.clone()]);

    // -- Bob was offline for all of it and catches up from the hub
    //    alone. Mallory's fork is offered first; the removal behind it
    //    still wins. --
    pull(&cast.bob, &hub, id).await.expect("bob catches up");
    assert_eq!(head(&cast.bob, id).await, removal);
    assert!(
        cast.bob
            .coord()
            .log()
            .has(id, forked.link.clone())
            .await
            .unwrap()
            .is_empty(),
        "mallory's head must not stay in bob's log"
    );
    assert_eq!(read(&cast.bob, id, "/evil.md").await, None);

    // Alice, who already holds the removal, takes nothing from the hub.
    pull(&cast.alice, &hub, id).await.expect("nothing to take");
    assert_eq!(head(&cast.alice, id).await, removal);

    hub.shutdown().await;
    shutdown(cast).await;
}
