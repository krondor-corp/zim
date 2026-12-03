//! Bob reads a vault through a hub that keeps whatever it is pushed.
//!
//! Alice owns the vault; Bob is a member who reads it with a web key;
//! Mallory is a member Alice removes. `hub` is one log every branch
//! lands in, unjudged; the shared blob store stands in for the hub's
//! blobs.

use std::io::Cursor;

use zim_crypto::PrivateKey;

use super::*;
use crate::fs::AbsPath;
use crate::vault::default_label;
use crate::vault::tests::{member, MemBlobs, MemLog};

type TestVault = Vault<MemBlobs, MemLog>;

struct Cast {
    blobs: MemBlobs,
    hub: MemLog,
    alice: PrivateKey,
    bob: PrivateKey,
    mallory: PrivateKey,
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
    let cast = Cast {
        blobs,
        hub: MemLog::default(),
        alice,
        bob,
        mallory,
        alices,
    };
    cast.push(cast.alices.manifest_link()).await;
    cast
}

impl Cast {
    fn id(&self) -> VaultId {
        self.alices.id()
    }

    /// A daemon's handle for `key` at `head`, on a log of its own.
    async fn handle(&self, key: &PrivateKey, head: &Link) -> TestVault {
        Vault::open_with_head(
            self.id(),
            head.clone(),
            self.blobs.clone(),
            MemLog::default(),
            key,
        )
        .await
        .expect("open")
    }

    /// Push the chain ending at `tip` to the hub, the way a relay
    /// stores it: every manifest, by its plaintext links, unjudged.
    async fn push(&self, tip: &Link) {
        let mut chain = Vec::new();
        let mut link = tip.clone();
        loop {
            let manifest: Manifest = self.blobs.get_cbor(&link).await.unwrap();
            let previous = (!manifest.is_genesis()).then(|| manifest.previous().clone());
            chain.push((link.clone(), previous.clone(), manifest.height()));
            match previous {
                Some(previous) => link = previous,
                None => break,
            }
        }
        for (link, previous, height) in chain.into_iter().rev() {
            // Already there is fine.
            let _ = self
                .hub
                .append(self.id(), default_label(self.id()), link, previous, height)
                .await;
        }
    }

    /// Bob's web key opens the vault from the hub.
    async fn bob_opens(&self, anchor: Option<&Link>) -> TestVault {
        open_resolved(
            self.id(),
            self.blobs.clone(),
            self.hub.clone(),
            &self.bob,
            anchor,
        )
        .await
        .expect("bob opens")
    }

    async fn hub_tips(&self) -> Vec<Link> {
        let tips = self.hub.tips(self.id(), &[]).await.unwrap();
        tips.into_iter().map(|tip| tip.link).collect()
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

async fn read(vault: &TestVault, path: &str) -> Option<Vec<u8>> {
    vault.fs().cat(&AbsPath::new(path).unwrap()).await.ok()
}

#[tokio::test]
async fn bob_follows_alice_through_the_hub() {
    let mut cast = cast().await;

    // First contact: Bob has no anchor and adopts what opens for him.
    let bobs = cast.bob_opens(None).await;
    let anchor = bobs.manifest_link().clone();
    assert_eq!(&anchor, cast.alices.manifest_link());

    // Alice writes and pushes; Bob resolves from his anchor.
    let head = write(&mut cast.alices, "/a.md", b"from alice").await;
    cast.push(&head).await;
    let bobs = cast.bob_opens(Some(&anchor)).await;
    assert_eq!(bobs.manifest_link(), &head);
    assert_eq!(read(&bobs, "/a.md").await.unwrap(), b"from alice");
}

#[tokio::test]
async fn bob_rejects_mallorys_fork_and_junk_and_prunes_both() {
    let mut cast = cast().await;
    let fork = write(&mut cast.alices, "/a.md", b"shared era").await;
    cast.push(&fork).await;
    let bobs_anchor = cast.bob_opens(None).await.manifest_link().clone();

    // -- Alice removes Mallory and pushes --
    cast.alices.remove_member(&cast.mallory.public()).unwrap();
    let removal = write(&mut cast.alices, "/b.md", b"not for mallory").await;
    cast.push(&removal).await;

    // -- Mallory pushes a fork from before her removal, built higher
    //    than Alice's head… --
    let mut mallorys = cast.handle(&cast.mallory, &fork).await;
    write(&mut mallorys, "/evil.md", b"mallory was here").await;
    write(&mut mallorys, "/evil.md", b"twice").await;
    let evil = write(&mut mallorys, "/evil.md", b"thrice").await;
    cast.push(&evil).await;

    // -- …and a head sealed to nobody Bob knows, on top of Alice's --
    let mut strangers = cast.handle(&cast.alice, &removal).await;
    strangers.remove_member(&cast.bob.public()).unwrap();
    let junk = write(&mut strangers, "/junk.md", b"unreadable to bob").await;
    cast.push(&junk).await;

    // The hub stored all of it.
    let tips = cast.hub_tips().await;
    assert!(tips.contains(&evil) && tips.contains(&junk));

    // -- Bob's web key resolves Alice's head and reads her content --
    let bobs = cast.bob_opens(Some(&bobs_anchor)).await;
    assert_eq!(bobs.manifest_link(), &removal);
    assert_eq!(read(&bobs, "/b.md").await.unwrap(), b"not for mallory");
    assert_eq!(read(&bobs, "/evil.md").await, None);

    // -- and it pruned Mallory's branches: the hub's tips are Alice's --
    assert_eq!(cast.hub_tips().await, vec![removal]);
}

#[tokio::test]
async fn first_contact_with_mallorys_fork_on_offer_still_lands_on_alices_head() {
    let mut cast = cast().await;
    let fork = write(&mut cast.alices, "/a.md", b"shared era").await;
    cast.alices.remove_member(&cast.mallory.public()).unwrap();
    let removal = write(&mut cast.alices, "/b.md", b"not for mallory").await;
    cast.push(&removal).await;

    // Mallory's fork is the highest tip, so it is the one Bob adopts
    // first. Rule 2 still hands the head to the branch that removed her.
    let mut mallorys = cast.handle(&cast.mallory, &fork).await;
    write(&mut mallorys, "/evil.md", b"one").await;
    let evil = write(&mut mallorys, "/evil.md", b"two").await;
    cast.push(&evil).await;

    let bobs = cast.bob_opens(None).await;
    assert_eq!(bobs.manifest_link(), &removal);
}

#[tokio::test]
async fn a_stranger_finds_nothing_that_opens() {
    let cast = cast().await;
    let carol = PrivateKey::generate();

    let result = open_resolved(
        cast.id(),
        cast.blobs.clone(),
        cast.hub.clone(),
        &carol,
        None,
    )
    .await;
    assert!(matches!(result, Err(ResolveError::NotAMember)));

    // And a vault the hub has never seen is simply not there.
    let nowhere = VaultId::from_hash(crate::linked_data::Hash::new(b"nowhere"));
    let result = open_resolved(nowhere, cast.blobs.clone(), cast.hub.clone(), &carol, None).await;
    assert!(matches!(result, Err(ResolveError::NotFound)));
}

#[tokio::test]
async fn bobs_orphaned_write_is_merged_onto_alices_head() {
    let mut cast = cast().await;
    let base = write(&mut cast.alices, "/a.md", b"base").await;
    cast.push(&base).await;

    // -- Bob and Alice write at the same time, each on `base` --
    let mut bobs = cast.bob_opens(None).await;
    let bobs_write = write(&mut bobs, "/from-bob.md", b"bob wrote this").await;
    write(&mut cast.alices, "/from-alice.md", b"alice wrote this").await;
    let alices_head = write(&mut cast.alices, "/from-alice.md", b"alice, again").await;
    cast.push(&alices_head).await;

    // -- Bob opens again: Alice's branch is higher, his write is on a
    //    side branch. It is replayed onto her head. --
    let bobs = cast.bob_opens(Some(&bobs_write)).await;
    assert_eq!(
        read(&bobs, "/from-alice.md").await.unwrap(),
        b"alice, again"
    );
    assert_eq!(
        read(&bobs, "/from-bob.md").await.unwrap(),
        b"bob wrote this"
    );
    assert_eq!(bobs.height(), 4, "the merge sits on top of alice's head");

    // The side branch is retired; one tip remains, and opening again
    // changes nothing.
    let merged = bobs.manifest_link().clone();
    assert_eq!(cast.hub_tips().await, vec![merged.clone()]);
    let again = cast.bob_opens(Some(&merged)).await;
    assert_eq!(again.manifest_link(), &merged);

    // Alice's daemon accepts the merge as a fast-forward.
    let verdict = validate::judge(&cast.blobs, &cast.alice, &alices_head, &merged)
        .await
        .unwrap();
    assert_eq!(verdict.theirs.link, merged);
    assert_eq!(verdict.fork.link, alices_head);
}
