//! `Vault<B, L>` — the persistent vault.
//!
//! Wraps the last saved [`Manifest`], the working [`Roster`] and sealed
//! shares that the next save will carry, the local peer's
//! [`PrivateKey`] (used to sign manifests and open the peer's share of
//! the root ratchet), the in-memory [`Fs`] tree, and a handle to the
//! vault [`Log`](VaultLog).
//!
//! Generic over the blob store and the log, with no iroh dependency
//! and no sync orchestration — those layers live one tier up. The
//! browser/wasm port consumes this same type via an HTTP-backed
//! blob store and HTTP-backed log.
//!
//! The manifest format and the rules for accepting someone else's
//! manifests are specified in `docs/architecture/vaults/manifest.md`;
//! the rules live in [`validate`].

pub mod chain;
pub mod error;
pub mod history;
pub mod id;
pub mod log;
pub mod resolved;
pub mod validate;

#[cfg(test)]
mod tests;

pub use error::VaultError;
pub use history::{Access, HistoryEntry, VersionSummary};
pub use id::VaultId;
pub use log::{leaf_tips, Head, VaultLog, VaultLogError};

use zim_crypto::{EntryRatchet, KemPublicKey, PrivateKey, PublicKey, SealedShare};

use crate::blobs::BlobStore;
use crate::fs::{Fs, Manifest, ManifestBody, ManifestError, Member, OpenManifest, Roster};
use crate::linked_data::Link;

/// A persistent vault: the signed manifest chain plus the in-memory
/// [`Fs`] working copy.
///
/// Generic over `B: BlobStore` (where manifest + content blobs live)
/// and `L: VaultLog` (which link is current). Cheap to clone — the
/// inner Fs is `Arc`-shared; the manifest is plain data.
#[derive(Clone)]
pub struct Vault<B: BlobStore, L: VaultLog> {
    id: VaultId,
    /// This peer's local name for the vault. Never leaves the peer.
    label: String,
    /// The last saved (or loaded) manifest.
    manifest: Manifest,
    manifest_link: Link,
    /// Who wrote `manifest`.
    author: PublicKey,
    /// The roster the NEXT save will seal. Equals the loaded
    /// manifest's roster until a membership change.
    roster: Roster,
    /// The shares the NEXT save will carry.
    shares: Vec<SealedShare>,
    private_key: PrivateKey,
    /// The live root ratchet. Its key encrypts the root dir, the ops
    /// log and the roster; a save advances it first. Tracks the
    /// manifest's height (shares only need re-sealing on a re-seed).
    root_ratchet: EntryRatchet,
    fs: Fs<B>,
    log: L,
}

/// What a front end needs to know about an open vault: its identity
/// and who is on it. Members and sync peers come from the decrypted
/// roster — only a member can produce one of these.
#[derive(Clone, Debug, PartialEq)]
pub struct VaultInfo {
    pub id: VaultId,
    /// This peer's local label for the vault.
    pub name: String,
    pub height: u64,
    /// Link of the manifest this handle is at.
    pub manifest: Link,
    /// Who wrote the current manifest.
    pub author: PublicKey,
    /// Everyone who can read and write.
    pub members: Vec<PublicKey>,
    /// Peers that hold the vault without being members (hubs, mirrors).
    pub sync: Vec<PublicKey>,
}

/// The label a vault gets when it arrives without one (by sync).
pub fn default_label(id: VaultId) -> String {
    format!("vault-{}", &id.to_string()[..8])
}

impl<B: BlobStore, L: VaultLog> Vault<B, L> {
    // -- Constructors --

    /// Mint a fresh vault owned by `owner`, with the local label `label`.
    ///
    /// Generates the root ratchet, mints an empty root dir blob, builds,
    /// signs and persists the genesis manifest, and appends the genesis
    /// entry to the log. The vault id is the hash of the genesis
    /// manifest blob.
    pub async fn init(
        label: String,
        owner: &PrivateKey,
        blobs: B,
        log: L,
    ) -> Result<Self, VaultError<L::Error>> {
        Self::init_with(label, owner, &[], &[], blobs, log).await
    }

    /// [`init`](Self::init), plus `members` sealed in and `sync` peers
    /// listed from genesis — so the vault is a single height-0 head
    /// instead of a genesis followed by an immediate membership save.
    /// The owner is always a member; listing it again is harmless.
    pub async fn init_with(
        label: String,
        owner: &PrivateKey,
        members: &[Member],
        sync: &[PublicKey],
        blobs: B,
        log: L,
    ) -> Result<Self, VaultError<L::Error>> {
        let root_ratchet = EntryRatchet::seed();
        let owner_pubkey = owner.public();

        let (fs, root_link) = Fs::init_tree(owner_pubkey, &root_ratchet, blobs).await?;

        let mut body = ManifestBody::genesis(root_link);
        let mut roster = Roster::new();
        roster.add_member(owner_pubkey, owner.kem().public());
        for member in members {
            roster.add_member(member.sign_id, member.kem_pk.clone());
        }
        for node in sync {
            roster.add_sync(*node);
        }
        for member in roster.members() {
            body.shares.push(
                SealedShare::seal(&root_ratchet, 0, &member.kem_pk, &body.nonce)
                    .map_err(ManifestError::from)?,
            );
        }
        // Snapshot the metadata pack so the genesis manifest is
        // self-contained — every dir body the root references is
        // embedded.
        body.metadata = fs.blobs().snapshot_metadata();

        let manifest = Manifest::seal(body, &roster, 0, &root_ratchet, owner)?;
        // Manifests go through the inner store of the Fs's ContentStore:
        // they are their own format, not a metadata-pack entry.
        let manifest_link = fs.blobs().inner().put_cbor(&manifest).await?;

        // Identity is the genesis blob's hash — derived, not chosen.
        let id = VaultId::from_genesis_link(&manifest_link);

        log.append(id, label.clone(), manifest_link.clone(), None, 0)
            .await?;

        Ok(Self {
            id,
            label,
            shares: manifest.shares().to_vec(),
            manifest,
            manifest_link,
            author: owner_pubkey,
            roster,
            private_key: owner.clone(),
            fs,
            root_ratchet,
            log,
        })
    }

    /// Open an existing vault at the log's current head.
    ///
    /// Reads the head link from `log`, fetches the manifest blob from
    /// `blobs`, opens it with `secret_key` (trial-decrypting the
    /// shares), then loads the Fs. Fails with
    /// `VaultError::Manifest(ManifestError::NotAMember)` when no share
    /// opens — which is how a hub learns it holds the vault
    /// without being a member.
    pub async fn open(
        id: VaultId,
        blobs: B,
        log: L,
        secret_key: &PrivateKey,
    ) -> Result<Self, VaultError<L::Error>> {
        let head = log.head(id, None).await?;
        Self::open_with_head(id, head.link, blobs, log, secret_key).await
    }

    /// Open the vault as it was at `height`: a read-only view of the
    /// tree that version's manifest pointed at. Fails when the log has
    /// no entry at `height`, or when the caller's share was sealed
    /// after it (history before a grant stays unreadable).
    ///
    /// Do not write through the returned handle — a save would fork the
    /// chain from an old height.
    pub async fn open_at(
        id: VaultId,
        height: u64,
        blobs: B,
        log: L,
        secret_key: &PrivateKey,
    ) -> Result<Self, VaultError<L::Error>> {
        let head = log.head(id, Some(height)).await?;
        Self::open_with_head(id, head.link, blobs, log, secret_key).await
    }

    /// Open a vault whose head link is already known. Used by the
    /// sync-bootstrap path: a peer just learned `head_link` and has
    /// downloaded the manifest blob, but the log hasn't been populated
    /// yet. The caller appends afterward.
    pub async fn open_with_head(
        id: VaultId,
        head_link: Link,
        blobs: B,
        log: L,
        secret_key: &PrivateKey,
    ) -> Result<Self, VaultError<L::Error>> {
        let manifest: Manifest = blobs.get_cbor(&head_link).await?;
        let open = manifest.open(secret_key)?;
        Self::load(id, manifest, open, head_link, blobs, log, secret_key).await
    }

    /// Open an existing vault with a share held *outside* its manifest
    /// (a detached share, see [`Self::detached_share`]). The share must
    /// be sealed to `secret_key`'s KEM key; the holder is not a member
    /// and must not write through the handle.
    pub async fn open_with_share(
        id: VaultId,
        head_link: Link,
        blobs: B,
        log: L,
        secret_key: &PrivateKey,
        share: &SealedShare,
    ) -> Result<Self, VaultError<L::Error>> {
        let manifest: Manifest = blobs.get_cbor(&head_link).await?;
        let open = manifest.open_with_share(share, &secret_key.kem())?;
        Self::load(id, manifest, open, head_link, blobs, log, secret_key).await
    }

    /// Shared tail of the open paths: load the working tree for an
    /// opened manifest and assemble the handle.
    async fn load(
        id: VaultId,
        manifest: Manifest,
        open: OpenManifest,
        head_link: Link,
        blobs: B,
        log: L,
        secret_key: &PrivateKey,
    ) -> Result<Self, VaultError<L::Error>> {
        let fs = Fs::load_tree(
            manifest.root(),
            open.root_ratchet.clone(),
            manifest.metadata().clone(),
            manifest.file_pins(),
            open.ops_clock,
            secret_key.public(),
            blobs,
        )
        .await?;
        let label = log.label(id).await?.unwrap_or_else(|| default_label(id));

        Ok(Self {
            id,
            label,
            shares: manifest.shares().to_vec(),
            manifest,
            manifest_link: head_link,
            author: open.author,
            roster: open.roster,
            private_key: secret_key.clone(),
            fs,
            root_ratchet: open.root_ratchet,
            log,
        })
    }

    // -- Accessors --

    pub fn id(&self) -> VaultId {
        self.id
    }

    pub fn private_key(&self) -> &PrivateKey {
        &self.private_key
    }

    /// This peer's local label for the vault.
    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn height(&self) -> u64 {
        self.manifest.height()
    }

    /// The last saved (or loaded) manifest — the sealed, on-the-wire
    /// value. Members and sync peers are in [`Self::roster`].
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The working roster: the loaded manifest's, plus any membership
    /// changes not yet saved.
    pub fn roster(&self) -> &Roster {
        &self.roster
    }

    /// Who wrote the manifest this handle is at.
    pub fn author(&self) -> &PublicKey {
        &self.author
    }

    /// The vault as a front end shows it: identity, position and who is
    /// on it. Every listing reads this instead of picking fields off
    /// the manifest.
    pub fn info(&self) -> VaultInfo {
        VaultInfo {
            id: self.id,
            name: self.label.clone(),
            height: self.manifest.height(),
            manifest: self.manifest_link.clone(),
            author: self.author,
            members: self.roster.member_ids().copied().collect(),
            sync: self.roster.sync().copied().collect(),
        }
    }

    /// Content-addressed link to the current manifest blob.
    pub fn manifest_link(&self) -> &Link {
        &self.manifest_link
    }

    pub fn fs(&self) -> &Fs<B> {
        &self.fs
    }

    pub fn log(&self) -> &L {
        &self.log
    }

    /// Borrow the underlying blob store (the inner store of the Fs's
    /// `ContentStore`).
    pub fn blobs(&self) -> &B {
        self.fs.blobs().inner()
    }

    /// Canonical head — the link + height the log is currently at for
    /// this vault.
    pub async fn head(&self) -> Result<Head, VaultLogError<L::Error>> {
        self.log.head(self.id(), None).await
    }

    pub async fn exists(&self) -> Result<bool, VaultLogError<L::Error>> {
        self.log.exists(self.id()).await
    }

    // -- Save --

    /// Persist the current Fs state + working roster as a new manifest,
    /// append it to the log, and return the new link.
    ///
    /// Shares are untouched by a save: the root ratchet advances and
    /// every member re-derives the new key from the state already
    /// sealed to them (`inc_by(height − sealed_at)`). Only a revocation
    /// re-seeds the lineage and re-seals.
    pub async fn save(&mut self) -> Result<Link, VaultError<L::Error>> {
        self.root_ratchet = self.root_ratchet.advanced();
        let previous_link = self.manifest_link.clone();
        let new_height = self.manifest.height() + 1;
        let prior_root_hash = self.manifest.root().hash();

        let tree = self
            .fs
            .save_tree(prior_root_hash, &self.root_ratchet)
            .await?;

        // Pins: tree-level pins + the previous manifest link.
        let mut pins = tree.pins;
        pins.insert(previous_link.hash());

        let body = ManifestBody {
            version: self.manifest.version(),
            nonce: *self.manifest.nonce(),
            height: new_height,
            previous: previous_link.clone(),
            root: tree.root_link.clone(),
            ops: tree.ops_log_link,
            pins,
            metadata: tree.metadata,
            shares: self.shares.clone(),
        };
        let manifest = Manifest::seal(
            body,
            &self.roster,
            tree.ops_clock,
            &self.root_ratchet,
            &self.private_key,
        )?;
        let new_link = self.fs.blobs().inner().put_cbor(&manifest).await?;

        self.log
            .append(
                self.id(),
                self.label.clone(),
                new_link.clone(),
                Some(previous_link),
                new_height,
            )
            .await?;

        self.shares = manifest.shares().to_vec();
        self.manifest = manifest;
        self.author = self.private_key.public();
        self.manifest_link = new_link.clone();
        Ok(new_link)
    }

    /// Bring this handle up to date with the log's canonical head,
    /// which another writer (a sync pull, an HTTP request) may have
    /// advanced. Reloads the manifest and the working tree in place
    /// and returns whether anything changed.
    ///
    /// Pending unsaved ops and unsaved membership changes are dropped —
    /// call this only on a clean handle. This is what lets a long-lived
    /// handle (a FUSE mount) follow the log instead of forking from a
    /// stale height on its next save.
    pub async fn refresh(&mut self) -> Result<bool, VaultError<L::Error>> {
        let head = self.log.head(self.id, None).await?;
        // Compare by hash: a log may hand back the link under a different
        // codec than `put_cbor` minted, and that's still the same manifest.
        if head.link.hash() == self.manifest_link.hash() {
            return Ok(false);
        }
        let blobs = self.fs.blobs().inner().clone();
        *self = Self::open_with_head(
            self.id,
            head.link,
            blobs,
            self.log.clone(),
            &self.private_key,
        )
        .await?;
        Ok(true)
    }

    // -- Membership --

    /// Add a member: seal the live root state to their key and list
    /// them in the roster. The caller has verified `kem_pk` belongs to
    /// `sign_id` (a `Signed<KemPublicKey>` check). Re-adding a member is a
    /// no-op unless their key changed. Not persisted until
    /// [`save`](Self::save).
    #[allow(clippy::result_large_err)]
    pub fn add_member(&mut self, member: Member) -> Result<(), VaultError<L::Error>> {
        if self.roster.kem_pk(&member.sign_id) == Some(&member.kem_pk) {
            return Ok(());
        }
        self.shares.push(self.seal_share(&member.kem_pk)?);
        self.roster.add_member(member.sign_id, member.kem_pk);
        Ok(())
    }

    /// [`Self::add_member`], reporting whether it changed anything:
    /// `false` when `member` is already in the roster with this key, so
    /// there is nothing to save. A re-run of a grant is then harmless —
    /// it neither re-seals nor costs a version.
    #[allow(clippy::result_large_err)]
    pub fn grant(&mut self, member: Member) -> Result<bool, VaultError<L::Error>> {
        if self.roster.kem_pk(&member.sign_id) == Some(&member.kem_pk) {
            return Ok(false);
        }
        self.add_member(member)?;
        Ok(true)
    }

    /// Remove a member. Their sealed state could derive every later
    /// root key, so the lineage is re-seeded and re-sealed to everyone
    /// remaining, from the KEM keys in the roster. Returns whether
    /// `sign_id` was a member. Removing yourself is allowed (you write
    /// the manifest that drops you). Not persisted until `save`.
    #[allow(clippy::result_large_err)]
    pub fn remove_member(&mut self, sign_id: &PublicKey) -> Result<bool, VaultError<L::Error>> {
        if !self.roster.remove_member(sign_id) {
            return Ok(false);
        }
        self.root_ratchet = EntryRatchet::seed();
        self.shares = self
            .roster
            .members()
            .map(|member| self.seal_share(&member.kem_pk))
            .collect::<Result<_, _>>()?;
        Ok(true)
    }

    /// List `node_id` as a sync peer: it will be pushed every new head
    /// and may be pulled from. It gets no share. Returns whether it is
    /// new. Not persisted until `save`.
    pub fn add_sync(&mut self, node_id: PublicKey) -> bool {
        self.roster.add_sync(node_id)
    }

    /// Stop syncing through `node_id`. It keeps whatever ciphertext it
    /// already holds. Returns whether it was listed.
    pub fn remove_sync(&mut self, node_id: &PublicKey) -> bool {
        self.roster.remove_sync(node_id)
    }

    /// Carry another branch's membership changes into this handle, ahead
    /// of a merge save. `fork` is the roster both branches started from,
    /// `theirs` the roster at the end of the other branch; this handle
    /// stands on the end of ours.
    ///
    /// Whoever they added is added; whoever they removed is removed
    /// (which re-seeds the root lineage, exactly as a local removal
    /// does). A merge that kept our roster as it was would silently
    /// re-admit a member the other branch removed.
    #[allow(clippy::result_large_err)]
    pub fn merge_roster(
        &mut self,
        fork: &Roster,
        theirs: &Roster,
    ) -> Result<(), VaultError<L::Error>> {
        for removed in fork.removed_in(theirs) {
            self.remove_member(&removed)?;
        }
        for member in theirs.members() {
            if !fork.is_member(&member.sign_id) {
                self.add_member(member)?;
            }
        }
        for node in fork.sync().filter(|n| !theirs.is_sync(n)) {
            self.remove_sync(node);
        }
        for node in theirs.sync().filter(|n| !fork.is_sync(n)) {
            self.add_sync(*node);
        }
        Ok(())
    }

    /// Seal a share to `recipient` **without** adding it to the vault:
    /// the share is returned for out-of-band storage and never appears
    /// in the manifest or the roster. The recipient can open every
    /// version from the current one onward, until the next revocation
    /// re-seeds the root lineage.
    #[allow(clippy::result_large_err)]
    pub fn detached_share(
        &self,
        recipient: &KemPublicKey,
    ) -> Result<SealedShare, VaultError<L::Error>> {
        self.seal_share(recipient)
    }

    /// The live root state sealed to `recipient` at the current height,
    /// under this vault's nonce.
    #[allow(clippy::result_large_err)]
    fn seal_share(&self, recipient: &KemPublicKey) -> Result<SealedShare, VaultError<L::Error>> {
        Ok(SealedShare::seal(
            &self.root_ratchet,
            self.manifest.height(),
            recipient,
            self.manifest.nonce(),
        )
        .map_err(ManifestError::from)?)
    }

    // -- History --

    /// Walk the log backward from `from` (or current head) and
    /// return up to `limit` entries.
    ///
    /// Plaintext metadata only — no decryption, so hubs and the
    /// browser walk history the same way.
    pub async fn history(
        &self,
        from: Option<u64>,
        limit: usize,
    ) -> Result<Vec<HistoryEntry>, VaultError<L::Error>> {
        let top = match from {
            Some(h) => h,
            None => self.log.height(self.id()).await?,
        };
        let stop = top.saturating_sub(limit as u64);
        let mut out = Vec::with_capacity(limit);
        let mut h = top;
        loop {
            let heads = self.log.heads(self.id(), h).await?;
            if let Some(link) = heads.into_iter().max() {
                out.push(HistoryEntry { height: h, link });
            }
            if h == 0 || out.len() >= limit || h <= stop {
                break;
            }
            h -= 1;
        }
        Ok(out)
    }
}
