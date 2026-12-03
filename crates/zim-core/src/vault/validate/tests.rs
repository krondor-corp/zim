//! Validation stories. Alice owns a vault; Bob is an honest member;
//! Mallory is a member Alice removes, who then tries to get back in.
//!
//! Every actor keeps its own log; they share one blob store, which
//! stands in for "the blobs have synced".

use std::io::Cursor;

use zim_crypto::PrivateKey;

use super::*;
use crate::fs::AbsPath;
use crate::vault::tests::{member, MemBlobs, MemLog};
use crate::vault::{Vault, VaultLog};

type TestVault = Vault<MemBlobs, MemLog>;

struct Cast {
    blobs: MemBlobs,
    alice: PrivateKey,
    bob: PrivateKey,
    mallory: PrivateKey,
    /// Alice's handle, at genesis: all three are members.
    alices: TestVault,
}

async fn cast() -> Cast {
    let blobs = MemBlobs::default();
    let alice = PrivateKey::generate();
    let bob = PrivateKey::generate();
    let mallory = PrivateKey::generate();
    let alices = Vault::init_with(
        "shared".to_string(),
        &alice,
        &[member(&bob), member(&mallory)],
        &[],
        blobs.clone(),
        MemLog::default(),
    )
    .await
    .expect("init");
    Cast {
        blobs,
        alice,
        bob,
        mallory,
        alices,
    }
}

impl Cast {
    /// A handle for `key` at `head`, on a log of its own.
    async fn handle(&self, key: &PrivateKey, head: &Link) -> TestVault {
        Vault::open_with_head(
            self.alices.id(),
            head.clone(),
            self.blobs.clone(),
            MemLog::default(),
            key,
        )
        .await
        .expect("open")
    }
}

async fn write(vault: &mut TestVault, path: &str, body: &'static [u8]) -> Link {
    vault
        .fs()
        .add(&AbsPath::new(path).unwrap(), Cursor::new(body))
        .await
        .unwrap();
    vault.save().await.expect("save")
}

// -- rule 1 --

#[tokio::test]
async fn bob_accepts_a_fast_forward_alice_wrote() {
    let mut cast = cast().await;
    let genesis = cast.alices.manifest_link().clone();
    let v1 = write(&mut cast.alices, "/a.md", b"one").await;
    let v2 = write(&mut cast.alices, "/a.md", b"two").await;

    let verdict = judge(&cast.blobs, &cast.bob, &genesis, &v2)
        .await
        .expect("judge");

    assert_eq!(verdict.fork.link, genesis);
    assert_eq!(verdict.ours.link, genesis);
    assert_eq!(verdict.theirs, Head::new(v2.clone(), 2));
    assert_eq!(verdict.head().link, v2);

    // An ancestor of what Bob already holds is valid, and changes nothing.
    let behind = judge(&cast.blobs, &cast.bob, &v2, &v1).await.unwrap();
    assert_eq!(behind.theirs.link, v1);
    assert_eq!(behind.head().link, v2);
}

#[tokio::test]
async fn a_manifest_by_someone_who_was_never_a_member_is_cut() {
    // Eve is not in the roster, but she knows everyone's public keys
    // (they are in a DID document). She builds a manifest on top of
    // Alice's head that opens for Bob and lists herself as a member.
    let mut cast = cast().await;
    let v1 = write(&mut cast.alices, "/a.md", b"one").await;
    let eve = PrivateKey::generate();

    let forged = {
        use crate::fs::{Manifest, ManifestBody, Roster};
        use zim_crypto::{EntryRatchet, SealedShare};
        let real = cast.alices.manifest();
        let ratchet = EntryRatchet::seed();
        let mut body = ManifestBody::genesis(real.root().clone());
        body.nonce = *real.nonce();
        body.height = 2;
        body.previous = v1.clone();
        let mut roster = Roster::new();
        for key in [&eve, &cast.bob] {
            roster.add_member(key.public(), key.kem().public());
            body.shares
                .push(SealedShare::seal(&ratchet, 2, &key.kem().public(), &body.nonce).unwrap());
        }
        let manifest = Manifest::seal(body, &roster, 0, &ratchet, &eve).unwrap();
        cast.blobs.put_cbor(&manifest).await.unwrap()
    };

    // It opens for Bob…
    let manifest: crate::fs::Manifest = cast.blobs.get_cbor(&forged).await.unwrap();
    assert_eq!(manifest.open(&cast.bob).unwrap().author, eve.public());

    // …and is rejected anyway: Eve was not a member at v1.
    let verdict = judge(&cast.blobs, &cast.bob, &v1, &forged).await.unwrap();
    assert_eq!(verdict.theirs.link, v1, "nothing of the forgery survives");
    assert_eq!(verdict.head().link, v1);
}

#[tokio::test]
async fn junk_that_is_not_a_manifest_is_invalid() {
    let mut cast = cast().await;
    let v1 = write(&mut cast.alices, "/a.md", b"one").await;
    let junk = cast
        .blobs
        .put_raw(b"not a manifest".to_vec())
        .await
        .unwrap();

    let result = judge(&cast.blobs, &cast.bob, &v1, &junk).await;
    assert!(matches!(
        result,
        Err(ValidateError::Invalid(Rejection::Undecodable))
    ));
}

#[tokio::test]
async fn a_head_from_another_vault_is_invalid() {
    let mut cast = cast().await;
    let v1 = write(&mut cast.alices, "/a.md", b"one").await;
    let other = Vault::init_with(
        "other".to_string(),
        &cast.mallory,
        &[member(&cast.bob)],
        &[],
        cast.blobs.clone(),
        MemLog::default(),
    )
    .await
    .unwrap();

    let result = judge(&cast.blobs, &cast.bob, &v1, other.manifest_link()).await;
    assert!(matches!(
        result,
        Err(ValidateError::Invalid(Rejection::Unchained))
    ));
}

#[tokio::test]
async fn a_missing_blob_is_not_a_verdict() {
    let mut cast = cast().await;
    let v1 = write(&mut cast.alices, "/a.md", b"one").await;
    let nowhere = Link::new(
        crate::linked_data::LD_CBOR_CODEC,
        crate::linked_data::Hash::new(b"never stored"),
    );

    let result = judge(&cast.blobs, &cast.bob, &v1, &nowhere).await;
    assert!(matches!(result, Err(ValidateError::Unavailable(_))));
}

// -- rule 2 --

#[tokio::test]
async fn mallory_forks_from_before_her_removal_and_is_rejected() {
    let mut cast = cast().await;
    let fork = write(&mut cast.alices, "/a.md", b"shared era").await;

    // -- Alice removes Mallory --
    cast.alices.remove_member(&cast.mallory.public()).unwrap();
    let removal = write(&mut cast.alices, "/b.md", b"not for mallory").await;

    // -- Mallory, still holding the fork point, writes on top of it --
    let mut mallorys = cast.handle(&cast.mallory, &fork).await;
    let m1 = write(&mut mallorys, "/evil.md", b"mallory was here").await;
    let m2 = write(&mut mallorys, "/evil.md", b"twice").await;

    // Rule 1 alone would accept her branch: she was a member at the
    // fork point, and Bob can open what she wrote.
    let from_fork = judge(&cast.blobs, &cast.bob, &fork, &m2).await.unwrap();
    assert_eq!(from_fork.theirs.link, m2);

    // -- Bob holds Alice's removal: Mallory's branch is cut to nothing --
    let verdict = judge(&cast.blobs, &cast.bob, &removal, &m2).await.unwrap();
    assert_eq!(verdict.fork.link, fork);
    assert_eq!(verdict.ours.link, removal);
    assert_eq!(verdict.theirs.link, fork);
    assert_eq!(verdict.head().link, removal);

    // -- It is symmetric: had Bob followed Mallory first, Alice's
    //    removal still wins and his own head is cut --
    let verdict = judge(&cast.blobs, &cast.bob, &m2, &removal).await.unwrap();
    assert_eq!(verdict.ours.link, fork, "bob's mallory-built head is cut");
    assert_eq!(verdict.theirs.link, removal);
    assert_eq!(verdict.head().link, removal);

    // Alice reaches the same verdict on her own daemon.
    let alices = judge(&cast.blobs, &cast.alice, &removal, &m1)
        .await
        .unwrap();
    assert_eq!(alices.theirs.link, fork);
}

#[tokio::test]
async fn honest_work_below_mallorys_manifest_survives_the_cut() {
    let mut cast = cast().await;
    let fork = cast.alices.manifest_link().clone();

    // -- Alice removes Mallory --
    cast.alices.remove_member(&cast.mallory.public()).unwrap();
    let removal = write(&mut cast.alices, "/b.md", b"after").await;

    // -- Concurrently Bob writes, and Mallory builds on Bob --
    let mut bobs = cast.handle(&cast.bob, &fork).await;
    let b1 = write(&mut bobs, "/bob.md", b"honest").await;
    let mut mallorys = cast.handle(&cast.mallory, &b1).await;
    let m1 = write(&mut mallorys, "/evil.md", b"on top of bob").await;

    let verdict = judge(&cast.blobs, &cast.alice, &removal, &m1)
        .await
        .unwrap();
    assert_eq!(verdict.theirs.link, b1, "bob's manifest is kept");
    assert_eq!(verdict.ours.link, removal);
}

#[tokio::test]
async fn a_removed_member_cannot_undo_her_removal_by_removing_the_remover() {
    // Bob removes Mallory. Mallory, from before that, removes Bob.
    // Each removal would erase the other; exactly one stands, and both
    // observers agree which.
    let cast = cast().await;
    let fork = cast.alices.manifest_link().clone();

    let mut bobs = cast.handle(&cast.bob, &fork).await;
    bobs.remove_member(&cast.mallory.public()).unwrap();
    let by_bob = bobs.save().await.unwrap();

    let mut mallorys = cast.handle(&cast.mallory, &fork).await;
    mallorys.remove_member(&cast.bob.public()).unwrap();
    let by_mallory = mallorys.save().await.unwrap();

    let winner = if cast.bob.public() < cast.mallory.public() {
        &by_bob
    } else {
        &by_mallory
    };

    // Alice can open both manifests (neither removed her).
    let one = judge(&cast.blobs, &cast.alice, &by_bob, &by_mallory)
        .await
        .unwrap();
    let other = judge(&cast.blobs, &cast.alice, &by_mallory, &by_bob)
        .await
        .unwrap();
    assert_eq!(&one.head().link, winner);
    assert_eq!(&other.head().link, winner);
    // The loser is cut all the way back to the fork.
    let cut = if winner == &by_bob {
        &one.theirs
    } else {
        &one.ours
    };
    assert_eq!(cut.link, fork);
}

#[tokio::test]
async fn a_removed_reader_stays_on_the_last_head_it_could_open() {
    let mut cast = cast().await;
    let fork = write(&mut cast.alices, "/a.md", b"shared era").await;
    cast.alices.remove_member(&cast.mallory.public()).unwrap();
    let removal = write(&mut cast.alices, "/b.md", b"after").await;

    let verdict = judge(&cast.blobs, &cast.mallory, &fork, &removal)
        .await
        .unwrap();
    assert_eq!(verdict.theirs.link, fork);
    assert_eq!(verdict.head().link, fork);
}

// -- rule 3 --

#[tokio::test]
async fn carol_joins_late_and_trusts_earlier_history_by_hash() {
    let mut cast = cast().await;
    let id = cast.alices.id();
    write(&mut cast.alices, "/a.md", b"before carol").await;

    // -- Alice adds Carol at v2 and keeps writing --
    let carol = PrivateKey::generate();
    cast.alices.add_member(member(&carol)).unwrap();
    let joined = cast.alices.save().await.unwrap();
    let head = write(&mut cast.alices, "/c.md", b"hi carol").await;

    // Carol cannot open anything before she joined…
    let genesis_link = cast.alices.log().head(id, Some(0)).await.unwrap().link;
    let genesis: crate::fs::Manifest = cast.blobs.get_cbor(&genesis_link).await.unwrap();
    assert!(genesis.open(&carol).is_err());

    // …and adopts the head she was given all the same.
    let adopted = adopt(&cast.blobs, &carol, id, &head).await.expect("adopt");
    assert_eq!(adopted, Head::new(head.clone(), 3));

    // From then on she is anchored: a branch forking from before her
    // join cannot be checked, so it is refused.
    let mut mallorys = cast.handle(&cast.mallory, &genesis_link).await;
    let old_fork = write(&mut mallorys, "/evil.md", b"from the deep past").await;
    let result = judge(&cast.blobs, &carol, &head, &old_fork).await;
    assert!(matches!(
        result,
        Err(ValidateError::Invalid(Rejection::ForkUnreadable))
    ));

    // A fork from where she can read is judged normally.
    let mut bobs = cast.handle(&cast.bob, &joined).await;
    let bobs_branch = write(&mut bobs, "/bob.md", b"concurrent").await;
    let verdict = judge(&cast.blobs, &carol, &head, &bobs_branch)
        .await
        .unwrap();
    assert_eq!(verdict.theirs.link, bobs_branch);
}

#[tokio::test]
async fn adopting_a_head_under_the_wrong_vault_id_fails() {
    let mut cast = cast().await;
    let head = write(&mut cast.alices, "/a.md", b"one").await;
    let other = Vault::init(
        "other".to_string(),
        &cast.alice,
        cast.blobs.clone(),
        MemLog::default(),
    )
    .await
    .unwrap();

    let result = adopt(&cast.blobs, &cast.bob, other.id(), &head).await;
    assert!(matches!(
        result,
        Err(ValidateError::Invalid(Rejection::Unchained))
    ));
    // And a head that does not open is not adopted at all.
    let stranger = PrivateKey::generate();
    let result = adopt(&cast.blobs, &stranger, cast.alices.id(), &head).await;
    assert!(matches!(
        result,
        Err(ValidateError::Invalid(Rejection::Unreadable))
    ));
}

// -- resolving many tips --

#[tokio::test]
async fn bobs_web_key_resolves_alices_head_among_mallorys_tips() {
    let mut cast = cast().await;
    let fork = write(&mut cast.alices, "/a.md", b"shared era").await;

    // -- Alice removes Mallory --
    cast.alices.remove_member(&cast.mallory.public()).unwrap();
    let removal = write(&mut cast.alices, "/a.md", b"the real one").await;

    // -- Mallory leaves two things on the hub: a fork from before her
    //    removal, taller than Alice's chain, and a junk head --
    let mut mallorys = cast.handle(&cast.mallory, &fork).await;
    write(&mut mallorys, "/a.md", b"mallory 1").await;
    write(&mut mallorys, "/a.md", b"mallory 2").await;
    let forked = write(&mut mallorys, "/a.md", b"mallory 3").await;
    let junk = cast.blobs.put_raw(vec![0xff; 64]).await.unwrap();

    // -- Bob's web key last saw the fork point. Whatever order the hub
    //    lists the tips in, it lands on Alice's head --
    let mut tips = vec![forked.clone(), junk.clone(), removal.clone()];
    for _ in 0..3 {
        tips.rotate_left(1);
        let resolved = resolve(&cast.blobs, &cast.bob, &fork, &tips)
            .await
            .expect("resolve");
        assert_eq!(resolved.head, Head::new(removal.clone(), 2));
        let mut invalid = resolved.invalid.clone();
        invalid.sort();
        let mut expected = vec![forked.clone(), junk.clone()];
        expected.sort();
        assert_eq!(invalid, expected, "both of mallory's tips are to be pruned");
        assert!(resolved.unavailable.is_empty());
    }

    // -- and Bob reads the right content there --
    let bobs = cast.handle(&cast.bob, &removal).await;
    let body = bobs
        .fs()
        .cat(&AbsPath::new("/a.md").unwrap())
        .await
        .unwrap();
    assert_eq!(body, b"the real one");
}

#[tokio::test]
async fn two_honest_branches_resolve_to_the_same_head_for_everyone() {
    let mut cast = cast().await;
    let fork = cast.alices.manifest_link().clone();
    let a1 = write(&mut cast.alices, "/a.md", b"alice").await;
    let mut bobs = cast.handle(&cast.bob, &fork).await;
    let b1 = write(&mut bobs, "/b.md", b"bob").await;

    let expected = std::cmp::max(a1.clone(), b1.clone());
    for anchor in [&fork, &a1, &b1] {
        let resolved = resolve(&cast.blobs, &cast.alice, anchor, &[a1.clone(), b1.clone()])
            .await
            .unwrap();
        assert_eq!(resolved.head.link, expected);
        assert!(resolved.invalid.is_empty(), "neither branch is invalid");
    }
}
