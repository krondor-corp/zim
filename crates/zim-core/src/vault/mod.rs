//! `Vault<B, L>` — the persistent vault.
//!
//! Wraps the [`Manifest`] (signed top-level record: id, name, shares,
//! relays, height, root link, …), the local peer's
//! [`PrivateKey`] (used to sign manifests and recover the peer's
//! [`Share`](crate::fs::Share) of the vault secret), the in-memory
//! [`Fs`] tree, and a handle to the vault [`Log`](VaultLog).
//!
//! Generic over the blob store and the log, with no iroh dependency
//! and no sync orchestration — those layers live one tier up. The
//! browser/wasm port consumes this same type via an HTTP-backed
//! blob store and HTTP-backed log.
//!
//! See `docs/research/hub-revival.md` and the plan at
//! `/Users/al/.claude/plans/purrfect-puzzling-crystal.md` for the
//! architectural story.

pub mod error;
pub mod history;
pub mod id;
pub mod log;

#[cfg(test)]
mod tests;

pub use error::VaultError;
pub use history::{Access, HistoryEntry, VersionSummary};
pub use id::VaultId;
pub use log::{Head, VaultLog, VaultLogError};

use zim_crypto::{EntryRatchet, PrivateKey, PublicKey, RatchetShare};
use zim_did::Did;

use crate::blobs::BlobStore;
use crate::fs::{Fs, Manifest, Share, ShareError, ShareInfo};
use crate::linked_data::Link;

/// Versioned, encrypted file tree bound to a single UUID.
///
/// Cheap to clone — every field is internally Arc-backed or trivially
/// copyable.
#[derive(Clone)]
pub struct Vault<B: BlobStore, L: VaultLog> {
    /// Derived identity: blake3 of the genesis manifest blob. Set at
    /// init (where genesis is written) or supplied at open (where the
    /// caller looked it up in a log whose entries were verified at
    /// append time).
    id: VaultId,
    manifest: Manifest,
    /// Link of the currently persisted manifest blob. Updated on
    /// every successful [`Self::save`].
    manifest_link: Link,
    private_key: PrivateKey,
    /// The root's key schedule at the current head. Advanced once per
    /// `save`; `root_ratchet.key()` is the root dir + ops-log key. Seeded
    /// at init, recovered from our share at open, re-seeded on revocation.
    root_ratchet: EntryRatchet,
    fs: Fs<B>,
    log: L,
}

/// A [`Vault`]'s manifest header and shareholders, as a front end shows
/// them (see [`Vault::info`]). Plaintext only: no key material.
#[derive(Clone, Debug, PartialEq)]
pub struct VaultInfo {
    pub id: VaultId,
    pub name: String,
    pub height: u64,
    /// The manifest this view was read from.
    pub manifest: Link,
    /// The key that signed that manifest.
    pub author: PublicKey,
    pub shares: Vec<ShareInfo>,
}

impl<B: BlobStore, L: VaultLog> Vault<B, L> {
    // -- Constructors --

    /// Bootstrap a brand-new vault at genesis, shared with `owner`
    /// only. Sugar for [`Self::init_with_shares`] with no extra keys.
    pub async fn init(
        name: String,
        owner: &PrivateKey,
        blobs: B,
        log: L,
    ) -> Result<Self, VaultError<L::Error>> {
        Self::init_with_shares(name, owner, None, &[], blobs, log).await
    }

    /// Bootstrap a brand-new vault at genesis, sealing the vault secret
    /// to `owner` **and** every key in `shares` — so the owner's other
    /// devices are shareholders from the very first manifest.
    ///
    /// This keeps a freshly-shared vault a single genesis head (height
    /// 0) rather than a genesis followed by an immediate height-1
    /// `save`. That matters against a hub: the hub accepts a genesis
    /// unconditionally but verifies chain continuity on every *advance*,
    /// so folding the shares into genesis avoids a spurious conflict.
    ///
    /// `owner_via` sets the genesis owner share's reachability: `None`
    /// means the owner is dialed directly (a daemon), `Some(host)` means
    /// the owner is reached *via* `host` (a browser key, reachable only
    /// through its hub). Without this a peer advancing the vault would
    /// try to dial a browser owner directly and fail — the announce must
    /// target the hub, which mirrors the new head for the browser to read.
    ///
    /// Each entry in `shares` carries its own reachability the same way:
    /// `(key, None)` for a directly dialed device, `(key, Some(host))` for
    /// one reached through its hub.
    ///
    /// The vault's [`VaultId`] is *derived* — the blake3 hash of the
    /// genesis blob just written. Read it back via [`Self::id`].
    pub async fn init_with_shares(
        name: String,
        owner: &PrivateKey,
        owner_via: Option<Did>,
        shares: &[(PublicKey, Option<Did>)],
        blobs: B,
        log: L,
    ) -> Result<Self, VaultError<L::Error>> {
        let root_ratchet = EntryRatchet::seed();
        let owner_pubkey = owner.public();

        let (fs, root_link) = Fs::init_tree(owner_pubkey, &root_ratchet, blobs).await?;

        // Owner share + genesis manifest, then seal the same root state
        // to each additional device so they're shareholders from genesis.
        let owner_share =
            RatchetShare::new(&root_ratchet, &owner_pubkey, 0).map_err(ShareError::from)?;
        let mut manifest = Manifest::new(name.clone(), owner, owner_share, root_link.clone(), 0)?;
        // Re-stamp the owner share's `via` when the owner is a hosted
        // (browser) key. `Manifest::new` seals it with `via = None`
        // (direct dial); a browser owner must carry `via = Some(hub)`.
        if owner_via.is_some() {
            manifest.add_share(
                owner_pubkey,
                Share::seal(&root_ratchet, &owner_pubkey, 0, owner_via)?,
            );
        }
        for (pk, via) in shares {
            if *pk == owner_pubkey {
                continue;
            }
            manifest.add_share(*pk, Share::seal(&root_ratchet, pk, 0, via.clone())?);
        }

        // Snapshot the metadata pack so the genesis manifest is
        // self-contained — every dir body the root references is
        // embedded. Without this the persisted manifest blob holds an
        // empty `metadata` field and any subsequent `Vault::open`
        // can't find the root dir body. Re-sign after the mutation
        // since `metadata` + `shares` are part of the signable bytes.
        manifest.set_metadata(fs.blobs().snapshot_metadata());
        manifest.sign(owner)?;

        // Put the manifest blob through the inner store of the Fs's
        // ContentStore — manifests are signed, not encrypted, so they
        // skip the metadata-encryption tier.
        let manifest_link = fs.blobs().inner().put_cbor(&manifest).await?;

        // Identity is the genesis blob's hash — derived, not chosen.
        let id = VaultId::from_genesis_link(&manifest_link);

        log.append(id, name, manifest_link.clone(), None, 0).await?;

        Ok(Self {
            id,
            manifest,
            manifest_link,
            private_key: owner.clone(),
            fs,
            root_ratchet,
            log,
        })
    }

    /// Open an existing vault at its current head.
    ///
    /// Walks the log to find the head link, fetches the manifest,
    /// locates the local peer's share, recovers the vault secret,
    /// and materialises the tree.
    ///
    /// Errors with [`VaultError::Share(ShareError::NotFound)`] when
    /// the local peer isn't a shareholder. Relays don't construct a
    /// `Vault` — they operate on [`BlobStore`] + [`VaultLog`]
    /// directly.
    pub async fn open(
        id: VaultId,
        blobs: B,
        log: L,
        secret_key: &PrivateKey,
    ) -> Result<Self, VaultError<L::Error>> {
        let head = log.head(id, None).await?;
        Self::open_with_head(id, head.link, blobs, log, secret_key).await
    }

    /// Open the vault as it was at `height` — the canonical head the
    /// log holds there.
    ///
    /// Every manifest pins its whole tree, so a historical head fully
    /// reconstructs that version. Decryption uses the share sealed into
    /// *that* manifest: a key granted later has no share in earlier
    /// versions and gets [`ShareError::NotFound`] — a grant is "from this
    /// version onward" by construction. History before a revocation stays
    /// readable to the remaining holders, whose old shares travel with
    /// the old manifests.
    ///
    /// The handle is a normal `Vault`; callers that only browse history
    /// must not `save` it (it would chain off a stale head). Restoring is
    /// a read here plus a write on the live handle.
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

    /// Open a vault from a known head link, bypassing the log
    /// lookup.
    ///
    /// Used when the head was learned out-of-band — e.g. the browser
    /// fetched it from a hub's `/api/v0/vaults/{id}/head` and there's no
    /// local log to query, or a remote peer pushed it in a
    /// `ShareOffered` wire message before the local log has any
    /// entries.
    pub async fn open_with_head(
        id: VaultId,
        head_link: Link,
        blobs: B,
        log: L,
        secret_key: &PrivateKey,
    ) -> Result<Self, VaultError<L::Error>> {
        let manifest: Manifest = blobs.get_cbor(&head_link).await?;
        let root_ratchet = manifest.root_ratchet_for(secret_key)?;
        Self::load(
            id,
            manifest,
            head_link,
            root_ratchet,
            blobs,
            log,
            secret_key,
        )
        .await
    }

    /// Open the vault at its current head through a share that is *not*
    /// on the manifest — one the holder keeps for itself.
    ///
    /// The hub's public mirror reads this way: a publisher seals the root
    /// state to the hub's key ([`Self::detached_share`]) and hands it
    /// over, so the hub can derive every later root key without ever
    /// joining the share set. Not being a shareholder, it can't author a
    /// version anyone accepts. A revocation re-seeds the root lineage and
    /// the share stops opening anything newer (a decrypt error here).
    pub async fn open_with_share(
        id: VaultId,
        blobs: B,
        log: L,
        secret_key: &PrivateKey,
        share: &Share,
    ) -> Result<Self, VaultError<L::Error>> {
        let head = log.head(id, None).await?;
        let manifest: Manifest = blobs.get_cbor(&head.link).await?;
        let root_ratchet = share.root_ratchet_at(secret_key, manifest.height())?;
        Self::load(
            id,
            manifest,
            head.link,
            root_ratchet,
            blobs,
            log,
            secret_key,
        )
        .await
    }

    /// Materialise the tree of `manifest` under `root_ratchet`.
    async fn load(
        id: VaultId,
        manifest: Manifest,
        head_link: Link,
        root_ratchet: EntryRatchet,
        blobs: B,
        log: L,
        secret_key: &PrivateKey,
    ) -> Result<Self, VaultError<L::Error>> {
        let owner_pubkey = secret_key.public();
        let fs = Fs::load_tree(
            manifest.root(),
            root_ratchet.clone(),
            manifest.metadata().clone(),
            manifest.file_pins(),
            manifest.ops_clock(),
            owner_pubkey,
            blobs,
        )
        .await?;

        Ok(Self {
            id,
            manifest,
            manifest_link: head_link,
            private_key: secret_key.clone(),
            fs,
            root_ratchet,
            log,
        })
    }

    // -- Accessors --

    pub fn id(&self) -> VaultId {
        self.id
    }

    /// Local peer's private key. Used internally for signing manifests
    /// and recovering this peer's [`Share`] of the vault secret. Made
    /// public so external sync orchestration in `zim-peer` can drive
    /// cross-vault merges (decrypt incoming ops-log blobs) without
    /// re-reading the on-disk identity file.
    pub fn private_key(&self) -> &PrivateKey {
        &self.private_key
    }

    pub fn name(&self) -> &str {
        self.manifest.name()
    }

    pub fn height(&self) -> u64 {
        self.manifest.height()
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The open manifest's header and shareholders.
    pub fn info(&self) -> VaultInfo {
        let manifest = &self.manifest;
        VaultInfo {
            id: self.id,
            name: manifest.name().to_string(),
            height: manifest.height(),
            manifest: self.manifest_link.clone(),
            author: *manifest.author(),
            shares: manifest
                .shares()
                .iter()
                .map(|(key, share)| ShareInfo {
                    key: *key,
                    identity: share.identity().clone(),
                    via: share.via().cloned(),
                })
                .collect(),
        }
    }

    /// The link of the currently persisted manifest blob.
    pub fn manifest_link(&self) -> &Link {
        &self.manifest_link
    }

    /// Non-Optional FS accessor — by construction every `Vault` has
    /// a loaded, decrypted working copy.
    pub fn fs(&self) -> &Fs<B> {
        &self.fs
    }

    pub fn log(&self) -> &L {
        &self.log
    }

    pub fn blobs(&self) -> &B {
        self.fs.blobs().inner()
    }

    /// Current canonical head + height from the log.
    pub async fn head(&self) -> Result<Head, VaultLogError<L::Error>> {
        self.log.head(self.id(), None).await
    }

    /// Whether the log knows this vault at all.
    pub async fn exists(&self) -> Result<bool, VaultLogError<L::Error>> {
        self.log.exists(self.id()).await
    }

    // -- Save --

    /// Persist a new version of the vault.
    ///
    /// Advances the root ratchet, asks the tree to encrypt itself under
    /// the new root key ([`Fs::save_tree`]), signs the manifest with
    /// `private_key`, writes the manifest blob, and appends the new
    /// entry to the log.
    ///
    /// Shares are untouched: each holds the root ratchet *state* and
    /// derives this version's key itself. Shares change only on
    /// membership changes ([`Self::add_share`], [`Self::remove_share`]).
    pub async fn save(&mut self) -> Result<Link, VaultError<L::Error>> {
        self.root_ratchet = self.root_ratchet.advanced();
        let previous_link = self.manifest_link.clone();
        let new_height = self.manifest.height() + 1;
        let prior_root_hash = self.manifest.root().hash();

        let tree = self
            .fs
            .save_tree(prior_root_hash, &self.root_ratchet)
            .await?;

        self.manifest.set_previous(previous_link.clone());
        self.manifest.set_root(tree.root_link.clone());
        self.manifest.set_height(new_height);
        self.manifest.set_metadata(tree.metadata);
        self.manifest.set_ops(tree.ops_log_link);
        self.manifest.set_ops_clock(tree.ops_clock);

        // Pins: tree-level pins + the previous manifest link.
        let mut pins = tree.pins;
        pins.insert(previous_link.hash());
        self.manifest.set_pins(pins);

        self.manifest.sign(&self.private_key)?;
        let new_link = self.fs.blobs().inner().put_cbor(&self.manifest).await?;

        self.log
            .append(
                self.id(),
                self.manifest.name().to_string(),
                new_link.clone(),
                Some(previous_link),
                new_height,
            )
            .await?;

        self.manifest_link = new_link.clone();
        Ok(new_link)
    }

    /// Fast-forward this handle to the log's current head.
    ///
    /// A long-lived open vault (a browser tab, a mount) goes stale when
    /// another device advances the head — its next [`Self::save`] would
    /// chain off the old head and be rejected (the hub answers 409).
    /// `refresh` re-checks the log and, when the head moved,
    /// re-materialises the tree at it. Returns `true` when the vault
    /// changed, `false` when it was already current.
    ///
    /// Staged, unsaved mutations are discarded on a refresh that
    /// changes the vault — save first, or replay them after.
    pub async fn refresh(&mut self) -> Result<bool, VaultError<L::Error>> {
        let head = self.log.head(self.id, None).await?;
        // Compare by hash: a log may hand back the link under a different
        // codec than `put_cbor` minted, and that's still the same manifest.
        if head.link.hash() == self.manifest_link.hash() {
            return Ok(false);
        }

        let blobs = self.fs.blobs().inner().clone();
        let manifest: Manifest = blobs.get_cbor(&head.link).await?;

        let owner_pubkey = self.private_key.public();
        let root_ratchet = manifest.root_ratchet_for(&self.private_key)?;
        self.root_ratchet = root_ratchet.clone();

        self.fs = Fs::load_tree(
            manifest.root(),
            root_ratchet.clone(),
            manifest.metadata().clone(),
            manifest.file_pins(),
            manifest.ops_clock(),
            owner_pubkey,
            blobs,
        )
        .await?;
        self.manifest = manifest;
        self.manifest_link = head.link;
        Ok(true)
    }

    // -- Manifest mutations --

    /// Grant `pubkey` direct access to this vault (dialed as an iroh
    /// peer). Persisted on the next [`Self::save`].
    #[allow(clippy::result_large_err)]
    pub fn add_share(&mut self, pubkey: PublicKey) -> Result<(), VaultError<L::Error>> {
        self.add_share_via(pubkey, None)
    }

    /// Grant `client` access, reached through `via` (the always-on host
    /// for a hosted client such as a browser) or directly when `via` is
    /// `None`. Seals the live root state — this version's — to `client`,
    /// so they read from here onward and nothing earlier. The host never
    /// holds it. Persisted on the next [`Self::save`].
    #[allow(clippy::result_large_err)]
    pub fn add_share_via(
        &mut self,
        client: PublicKey,
        via: Option<Did>,
    ) -> Result<(), VaultError<L::Error>> {
        let share = Share::seal(&self.root_ratchet, &client, self.manifest.height(), via)?;
        self.manifest.add_share(client, share);
        Ok(())
    }

    /// [`Self::add_share_via`], unless `client` already holds a share in
    /// this manifest: `true` when a share was sealed (save to persist
    /// it), `false` when there is nothing to do. Re-running a grant is
    /// then harmless — it neither re-seals nor costs a version.
    #[allow(clippy::result_large_err)]
    pub fn grant(
        &mut self,
        client: PublicKey,
        via: Option<Did>,
    ) -> Result<bool, VaultError<L::Error>> {
        if self.manifest.get_share(&client).is_some() {
            return Ok(false);
        }
        self.add_share_via(client, via)?;
        Ok(true)
    }

    /// Seal this version's root state to `recipient` *without* adding
    /// it to the manifest: a read capability from here onward that
    /// confers no authority over the share set. Opened with
    /// [`Self::open_with_share`].
    #[allow(clippy::result_large_err)]
    pub fn detached_share(&self, recipient: &PublicKey) -> Result<Share, VaultError<L::Error>> {
        Ok(Share::seal(
            &self.root_ratchet,
            recipient,
            self.manifest.height(),
            None,
        )?)
    }

    /// A revoked holder has the root ratchet state and could derive every
    /// later key, so revocation starts a fresh root lineage and re-seals
    /// it to everyone still here. The next `save` encrypts under it.
    /// Versions before the revocation stay readable through their own
    /// manifests' shares.
    #[allow(clippy::result_large_err)]
    fn reseed_root_lineage(&mut self) -> Result<(), VaultError<L::Error>> {
        self.root_ratchet = EntryRatchet::seed();
        let height = self.manifest.height();
        self.manifest
            .shares_mut()
            .reseal_all(&self.root_ratchet, height)?;
        Ok(())
    }

    /// Grant access from a resolved [`zim_did::Reach`] — the unit
    /// [`zim_did::resolve_reaches`] returns. Seals to `reach.client`,
    /// reached via `reach.via` (the host). One call per device when a
    /// `did:web` expands to several.
    #[allow(clippy::result_large_err)]
    pub fn add_reach(&mut self, reach: zim_did::Reach) -> Result<(), VaultError<L::Error>> {
        let via = reach.via.map(|(_, host_key)| Did::from_key(&host_key));
        self.add_share_via(reach.client, via)
    }

    /// Revoke `pubkey`'s share. Errors when the local peer isn't
    /// itself a shareholder (only members can edit the share list).
    #[allow(clippy::result_large_err)]
    pub fn remove_share(&mut self, pubkey: PublicKey) -> Result<(), VaultError<L::Error>> {
        let our_key = self.private_key.public();
        if self.manifest.get_share(&our_key).is_none() {
            return Err(ShareError::NotFound.into());
        }
        if self.manifest.shares_mut().remove(&pubkey).is_none() {
            return Err(ShareError::NotFound.into());
        }
        self.reseed_root_lineage()
    }

    /// Revoke a hosted client's share (the relay recipient). Errors when
    /// the local peer isn't itself a shareholder.
    #[allow(clippy::result_large_err)]
    pub fn remove_relay(&mut self, recipient: PublicKey) -> Result<bool, VaultError<L::Error>> {
        let our_key = self.private_key.public();
        if self.manifest.get_share(&our_key).is_none() {
            return Err(ShareError::NotFound.into());
        }
        let removed = self.manifest.shares_mut().remove(&recipient).is_some();
        if removed {
            self.reseed_root_lineage()?;
        }
        Ok(removed)
    }

    // -- History --

    /// Walk the log backward from `from` (or current head) and
    /// return up to `limit` entries.
    ///
    /// Plaintext metadata only — no decryption, so relays and the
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
