//! Vault-level tests.
//!
//! End-to-end exercise of `Vault::init` → `Vault::save` → `Vault::open`
//! against an in-memory `BlobStore` + in-memory `VaultLog`. No iroh,
//! no disk.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use bytes::Bytes;
use zim_crypto::PrivateKey;

use crate::blobs::{BlobError, BlobStore};
use crate::fs::{AbsPath, ManifestError, Member};
use crate::linked_data::{Hash, Link};

use super::log::{leaf_tips, Head, VaultLog, VaultLogError};
use super::{Vault, VaultError, VaultId};

// -- in-memory test fixtures --

#[derive(Clone, Default)]
pub(super) struct MemBlobs(Arc<StdMutex<HashMap<Hash, Vec<u8>>>>);

#[async_trait]
impl BlobStore for MemBlobs {
    async fn get(&self, hash: &Hash) -> Result<Bytes, BlobError> {
        self.0
            .lock()
            .unwrap()
            .get(hash)
            .map(|v| Bytes::from(v.clone()))
            .ok_or_else(|| BlobError::NotFound(*hash))
    }

    async fn put(&self, data: Vec<u8>) -> Result<Hash, BlobError> {
        let hash = Hash::new(&data);
        self.0.lock().unwrap().insert(hash, data);
        Ok(hash)
    }

    async fn put_reader(
        &self,
        mut reader: Box<dyn std::io::Read + Send + 'static>,
    ) -> Result<Hash, BlobError> {
        let mut buf = Vec::new();
        reader
            .read_to_end(&mut buf)
            .map_err(|e| BlobError::Store(e.into()))?;
        self.put(buf).await
    }

    async fn stat(&self, hash: &Hash) -> Result<bool, BlobError> {
        Ok(self.0.lock().unwrap().contains_key(hash))
    }
}

#[derive(Debug, thiserror::Error)]
#[error("mem log error")]
pub(super) struct MemLogError;

#[derive(Debug, Clone)]
struct MemEntry {
    current: Link,
    previous: Option<Link>,
    height: u64,
}

#[derive(Debug, Clone, Default)]
pub(super) struct MemLog {
    inner: Arc<StdMutex<HashMap<VaultId, Vec<MemEntry>>>>,
    labels: Arc<StdMutex<HashMap<VaultId, String>>>,
}

/// A roster entry for `key`, as a sharer builds it from a verified
/// key agreement key.
pub(super) fn member(key: &PrivateKey) -> Member {
    Member {
        sign_id: key.public(),
        kem_pk: key.kem().public(),
    }
}

#[async_trait]
impl VaultLog for MemLog {
    type Error = MemLogError;

    async fn exists(&self, id: VaultId) -> Result<bool, VaultLogError<Self::Error>> {
        Ok(self.inner.lock().unwrap().contains_key(&id))
    }

    async fn heads(
        &self,
        id: VaultId,
        height: u64,
    ) -> Result<Vec<Link>, VaultLogError<Self::Error>> {
        Ok(self
            .inner
            .lock()
            .unwrap()
            .get(&id)
            .map(|entries| {
                entries
                    .iter()
                    .filter(|e| e.height == height)
                    .map(|e| e.current.clone())
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn append(
        &self,
        id: VaultId,
        name: String,
        current: Link,
        previous: Option<Link>,
        height: u64,
    ) -> Result<(), VaultLogError<Self::Error>> {
        self.labels.lock().unwrap().entry(id).or_insert(name);
        let mut inner = self.inner.lock().unwrap();
        let entries = inner.entry(id).or_default();
        if entries
            .iter()
            .any(|e| e.height == height && e.current == current)
        {
            return Err(VaultLogError::Conflict);
        }
        entries.push(MemEntry {
            current,
            previous,
            height,
        });
        Ok(())
    }

    async fn tips(&self, id: VaultId) -> Result<Vec<Head>, VaultLogError<Self::Error>> {
        let entries: Vec<_> = self
            .inner
            .lock()
            .unwrap()
            .get(&id)
            .map(|entries| {
                entries
                    .iter()
                    .map(|e| (Head::new(e.current.clone(), e.height), e.previous.clone()))
                    .collect()
            })
            .unwrap_or_default();
        Ok(leaf_tips(&entries))
    }

    async fn height(&self, id: VaultId) -> Result<u64, VaultLogError<Self::Error>> {
        self.inner
            .lock()
            .unwrap()
            .get(&id)
            .and_then(|entries| entries.iter().map(|e| e.height).max())
            .ok_or(VaultLogError::HeadNotFound(0))
    }

    async fn has(&self, id: VaultId, link: Link) -> Result<Vec<u64>, VaultLogError<Self::Error>> {
        Ok(self
            .inner
            .lock()
            .unwrap()
            .get(&id)
            .map(|entries| {
                entries
                    .iter()
                    .filter(|e| e.current == link)
                    .map(|e| e.height)
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn list_vaults(&self) -> Result<Vec<VaultId>, VaultLogError<Self::Error>> {
        Ok(self.inner.lock().unwrap().keys().copied().collect())
    }

    async fn prune(&self, id: VaultId, links: &[Link]) -> Result<(), VaultLogError<Self::Error>> {
        if let Some(entries) = self.inner.lock().unwrap().get_mut(&id) {
            entries.retain(|e| !links.contains(&e.current));
        }
        Ok(())
    }

    async fn label(&self, id: VaultId) -> Result<Option<String>, VaultLogError<Self::Error>> {
        Ok(self.labels.lock().unwrap().get(&id).cloned())
    }

    async fn set_label(
        &self,
        id: VaultId,
        label: String,
    ) -> Result<(), VaultLogError<Self::Error>> {
        self.labels.lock().unwrap().insert(id, label);
        Ok(())
    }
}

// -- tests --

#[tokio::test]
async fn init_then_open_roundtrips_content() {
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let owner = PrivateKey::generate();

    let mut vault = Vault::init("rt".to_string(), &owner, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = vault.id();

    let path = AbsPath::new("/readme.md").unwrap();
    vault
        .fs()
        .add(&path, Cursor::new(b"hello vault"))
        .await
        .unwrap();
    vault.save().await.expect("save");

    let reopened = Vault::open(id, blobs, log, &owner).await.expect("open");
    let bytes = reopened.fs().cat(&path).await.unwrap();
    assert_eq!(bytes, b"hello vault");
    assert_eq!(reopened.height(), 1);
}

#[tokio::test]
async fn save_increments_height_and_chains_previous() {
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let owner = PrivateKey::generate();

    let mut vault = Vault::init("rt".to_string(), &owner, blobs, log.clone())
        .await
        .expect("init");
    let id = vault.id();
    assert_eq!(vault.height(), 0);

    vault
        .fs()
        .mkdir(&AbsPath::new("/a").unwrap(), false)
        .await
        .unwrap();
    let _link1 = vault.save().await.expect("save 1");
    assert_eq!(vault.height(), 1);

    vault
        .fs()
        .mkdir(&AbsPath::new("/a/b").unwrap(), false)
        .await
        .unwrap();
    let _link2 = vault.save().await.expect("save 2");
    assert_eq!(vault.height(), 2);

    assert_eq!(log.height(id).await.unwrap(), 2);
}

#[tokio::test]
async fn history_walks_chain_backward() {
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let owner = PrivateKey::generate();

    let mut vault = Vault::init("rt".to_string(), &owner, blobs, log)
        .await
        .expect("init");
    for n in 1..=4 {
        let path = AbsPath::new(format!("/f{n}.txt")).unwrap();
        vault.fs().add(&path, Cursor::new(b"x")).await.unwrap();
        vault.save().await.unwrap();
    }

    let entries = vault.history(None, 10).await.unwrap();
    let heights: Vec<u64> = entries.iter().map(|e| e.height).collect();
    assert_eq!(heights, vec![4, 3, 2, 1, 0]);
}

#[tokio::test]
async fn identical_vaults_get_distinct_ids() {
    // Alice creates two vaults with the SAME name, SAME (empty)
    // content, SAME key. The genesis nonce must keep their derived
    // ids distinct — identity can't depend on content uniqueness.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();

    let v1 = Vault::init("demo".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init v1");
    let v2 = Vault::init("demo".to_string(), &alice, blobs, log)
        .await
        .expect("init v2");

    assert_ne!(
        v1.id(),
        v2.id(),
        "identical-content vaults must not collide"
    );
}

#[tokio::test]
async fn vault_id_is_genesis_blob_hash() {
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();

    let vault = Vault::init("demo".to_string(), &alice, blobs, log)
        .await
        .expect("init");

    // At genesis the manifest link IS the genesis link, so the id
    // must equal its hash. This is the self-certification anchor —
    // any chain can be verified against the id by walking to genesis.
    assert_eq!(
        vault.id(),
        VaultId::from_genesis_link(vault.manifest_link())
    );
}

#[tokio::test]
async fn genesis_seals_to_every_device_and_lists_the_hub_for_sync() {
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice_daemon = PrivateKey::generate();
    let alice_laptop = PrivateKey::generate();
    let alice_browser = PrivateKey::generate();
    let hub = PrivateKey::generate();

    // Alice's daemon creates a vault for her whole account, mirrored
    // on her hub.
    let vault = Vault::init_with(
        "notes".to_string(),
        &alice_daemon,
        &[member(&alice_laptop), member(&alice_browser)],
        &[hub.public()],
        blobs.clone(),
        log.clone(),
    )
    .await
    .expect("init");

    // Still a single genesis head, with one share per device and
    // none for the hub.
    assert_eq!(vault.manifest().height(), 0);
    assert_eq!(vault.manifest().shares().len(), 3);
    let info = vault.info();
    assert_eq!(info.members.len(), 3);
    assert_eq!(info.sync, vec![hub.public()]);
    assert_eq!(info.name, "notes");

    // Every device can open it from genesis; the hub cannot.
    let id = vault.id();
    for device in [&alice_laptop, &alice_browser] {
        let opened = Vault::open(id, blobs.clone(), log.clone(), device)
            .await
            .expect("device opens the vault");
        assert!(opened.roster().is_member(&alice_daemon.public()));
    }
    let as_hub: Result<Vault<MemBlobs, MemLog>, _> = Vault::open(id, blobs, log, &hub).await;
    assert!(matches!(
        as_hub,
        Err(VaultError::Manifest(ManifestError::NotAMember))
    ));
}

#[tokio::test]
async fn a_vault_that_arrives_without_a_label_gets_a_default_one() {
    // Bob's log has never heard of the vault: Alice's label stays on
    // her side, and Bob sees a placeholder until he renames it.
    let blobs = MemBlobs::default();
    let alice = PrivateKey::generate();
    let bob = PrivateKey::generate();
    let alices = Vault::init_with(
        "tax returns".to_string(),
        &alice,
        &[member(&bob)],
        &[],
        blobs.clone(),
        MemLog::default(),
    )
    .await
    .expect("init");
    let id = alices.id();

    let bobs_log = MemLog::default();
    let bobs = Vault::open_with_head(
        id,
        alices.manifest_link().clone(),
        blobs.clone(),
        bobs_log.clone(),
        &bob,
    )
    .await
    .expect("bob opens");
    assert_eq!(bobs.label(), super::default_label(id));
    assert!(bobs.label().starts_with("vault-"));

    // -- Bob renames it; the label is his alone --
    bobs_log
        .set_label(id, "alice's taxes".into())
        .await
        .unwrap();
    let bobs = Vault::open_with_head(id, alices.manifest_link().clone(), blobs, bobs_log, &bob)
        .await
        .expect("bob reopens");
    assert_eq!(bobs.label(), "alice's taxes");
    assert_eq!(alices.label(), "tax returns");
}

#[tokio::test]
async fn open_errors_when_caller_has_no_share() {
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let bob = PrivateKey::generate();

    let alice_vault = Vault::init("shared".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = alice_vault.id();

    let result: Result<Vault<MemBlobs, MemLog>, _> = Vault::open(id, blobs, log, &bob).await;
    match result {
        Err(VaultError::Manifest(ManifestError::NotAMember)) => {}
        Err(other) => panic!("expected NotAMember, got {other:?}"),
        Ok(_) => panic!("expected NotAMember, got Ok"),
    }
}

#[tokio::test]
async fn refresh_fast_forwards_a_stale_handle() {
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();

    // Alice creates a vault and opens it twice — a "laptop" handle and a
    // "browser" handle over the same stores.
    let mut laptop = Vault::init("ff".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = laptop.id();
    let mut browser = Vault::open(id, blobs, log, &alice).await.expect("open");

    // The browser is current: refresh is a no-op.
    assert!(!browser.refresh().await.expect("refresh (current)"));

    // The laptop advances the head while the browser holds its old view.
    let path = AbsPath::new("/news.md").unwrap();
    laptop
        .fs()
        .add(&path, Cursor::new(b"laptop wrote this"))
        .await
        .unwrap();
    laptop.save().await.expect("laptop save");

    // Refresh fast-forwards the browser to the laptop's head.
    assert!(browser.refresh().await.expect("refresh (stale)"));
    assert_eq!(browser.height(), 1);
    let bytes = browser.fs().cat(&path).await.unwrap();
    assert_eq!(bytes, b"laptop wrote this");

    // The browser can now save on top without conflicting.
    browser
        .fs()
        .add(&AbsPath::new("/reply.md").unwrap(), Cursor::new(b"seen"))
        .await
        .unwrap();
    browser.save().await.expect("browser save after refresh");
    assert_eq!(browser.height(), 2);
}

// ── Pins ─────────────────────────────────────────────────────────────────

#[tokio::test]
async fn each_version_pins_exactly_the_blobs_it_references() {
    // Alice writes /a and saves, then writes /a twice more and saves
    // again. The middle write never reaches a manifest, so no version
    // may pin it. Each version pins exactly: its live file blob, its
    // ops-log blob, and the previous manifest blob.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let mut vault = Vault::init("pins".to_string(), &alice, blobs, log)
        .await
        .expect("init");
    let path = AbsPath::new("/a").unwrap();

    async fn file_blob(vault: &Vault<MemBlobs, MemLog>, path: &AbsPath) -> Hash {
        vault
            .fs()
            .get_entry_at_path(path)
            .await
            .unwrap()
            .unwrap()
            .link()
            .hash()
    }
    let expected = |file: Hash, vault: &Vault<MemBlobs, MemLog>| {
        let m = vault.manifest();
        let mut want = std::collections::BTreeSet::from([file, m.ops().hash()]);
        want.insert(m.previous().hash());
        want
    };
    let actual = |vault: &Vault<MemBlobs, MemLog>| {
        vault
            .manifest()
            .pins()
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
    };

    // Version 1: one write.
    vault.fs().add(&path, Cursor::new(b"v1")).await.unwrap();
    let genesis_link = vault.manifest_link().clone();
    vault.save().await.expect("save 1");
    let v1 = file_blob(&vault, &path).await;
    assert_eq!(actual(&vault), expected(v1, &vault), "version 1 pins");
    assert_eq!(*vault.manifest().previous(), genesis_link);

    // Version 2: two writes, the first of which is never saved.
    vault.fs().add(&path, Cursor::new(b"v2")).await.unwrap();
    let v2 = file_blob(&vault, &path).await;
    vault.fs().add(&path, Cursor::new(b"v3")).await.unwrap();
    let v3 = file_blob(&vault, &path).await;
    assert_ne!(v2, v3);
    vault.save().await.expect("save 2");

    let pins = actual(&vault);
    assert_eq!(pins, expected(v3, &vault), "version 2 pins");
    assert!(!pins.contains(&v1), "the superseded saved blob is unpinned");
    assert!(!pins.contains(&v2), "the unsaved intermediate is unpinned");

    // Version 3, from a fresh open: the per-version pins (ops log,
    // previous manifest) loaded off version 2 must not be carried
    // forward as if they were content.
    let (id, blobs, log) = (vault.id(), vault.blobs().clone(), vault.log().clone());
    let mut reopened = Vault::open(id, blobs, log, &alice).await.expect("open");
    reopened.fs().add(&path, Cursor::new(b"v4")).await.unwrap();
    reopened.save().await.expect("save 3");
    let v4 = file_blob(&reopened, &path).await;
    assert_eq!(actual(&reopened), expected(v4, &reopened), "version 3 pins");

    // Version 4: a removed subtree takes its file pins with it. Only
    // this version's ops log and predecessor remain.
    let nested = AbsPath::new("/dir/sub/b").unwrap();
    reopened
        .fs()
        .mkdir(&AbsPath::new("/dir/sub").unwrap(), true)
        .await
        .unwrap();
    reopened
        .fs()
        .add(&nested, Cursor::new(b"nested"))
        .await
        .unwrap();
    reopened.fs().rm(&path).await.unwrap();
    reopened
        .fs()
        .rm(&AbsPath::new("/dir").unwrap())
        .await
        .unwrap();
    reopened.save().await.expect("save 4");
    let m = reopened.manifest();
    let want = std::collections::BTreeSet::from([m.ops().hash(), m.previous().hash()]);
    assert_eq!(
        actual(&reopened),
        want,
        "version 4 pins: nothing but bookkeeping"
    );
}

// ── Root ratchet + share lifecycle ───────────────────────────────────────

#[tokio::test]
async fn saves_advance_the_root_without_reminting_shares() {
    // Alice saves twice. The root key moves each time, but her share —
    // the sealed ratchet STATE — is untouched: she derives the new keys.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let mut vault = Vault::init("r".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = vault.id();
    let shares_at_genesis = vault.manifest().shares().to_vec();
    assert_eq!(shares_at_genesis.len(), 1);

    for (i, body) in [&b"one"[..], &b"two"[..]].iter().enumerate() {
        vault
            .fs()
            .add(&AbsPath::new("/n.md").unwrap(), Cursor::new(*body))
            .await
            .unwrap();
        vault.save().await.expect("save");
        assert_eq!(vault.height(), i as u64 + 1);
        assert_eq!(
            vault.manifest().shares(),
            shares_at_genesis,
            "save {} did not re-mint",
            i + 1
        );
    }

    // Reopening derives the current root key from the genesis-sealed state.
    let reopened = Vault::open(id, blobs, log, &alice).await.expect("open");
    assert_eq!(reopened.height(), 2);
    assert_eq!(
        reopened
            .fs()
            .cat(&AbsPath::new("/n.md").unwrap())
            .await
            .unwrap(),
        b"two"
    );
}

#[tokio::test]
async fn a_newcomer_is_sealed_at_the_grant_and_reads_from_there() {
    // Alice writes, saves, then grants Bob. His share is sealed on the
    // spot with the live root state — the current height — and the
    // next save needs no re-sealing: he derives its key himself.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let bob = PrivateKey::generate();
    let mut vault = Vault::init("g".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = vault.id();
    let path = AbsPath::new("/a.md").unwrap();
    vault
        .fs()
        .add(&path, Cursor::new(b"for bob"))
        .await
        .unwrap();
    vault.save().await.expect("save 1");

    vault.add_member(member(&bob)).expect("grant");
    vault.save().await.expect("save 2 publishes bob's share");
    let shares_at_grant = vault.manifest().shares().to_vec();
    assert_eq!(shares_at_grant.len(), 2);

    vault.save().await.expect("save 3");
    assert_eq!(
        vault.manifest().shares(),
        shares_at_grant,
        "a later save did not touch the shares"
    );

    let bobs = Vault::open(id, blobs, log, &bob).await.expect("bob opens");
    assert_eq!(bobs.height(), 3);
    assert_eq!(bobs.fs().cat(&path).await.unwrap(), b"for bob");
}

#[tokio::test]
async fn alices_web_key_shares_an_existing_vault_with_her_new_laptop() {
    // Alice's browser made "notes" before her laptop enrolled, so genesis
    // never sealed to the laptop. The enroll wizard grants it afterwards.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice_browser = PrivateKey::generate();
    let alice_laptop = PrivateKey::generate();
    let mut vault = Vault::init(
        "notes".to_string(),
        &alice_browser,
        blobs.clone(),
        log.clone(),
    )
    .await
    .expect("init");
    let id = vault.id();
    let path = AbsPath::new("/todo.md").unwrap();
    vault
        .fs()
        .add(&path, Cursor::new(b"buy milk"))
        .await
        .unwrap();
    vault.save().await.expect("save");

    // Before the grant the laptop has no way in.
    assert!(Vault::open(id, blobs.clone(), log.clone(), &alice_laptop)
        .await
        .is_err());

    // The wizard makes the laptop a member and saves one version.
    assert!(vault.grant(member(&alice_laptop)).expect("grant"));
    vault.save().await.expect("save the grant");
    assert_eq!(vault.height(), 2);

    // The laptop opens it and reads what was there before it enrolled.
    let laptops = Vault::open(id, blobs.clone(), log.clone(), &alice_laptop)
        .await
        .expect("laptop opens");
    assert_eq!(laptops.fs().cat(&path).await.unwrap(), b"buy milk");

    // A second run of the wizard finds the share and does nothing.
    let mut again = Vault::open(id, blobs, log, &alice_browser)
        .await
        .expect("browser reopens");
    assert!(!again.grant(member(&alice_laptop)).expect("regrant"));
    assert_eq!(again.height(), 2, "no new version");
}

#[tokio::test]
async fn revoking_bob_reseeds_the_root_lineage() {
    // Bob could derive every later key from his sealed state, so revoking
    // him re-seeds the root and re-seals the new lineage to Alice.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let bob = PrivateKey::generate();
    let mut vault = Vault::init("rv".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = vault.id();
    vault.add_member(member(&bob)).expect("grant");
    vault.save().await.expect("save 1");
    Vault::open(id, blobs.clone(), log.clone(), &bob)
        .await
        .expect("bob can open while granted");
    let shares_before = vault.manifest().shares().to_vec();
    assert_eq!(shares_before.len(), 2);

    assert!(vault.remove_member(&bob.public()).expect("revoke"));
    assert!(!vault.roster().is_member(&bob.public()));
    vault
        .fs()
        .add(
            &AbsPath::new("/secret.md").unwrap(),
            Cursor::new(b"not for bob"),
        )
        .await
        .unwrap();
    vault.save().await.expect("save 2 on the new lineage");
    // One share is left, and it is a new one: Alice re-sealed on the
    // new lineage.
    let shares_after = vault.manifest().shares();
    assert_eq!(shares_after.len(), 1);
    assert!(!shares_before.contains(&shares_after[0]));

    // Bob is gone…
    let result: Result<Vault<MemBlobs, MemLog>, _> =
        Vault::open(id, blobs.clone(), log.clone(), &bob).await;
    assert!(matches!(
        result,
        Err(VaultError::Manifest(ManifestError::NotAMember))
    ));

    // …and Alice reads the new version off the NEW lineage.
    let reopened = Vault::open(id, blobs, log, &alice)
        .await
        .expect("alice opens");
    assert_eq!(
        reopened
            .fs()
            .cat(&AbsPath::new("/secret.md").unwrap())
            .await
            .unwrap(),
        b"not for bob"
    );
}

// -- reading + restoring history --

#[tokio::test]
async fn alice_restores_a_note_she_overwrote() {
    // Alice writes a note, then clobbers it. The old text is unreachable
    // from the live tree, but the version before the overwrite still
    // holds it — and restoring is just writing it forward.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let mut live = Vault::init("h".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = live.id();
    let note = AbsPath::new("/plan.md").unwrap();

    // -- v1: the good draft; v2: the overwrite --
    live.fs()
        .add(&note, Cursor::new(b"the good draft"))
        .await
        .unwrap();
    live.save().await.expect("save 1");
    live.fs().add(&note, Cursor::new(b"oops")).await.unwrap();
    live.save().await.expect("save 2");

    // -- browse v1: it reads exactly as it was --
    let v1 = Vault::open_at(id, 1, blobs.clone(), log.clone(), &alice)
        .await
        .expect("open v1");
    assert_eq!(v1.height(), 1);
    let old = v1.fs().cat(&note).await.unwrap();
    assert_eq!(old, b"the good draft");

    // -- restore: a normal save on the live handle, appended at v3 --
    live.fs().add(&note, Cursor::new(old)).await.unwrap();
    live.save().await.expect("save 3 restores");
    assert_eq!(live.height(), 3);
    assert_eq!(live.fs().cat(&note).await.unwrap(), b"the good draft");

    // The overwrite is still in the chain — restore never rewrites it.
    let v2 = Vault::open_at(id, 2, blobs, log, &alice)
        .await
        .expect("open v2");
    assert_eq!(v2.fs().cat(&note).await.unwrap(), b"oops");
}

#[tokio::test]
async fn bob_reads_history_only_from_his_grant_onward() {
    // Bob is granted at v1. Versions from there on carry his share;
    // genesis predates him and stays sealed.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let bob = PrivateKey::generate();
    let mut vault = Vault::init("g".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = vault.id();
    vault.add_member(member(&bob)).expect("grant");
    vault
        .fs()
        .add(&AbsPath::new("/a.md").unwrap(), Cursor::new(b"hi bob"))
        .await
        .unwrap();
    vault.save().await.expect("save 1");

    let before: Result<Vault<MemBlobs, MemLog>, _> =
        Vault::open_at(id, 0, blobs.clone(), log.clone(), &bob).await;
    assert!(matches!(
        before,
        Err(VaultError::Manifest(ManifestError::NotAMember))
    ));

    let at_grant = Vault::open_at(id, 1, blobs, log, &bob)
        .await
        .expect("bob opens v1");
    assert_eq!(
        at_grant
            .fs()
            .cat(&AbsPath::new("/a.md").unwrap())
            .await
            .unwrap(),
        b"hi bob"
    );
}

#[tokio::test]
async fn alice_still_reads_history_from_before_a_revocation() {
    // Revoking Bob re-seeds the root lineage. Alice's old share rides
    // along in the old manifests, so the pre-revocation versions stay
    // readable to her.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let bob = PrivateKey::generate();
    let mut vault = Vault::init("rv".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = vault.id();
    let note = AbsPath::new("/old.md").unwrap();
    vault.add_member(member(&bob)).expect("grant");
    vault
        .fs()
        .add(&note, Cursor::new(b"shared era"))
        .await
        .unwrap();
    vault.save().await.expect("save 1");

    vault.remove_member(&bob.public()).expect("revoke");
    vault.fs().rm(&note).await.unwrap();
    vault.save().await.expect("save 2 on the new lineage");

    let v1 = Vault::open_at(id, 1, blobs, log, &alice)
        .await
        .expect("alice opens v1");
    assert_eq!(v1.fs().cat(&note).await.unwrap(), b"shared era");
}

#[tokio::test]
async fn alice_sees_which_files_changed_since_an_old_version() {
    // v1 holds two notes. Alice rewrites one and leaves the other alone.
    // Against v1, the untouched note is the same revision (nothing to
    // restore); the rewritten one isn't — even once its old text is
    // restored, because that restore is a new revision.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let mut live = Vault::init("d".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = live.id();
    let kept = AbsPath::new("/kept.md").unwrap();
    let edited = AbsPath::new("/edited.md").unwrap();

    // -- v1: both notes; v2: edit one --
    live.fs().add(&kept, Cursor::new(b"same")).await.unwrap();
    live.fs()
        .add(&edited, Cursor::new(b"before"))
        .await
        .unwrap();
    live.save().await.expect("save 1");
    live.fs().add(&edited, Cursor::new(b"after")).await.unwrap();
    live.save().await.expect("save 2");

    let v1 = Vault::open_at(id, 1, blobs, log, &alice)
        .await
        .expect("open v1");
    let same = async |v: &Vault<MemBlobs, MemLog>, path: &AbsPath| {
        let then = v1.fs().get_entry_at_path(path).await.unwrap().unwrap();
        let now = v.fs().get_entry_at_path(path).await.unwrap().unwrap();
        then.is_same_file_revision(&now)
    };

    // -- compare v1 against the live head --
    assert!(same(&live, &kept).await, "untouched note is unchanged");
    assert!(!same(&live, &edited).await, "rewritten note changed");

    // -- restoring the old text is itself a new revision --
    live.fs()
        .add(&edited, Cursor::new(b"before"))
        .await
        .unwrap();
    live.save().await.expect("save 3 restores");
    assert!(!same(&live, &edited).await);

    // -- directories are never "unchanged" files --
    live.fs()
        .mkdir(&AbsPath::new("/dir").unwrap(), false)
        .await
        .unwrap();
    let dir = live
        .fs()
        .get_entry_at_path(&AbsPath::new("/dir").unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(!dir.is_same_file_revision(&dir));
}

#[tokio::test]
async fn a_detached_share_reads_every_later_version_without_joining_the_vault() {
    // Alice publishes her vault to a hub: she seals the root state to the
    // hub's key but keeps the hub off the manifest.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let hub = PrivateKey::generate();
    let mut vault = Vault::init("site".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = vault.id();
    let grant = vault
        .detached_share(&hub.kem().public())
        .expect("seal to hub");
    assert!(!vault.manifest().shares().contains(&grant));
    assert!(!vault.roster().is_member(&hub.public()));

    // Alice keeps writing after she published.
    vault
        .fs()
        .add(&AbsPath::new("/index.html").unwrap(), Cursor::new(b"hello"))
        .await
        .unwrap();
    vault.save().await.expect("save 1");

    // The hub reads the new version through its grant…
    let head = vault.manifest_link().clone();
    let mirror = Vault::open_with_share(id, head, blobs.clone(), log.clone(), &hub, &grant)
        .await
        .expect("hub opens through its grant");
    let page = mirror
        .fs()
        .cat(&AbsPath::new("/index.html").unwrap())
        .await
        .unwrap();
    assert_eq!(page, b"hello");

    // …but it is no member: a plain open finds no share for it.
    let as_member: Result<Vault<MemBlobs, MemLog>, _> =
        Vault::open(id, blobs.clone(), log.clone(), &hub).await;
    assert!(matches!(
        as_member,
        Err(VaultError::Manifest(ManifestError::NotAMember))
    ));
}

#[tokio::test]
async fn revoking_anyone_retires_a_detached_share() {
    // Alice publishes, then revokes Bob. The re-seeded lineage cuts the
    // hub off too: it can no longer open the head.
    let blobs = MemBlobs::default();
    let log = MemLog::default();
    let alice = PrivateKey::generate();
    let bob = PrivateKey::generate();
    let hub = PrivateKey::generate();
    let mut vault = Vault::init("site".to_string(), &alice, blobs.clone(), log.clone())
        .await
        .expect("init");
    let id = vault.id();
    vault.add_member(member(&bob)).expect("grant bob");
    vault.save().await.expect("save 1");
    let grant = vault
        .detached_share(&hub.kem().public())
        .expect("seal to hub");

    vault.remove_member(&bob.public()).expect("revoke bob");
    vault.save().await.expect("save 2 on the new lineage");

    let head = vault.manifest_link().clone();
    let result: Result<Vault<MemBlobs, MemLog>, _> =
        Vault::open_with_share(id, head, blobs, log, &hub, &grant).await;
    assert!(
        result.is_err(),
        "a re-seeded vault must not open for the hub"
    );
}
