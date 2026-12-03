//! `SyncCoordinator` — vault registry + background effect runner.
//!
//! Responsibilities:
//!
//! 1. **Vault opener.** [`open_vault`](Self::open_vault) re-reads the
//!    head from the [`VaultLog`] on every call. Previously this layer
//!    cached `Vault<L>` by id, but `Vault` is *not* Arc-backed:
//!    `Clone` deep-copies the in-memory manifest, so concurrent
//!    handlers each mutated isolated copies of the cached state and
//!    every `save()` started from the same stale snapshot — the log
//!    grew sideways at height 1, never advancing. Re-opening per call
//!    costs one head-blob read; correctness wins.
//! 2. **Log-only peer queries.** Answers [`HeadRequest`] /
//!    [`ProbeRequest`] / [`AncestorRequest`] directly from the
//!    [`VaultLog`] without opening the vault — most peer traffic
//!    never wakes a working copy. These methods return *immediately*
//!    so the wire layer can ship a reply.
//! 3. **Background effect runner.** Anything that's not "answer this
//!    request" is an [`Effect`]. Effects are pushed into an mpsc
//!    queue; a background task drains them, [`tokio::spawn`]-ing each
//!    one so a slow effect can't block faster ones.
//!
//! The split keeps reply latency tight: any `handle_*_request` call
//! is just one log query plus a struct allocation.

use std::sync::Arc;

use tokio::sync::mpsc;
use zim_crypto::{KemPublicKey, PrivateKey, PublicKey};

use crate::blobs::BlobsProvider;
use crate::iroh::{Downloader, Endpoint, Shuffled};
use zim_core::blobs::BlobStore;
use zim_core::fs::{Manifest, ManifestError, OpenManifest};
use zim_core::linked_data::Link;
use zim_core::vault::validate::{self, ValidateError, Verdict};
use zim_core::vault::{default_label, Head, VaultId, VaultLog, VaultLogError};

use crate::accept::{AcceptPolicy, IncomingSync};
use crate::chain;
use crate::effect::Effect;
use crate::messages::{
    Ack, AncestorReply, AncestorRequest, HeadAdvanced, HeadReply, HeadRequest, KemKeyReply,
    KemKeyRequest, PingRequest, PongReply, ProbeReply, ProbeRequest,
};
use crate::wire_protocol::PeerSender;
use crate::Vault;

/// Identity and runtime info the coordinator reports in `Pong`
/// replies — set once at construction.
#[derive(Debug, Clone)]
pub struct DaemonInfo {
    /// Display version (typically `BuildInfo::version`). Whatever the
    /// caller picks shows up in `zim peers ping`.
    pub version: String,
    /// Process start time. `uptime_secs` is `now - started_at`.
    pub started_at: std::time::Instant,
}

impl Default for DaemonInfo {
    fn default() -> Self {
        Self {
            version: "unknown".into(),
            started_at: std::time::Instant::now(),
        }
    }
}

/// The coordinator. Generic over `L: VaultLog`. Inbound acceptance is a
/// trait object ([`AcceptPolicy`]) supplied by the binary — the protocol
/// owns no address book.
pub struct SyncCoordinator<L: VaultLog + 'static> {
    blobs: BlobsProvider,
    log: L,
    endpoint: Endpoint,
    secret: PrivateKey,
    /// Decides whether to accept an inbound push. The daemon supplies a
    /// contacts-backed policy, the hub a `user_peers`-backed one, tests
    /// the permissive [`AcceptAll`](crate::AcceptAll).
    accept: Arc<dyn AcceptPolicy>,
    peer_sender: Arc<dyn PeerSender>,
    /// Outbound queue for background effects. Cloned on every
    /// `submit` so the channel survives even if the runner exits.
    effect_tx: mpsc::Sender<Effect>,
    info: DaemonInfo,
}

impl<L> SyncCoordinator<L>
where
    L: VaultLog + Clone + 'static,
    L::Error: std::error::Error + Send + Sync + 'static,
{
    /// Build a coordinator. Returns `(coordinator, effect_rx)`. The
    /// caller should spawn [`run_effects`] with the receiver to start
    /// the background runner.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        blobs: BlobsProvider,
        log: L,
        accept: Arc<dyn AcceptPolicy>,
        endpoint: Endpoint,
        secret: PrivateKey,
        peer_sender: Arc<dyn PeerSender>,
        effect_queue_size: usize,
    ) -> (Arc<Self>, mpsc::Receiver<Effect>) {
        Self::new_with_info(
            blobs,
            log,
            accept,
            endpoint,
            secret,
            peer_sender,
            effect_queue_size,
            DaemonInfo::default(),
        )
    }

    /// As [`Self::new`] but with caller-supplied identity/version
    /// metadata reported in `Pong` replies. The daemon builds via
    /// this; tests use the no-arg variant.
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_info(
        blobs: BlobsProvider,
        log: L,
        accept: Arc<dyn AcceptPolicy>,
        endpoint: Endpoint,
        secret: PrivateKey,
        peer_sender: Arc<dyn PeerSender>,
        effect_queue_size: usize,
        info: DaemonInfo,
    ) -> (Arc<Self>, mpsc::Receiver<Effect>) {
        let (effect_tx, effect_rx) = mpsc::channel(effect_queue_size);
        let coord = Arc::new(Self {
            blobs,
            log,
            endpoint,
            secret,
            accept,
            peer_sender,
            effect_tx,
            info,
        });
        (coord, effect_rx)
    }

    pub fn log(&self) -> &L {
        &self.log
    }

    /// The accept policy — shared with the blob-ALPN gate in `Peer`.
    pub fn accept_policy(&self) -> Arc<dyn AcceptPolicy> {
        self.accept.clone()
    }

    /// One reconcile sweep: for every vault we are a member of, announce
    /// our head to, and enqueue a `PullFromPeer` toward, every peer in
    /// its roster (members and sync peers). `pull_from_peer` is a single
    /// cheap head-comparison round trip when we're already current, so
    /// this is the catch-up mechanism for pushes missed while offline —
    /// sync is push-based (`HeadAdvanced`) and pushes are
    /// fire-and-forget, so without a periodic sweep a missed push is
    /// lost forever.
    ///
    /// A vault we merely hold for others (no share opens) is skipped
    /// beyond healing its blobs: its roster is unreadable, so we do not
    /// know who else has it. Members come to us.
    pub async fn reconcile_pass(&self) {
        let self_pk = self.secret.public();
        let ids = match self.log.list_vaults().await {
            Ok(ids) => ids,
            Err(e) => {
                tracing::warn!("reconcile: list_vaults: {e}");
                return;
            }
        };
        tracing::info!(vaults = ids.len(), "reconcile sweep");
        for vault_id in ids {
            let head = match self.log.head(vault_id, None).await {
                Ok(h) => h,
                Err(e) => {
                    tracing::debug!(%vault_id, "reconcile: head: {e}");
                    continue;
                }
            };
            let manifest: Manifest = match self.blobs.get_cbor(&head.link).await {
                Ok(m) => m,
                Err(e) => {
                    tracing::debug!(%vault_id, "reconcile: manifest fetch: {e}");
                    continue;
                }
            };
            let peers = match manifest.open(&self.secret) {
                Ok(open) => open.roster.peers(&self_pk),
                Err(_) => Vec::new(),
            };
            // Heal content holes: `download_pins` during a pull is
            // best-effort, and once heads converge the up-to-date gate
            // means no pull ever retries a pin that got away. The sweep
            // is the retry. Cheap when whole: `download_hash` stats
            // local presence before dialing anyone.
            if let Err(e) = self.download_pins(&manifest, &peers).await {
                tracing::debug!(%vault_id, "reconcile: pin heal: {e}");
            }

            // Re-announce our head (push retry: the share-time announce
            // is fire-and-forget, so a peer that was unreachable would
            // otherwise never learn the vault exists), then pull
            // (catch-up for pushes *we* missed). Both are cheap no-ops
            // when the other side is current.
            for peer_id in peers {
                if let Err(e) = self
                    .submit(Effect::AnnounceHead {
                        peer_id,
                        vault_id,
                        head: Box::new(head.clone()),
                    })
                    .await
                {
                    tracing::debug!(%vault_id, "reconcile: enqueue announce: {e}");
                }
                if let Err(e) = self
                    .submit(Effect::PullFromPeer { peer_id, vault_id })
                    .await
                {
                    tracing::debug!(%vault_id, "reconcile: enqueue pull: {e}");
                }
            }
        }
    }

    pub fn blobs(&self) -> &BlobsProvider {
        &self.blobs
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// The transport-shaped peer messenger. Exposed so callers can
    /// fire one-off round-trip messages (e.g. `Ping`) without going
    /// through the effect queue.
    pub fn peer_sender(&self) -> &Arc<dyn PeerSender> {
        &self.peer_sender
    }

    // ── Vault opener ──

    /// Open the [`Vault`] for `vault_id` at its current log head.
    ///
    /// Re-reads the head every call. The previous design cached the
    /// opened `Vault<L>` and handed clones to handlers, but
    /// `Vault::clone` deep-copies the in-memory manifest — two
    /// concurrent handlers ended up mutating isolated copies of the
    /// same stale state. Each `save()` would then bump height from
    /// the *cached* genesis, and the log grew sideways with multiple
    /// entries at height 1 instead of advancing. Re-opening per call
    /// costs one manifest blob read + decrypt; correctness wins.
    pub async fn open_vault(&self, vault_id: VaultId) -> anyhow::Result<Vault<L>> {
        Vault::open(vault_id, self.blobs.clone(), self.log.clone(), &self.secret)
            .await
            .map_err(|e| anyhow::anyhow!("Vault::open({vault_id}): {e}"))
    }

    /// Open the [`Vault`] for `vault_id` as it was at `height` — the
    /// canonical head the log holds there. Read-only use: saving the
    /// handle would chain off a stale head.
    pub async fn open_vault_at(&self, vault_id: VaultId, height: u64) -> anyhow::Result<Vault<L>> {
        Vault::open_at(
            vault_id,
            height,
            self.blobs.clone(),
            self.log.clone(),
            &self.secret,
        )
        .await
        .map_err(|e| anyhow::anyhow!("Vault::open_at({vault_id}, {height}): {e}"))
    }

    // ── Fast-path peer queries (log-only, never open a vault) ──
    //
    // Every `handle_*` method below has the same shape:
    //     `(sender: PublicKey, req: RequestStruct) -> ReplyStruct`
    // because the `wire_protocol!` macro's generated dispatch calls
    // them uniformly. Handlers that don't care about `sender` or
    // `req` accept and discard them.

    pub async fn handle_head(&self, _sender: PublicKey, req: HeadRequest) -> HeadReply {
        let tips = self.log.tips(req.vault_id, &[]).await.unwrap_or_default();
        HeadReply {
            vault_id: req.vault_id,
            tips,
        }
    }

    pub async fn handle_probe(&self, _sender: PublicKey, req: ProbeRequest) -> ProbeReply {
        let highest = self
            .log
            .probe(req.vault_id, &req.sample)
            .await
            .ok()
            .flatten();
        ProbeReply {
            vault_id: req.vault_id,
            highest,
        }
    }

    /// One-way push handler — the *sole* notify path. Turns a head
    /// advance into a follow-up `PullFromPeer`, which fast-forwards a
    /// vault we know or bootstraps one we don't.
    ///
    /// Every push is run past the [`AcceptPolicy`]; a `false` drops it
    /// silently. The policy gets `known_vault` so it can fast-path
    /// already-mirrored vaults if it wants. Acceptance only lets the
    /// pull happen: what the pull brings back is validated before any
    /// of it reaches the log. The wire layer always sees an `Ack`; the
    /// sender gates nothing on it.
    pub async fn handle_head_advanced(&self, sender: PublicKey, req: HeadAdvanced) -> Ack {
        let known_vault = self.log.exists(req.vault_id).await.unwrap_or(false);
        let accepted = self
            .accept
            .accept_sync(&IncomingSync {
                sender,
                vault_id: req.vault_id,
                known_vault,
            })
            .await;
        if !accepted {
            tracing::info!(
                sender = %sender.to_hex(),
                vault_id = %req.vault_id,
                "HeadAdvanced dropped by accept policy"
            );
            return Ack;
        }
        if let Err(e) = self
            .submit(Effect::PullFromPeer {
                vault_id: req.vault_id,
                peer_id: sender,
            })
            .await
        {
            tracing::warn!("failed to enqueue PullFromPeer: {e}");
        }
        Ack
    }

    /// Reply to `Ping`. Renders identity from our own keypair and
    /// uptime from the start instant; no log / vault access.
    pub async fn handle_ping(&self, _sender: PublicKey, _req: PingRequest) -> PongReply {
        PongReply {
            peer_id: self.secret.public().to_hex(),
            version: self.info.version.clone(),
            uptime_secs: self.info.started_at.elapsed().as_secs(),
        }
    }

    /// Reply to `KemKey`: our X-Wing public key, signed by our identity.
    /// Public material — anyone who can dial us may ask.
    pub async fn handle_kem_key(&self, _sender: PublicKey, _req: KemKeyRequest) -> KemKeyReply {
        KemKeyReply {
            key: self.secret.signed_kem_key(),
        }
    }

    /// Ask `peer` for its X-Wing public key and check that the identity
    /// we dialed signed it. The result is safe to seal a share to (and
    /// to cache — see [`PeerStore::set_kem_pk`](crate::PeerStore::set_kem_pk)).
    pub async fn fetch_kem_key(&self, peer: PublicKey) -> anyhow::Result<KemPublicKey> {
        let reply = self.peer_sender.send_kem_key(peer, KemKeyRequest).await?;
        Ok(reply.key.verify(&peer)?.clone())
    }

    pub async fn handle_ancestor(&self, _sender: PublicKey, req: AncestorRequest) -> AncestorReply {
        if !self.log.exists(req.vault_id).await.unwrap_or(false) {
            return AncestorReply::NotFound {
                vault_id: req.vault_id,
            };
        }

        let heights = self
            .log
            .has(req.vault_id, req.initiator_head.link.clone())
            .await
            .unwrap_or_default();
        if !heights.is_empty() {
            return AncestorReply::Found {
                vault_id: req.vault_id,
                ancestor: req.initiator_head,
            };
        }

        AncestorReply::NeedProbe {
            vault_id: req.vault_id,
        }
    }

    // ── Effect submission (callers from anywhere) ──

    /// Submit an effect for background execution. Returns immediately;
    /// the work runs on the background runner (see [`run_effects`]).
    ///
    /// Returns `Err` if the runner has shut down (channel closed) or
    /// the queue is full and we couldn't enqueue.
    pub async fn submit(&self, effect: Effect) -> anyhow::Result<()> {
        self.effect_tx
            .send(effect)
            .await
            .map_err(|_| anyhow::anyhow!("effect queue closed"))
    }

    /// Try-submit variant for callers that can't `await` (e.g. inside
    /// non-async closures). Returns `false` if the queue is full or
    /// closed; effect is dropped.
    pub fn try_submit(&self, effect: Effect) -> bool {
        self.effect_tx.try_send(effect).is_ok()
    }

    /// Execute a single effect inline. The background runner uses
    /// this from inside a `tokio::spawn`. Exposed for tests that want
    /// to bypass the queue.
    pub async fn execute(&self, effect: Effect) -> anyhow::Result<()> {
        match effect {
            Effect::PullFromPeer { vault_id, peer_id } => {
                self.pull_from_peer(vault_id, peer_id).await
            }
            Effect::AnnounceHead {
                peer_id,
                vault_id,
                head,
            } => {
                let _: Ack = self
                    .peer_sender
                    .send_head_advanced(
                        peer_id,
                        HeadAdvanced {
                            vault_id,
                            head: *head,
                        },
                    )
                    .await?;
                Ok(())
            }
        }
    }

    /// End-to-end pull from a single peer.
    ///
    /// 1. `HeadRequest` — learn the remote tips. A member has one; a
    ///    relay has one per branch it was pushed, junk included.
    /// 2. For each tip we do not hold, greatest first ([`pull_tip`]):
    ///    bring its lineage local (manifest blobs only), decide what it
    ///    is worth, then act.
    ///
    /// One bad tip does not stop the others: a hub that was pushed junk
    /// must not hide the valid head behind it.
    ///
    /// [`pull_tip`]: Self::pull_tip
    async fn pull_from_peer(&self, vault_id: VaultId, peer_id: PublicKey) -> anyhow::Result<()> {
        let reply = self
            .peer_sender
            .send_head(peer_id, HeadRequest { vault_id })
            .await?;
        if reply.tips.is_empty() {
            tracing::info!(
                vault_id = %vault_id,
                peer_id = %peer_id.to_hex(),
                "peer doesn't have this vault"
            );
            return Ok(());
        }
        let mut failed = None;
        for target in reply.tips {
            if let Err(e) = self.pull_tip(vault_id, target.clone(), peer_id).await {
                tracing::warn!(%vault_id, tip = %target, "tip not taken: {e:#}");
                failed.get_or_insert(e);
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Take one remote tip:
    ///
    /// - we are not a member → mirror it, unjudged ([`relay_pull`]);
    /// - first contact → [`validate::adopt`], then append;
    /// - otherwise → [`validate::judge`] against our own head, then
    ///   fast-forward, merge, or stand pat on the surviving part.
    ///
    /// Nothing reaches the log of a member before it has been judged.
    ///
    /// [`relay_pull`]: crate::relay_pull
    async fn pull_tip(
        &self,
        vault_id: VaultId,
        target: Head,
        peer_id: PublicKey,
    ) -> anyhow::Result<()> {
        if !self.log.exists(vault_id).await? {
            return self.first_contact(vault_id, target, peer_id).await;
        }
        // A tip we already hold was dealt with when it arrived.
        if !self
            .log
            .has(vault_id, target.link.clone())
            .await?
            .is_empty()
        {
            tracing::debug!(%vault_id, target_height = target.height, "already up to date");
            return Ok(());
        }

        let ours = self.log.head(vault_id, None).await?;
        let ours_manifest: Manifest = self.blobs.get_cbor(&ours.link).await?;
        match ours_manifest.open(&self.secret) {
            Ok(_) => self.pull_as_member(vault_id, ours, target, peer_id).await,
            // We hold this vault for others: mirror the branch.
            Err(ManifestError::NotAMember) => self.relay_pull(vault_id, target, peer_id).await,
            Err(e) => Err(anyhow::anyhow!("our own head does not open: {e}")),
        }
    }

    async fn relay_pull(
        &self,
        vault_id: VaultId,
        target: Head,
        peer_id: PublicKey,
    ) -> anyhow::Result<()> {
        crate::relay_pull::apply_chain_log_only(
            vault_id,
            target,
            peer_id,
            &self.blobs,
            &self.log,
            &self.endpoint,
        )
        .await
    }

    /// Tell the rest of the roster about a head we just took from
    /// `source`. A relay keeps no list of whom it holds a vault for, so
    /// it cannot fan a new head out; members pass it on instead. A peer
    /// that already holds the head does nothing with the announce, so
    /// this dies out after one hop past the last peer to learn of it.
    async fn gossip(&self, vault_id: VaultId, open: &OpenManifest, head: Head, source: PublicKey) {
        for peer_id in open.roster.peers(&self.secret.public()) {
            if peer_id == source {
                continue;
            }
            if let Err(e) = self
                .submit(Effect::AnnounceHead {
                    peer_id,
                    vault_id,
                    head: Box::new(head.clone()),
                })
                .await
            {
                tracing::debug!(%vault_id, "gossip announce: {e}");
            }
        }
    }

    // ── Sync orchestration ──
    //
    // These only need what the coordinator already owns — blobs, log,
    // endpoint, identity key.

    /// A vault we have never seen. The pushed head is taken on trust
    /// (the accept policy already vouched for the sender); what is
    /// checked is that it is a coherent chain for `vault_id`
    /// ([`validate::adopt`], rule 3). A head that does not open at all
    /// means we are being asked to hold the vault, not to read it.
    async fn first_contact(
        &self,
        vault_id: VaultId,
        target: Head,
        peer_id: PublicKey,
    ) -> anyhow::Result<()> {
        let head = self.manifest_or_fetch(&target.link, peer_id).await?;
        let open = match head.open(&self.secret) {
            Ok(open) => open,
            Err(ManifestError::NotAMember) => {
                return self.relay_pull(vault_id, target, peer_id).await
            }
            Err(e) => anyhow::bail!("vault {vault_id}: pushed head rejected: {e}"),
        };

        let chain = self.fetch_lineage(&target.link, None, peer_id).await?;
        validate::adopt(&self.blobs, &self.secret, vault_id, &target.link)
            .await
            .map_err(|e| anyhow::anyhow!("vault {vault_id}: pushed chain rejected: {e}"))?;

        let providers = providers(&open, &self.secret.public(), peer_id);
        self.append_chain(vault_id, &chain, &providers).await?;
        self.gossip(vault_id, &open, target, peer_id).await;
        Ok(())
    }

    /// Weigh `target` against `ours` and act on the verdict.
    async fn pull_as_member(
        &self,
        vault_id: VaultId,
        ours: Head,
        target: Head,
        peer_id: PublicKey,
    ) -> anyhow::Result<()> {
        // Their lineage, down to something we hold. Judging needs the
        // manifests; nothing is appended yet.
        self.fetch_known_lineage(vault_id, &target.link, peer_id)
            .await?;

        let verdict = match self.judge(&ours, &target).await {
            // A hole in a chain we should hold whole: heal, then retry
            // once. Without this, one lost blob poisons every future
            // pull of the vault.
            Err(ValidateError::Unavailable(e)) => {
                tracing::info!(%vault_id, "chain gap while validating ({e}); healing");
                for start in [&ours.link, &target.link] {
                    self.ensure_chain_local(start, None, peer_id).await?;
                }
                self.judge(&ours, &target).await
            }
            other => other,
        }
        .map_err(|e| {
            anyhow::anyhow!(
                "vault {vault_id}: head {target} from {} rejected: {e}",
                peer_id.to_hex()
            )
        })?;

        if verdict.theirs.link != target.link {
            tracing::warn!(
                %vault_id,
                peer_id = %peer_id.to_hex(),
                offered = %target,
                valid_to = %verdict.theirs,
                "pushed chain is only valid in part; the rest is ignored"
            );
        }
        if verdict.ours != ours {
            self.cut_back(vault_id, &ours, &verdict.ours).await?;
        }
        let Verdict { fork, ours, theirs } = verdict;

        // Nothing of theirs is both valid and new.
        if theirs.link == fork.link {
            return Ok(());
        }

        let theirs_open = self.open_local(&theirs.link).await?;
        let providers = providers(&theirs_open, &self.secret.public(), peer_id);
        let chain = self
            .fetch_lineage(&theirs.link, Some(&fork.link), peer_id)
            .await?;

        // FAST-FORWARD. Their chain strictly extends ours: append it
        // and stop. Authoring is only for true divergence — re-saving
        // an identical tree as a new commit makes two live peers adopt
        // each other's heads by minting fresh siblings forever.
        if ours.link == fork.link {
            self.append_chain(vault_id, &chain, &providers).await?;
            self.gossip(vault_id, &theirs_open, theirs, peer_id).await;
            return Ok(());
        }

        // DIVERGENCE. Exactly ONE side must resolve it, or the two
        // merge concurrently and re-fork at every height. The side
        // whose head is smaller (height, then link) merges; the other
        // stands pat and adopts the merge commit when it arrives as a
        // strictly higher head.
        if (ours.height, &ours.link) >= (theirs.height, &theirs.link) {
            tracing::debug!(%vault_id, %ours, %theirs, "diverged; the peer merges");
            return Ok(());
        }

        self.append_chain(vault_id, &chain, &providers).await?;
        for start in [&theirs.link, &ours.link] {
            self.ensure_chain_local(start, Some(&fork.link), peer_id)
                .await?;
        }

        // Merge ON TOP of theirs, the higher head: replay what we wrote
        // since the fork onto their tree and carry our membership
        // changes over. The merge commit is then strictly above both
        // branches, so it is the canonical head on every peer.
        let fork_open = self.open_local(&fork.link).await?;
        let ours_open = self.open_local(&ours.link).await?;
        let mut vault = Vault::open_with_head(
            vault_id,
            theirs.link.clone(),
            self.blobs.clone(),
            self.log.clone(),
            &self.secret,
        )
        .await
        .map_err(|e| anyhow::anyhow!("open vault for merge: {e}"))?;
        vault
            .merge_roster(&fork_open.roster, &ours_open.roster)
            .map_err(|e| anyhow::anyhow!("merge roster: {e}"))?;
        chain::merge(
            vault.fs(),
            &theirs.link,
            &self.secret,
            &ours.link,
            Some(&fork.link),
        )
        .await?;
        vault.save().await.map_err(|e| anyhow::anyhow!("{e}"))?;

        // A merge commit is new information the rest of the network
        // doesn't have. Announce it, or the fork's other author only
        // discovers the resolution at the next reconcile sweep.
        let head = self.log.head(vault_id, None).await?;
        for peer_id in vault.roster().peers(&self.secret.public()) {
            if let Err(e) = self
                .submit(Effect::AnnounceHead {
                    peer_id,
                    vault_id,
                    head: Box::new(head.clone()),
                })
                .await
            {
                tracing::debug!(%vault_id, "post-merge announce: {e}");
            }
        }
        Ok(())
    }

    async fn judge(&self, ours: &Head, target: &Head) -> Result<Verdict, ValidateError> {
        validate::judge(&self.blobs, &self.secret, &ours.link, &target.link).await
    }

    /// Rule 2 cut our own lineage: someone we built on was removed on
    /// the other branch. Drop everything above the last valid manifest
    /// (and its siblings) from the log, so the log's head is `to` again.
    async fn cut_back(&self, vault_id: VaultId, from: &Head, to: &Head) -> anyhow::Result<()> {
        tracing::warn!(
            %vault_id,
            %from,
            %to,
            "our chain was built on a removed member's manifests; cutting it back"
        );
        let mut doomed = Vec::new();
        for height in to.height..=self.log.height(vault_id).await? {
            doomed.extend(self.log.heads(vault_id, height).await?);
        }
        doomed.retain(|link| link.hash() != to.link.hash());
        self.log.prune(vault_id, &doomed).await?;
        Ok(())
    }

    /// A manifest we hold, opened with our key.
    async fn open_local(&self, link: &Link) -> anyhow::Result<OpenManifest> {
        let manifest: Manifest = self.blobs.get_cbor(link).await?;
        manifest
            .open(&self.secret)
            .map_err(|e| anyhow::anyhow!("manifest {link} does not open: {e}"))
    }

    /// The manifests from `from` down to `stop` (exclusive) or genesis,
    /// oldest first, downloading from `provider` whatever is missing.
    async fn fetch_lineage(
        &self,
        from: &Link,
        stop: Option<&Link>,
        provider: PublicKey,
    ) -> anyhow::Result<Vec<(Manifest, Link)>> {
        let mut manifests = Vec::new();
        let mut current = from.clone();
        loop {
            if stop.is_some_and(|stop| stop.hash() == current.hash()) {
                break;
            }
            let manifest = self.manifest_or_fetch(&current, provider).await?;
            let previous = manifest.previous().clone();
            let genesis = manifest.is_genesis();
            manifests.push((manifest, current));
            if genesis {
                break;
            }
            current = previous;
        }
        manifests.reverse();
        Ok(manifests)
    }

    /// Download the lineage of `from` until it meets a manifest our log
    /// already holds (or genesis).
    async fn fetch_known_lineage(
        &self,
        vault_id: VaultId,
        from: &Link,
        provider: PublicKey,
    ) -> anyhow::Result<()> {
        let mut current = from.clone();
        loop {
            let manifest = self.manifest_or_fetch(&current, provider).await?;
            if manifest.is_genesis() || !self.log.has(vault_id, current).await?.is_empty() {
                return Ok(());
            }
            current = manifest.previous().clone();
        }
    }

    /// Local manifest read, downloading from `provider` on a miss.
    async fn manifest_or_fetch(
        &self,
        link: &Link,
        provider: PublicKey,
    ) -> anyhow::Result<Manifest> {
        if !self.blobs.stat(&link.hash()).await.unwrap_or(false) {
            self.download_hash(link.hash(), &[provider])
                .await
                .map_err(|e| anyhow::anyhow!("fetch manifest {link}: {e}"))?;
        }
        self.blobs
            .get_cbor(link)
            .await
            .map_err(|e| anyhow::anyhow!("manifest {link} unreadable: {e}"))
    }

    /// Walk a manifest chain from `from` down to `ancestor` (or
    /// genesis), downloading any manifest or ops blob that isn't in the
    /// local store from `provider`. Repairs holes left by transiently
    /// failed downloads in earlier pulls.
    async fn ensure_chain_local(
        &self,
        from: &Link,
        ancestor: Option<&Link>,
        provider: PublicKey,
    ) -> anyhow::Result<()> {
        for (manifest, _) in self.fetch_lineage(from, ancestor, provider).await? {
            let ops = manifest.ops().clone();
            if ops != Link::default() && !self.blobs.stat(&ops.hash()).await.unwrap_or(false) {
                tracing::info!(link = %ops, "chain gap: re-downloading missing ops blob");
                self.download_hash(ops.hash(), &[provider])
                    .await
                    .map_err(|e| anyhow::anyhow!("heal ops {ops}: {e}"))?;
            }
        }
        Ok(())
    }

    /// Append validated manifests (oldest first) to the log and pull
    /// their pinned content.
    async fn append_chain(
        &self,
        vault_id: VaultId,
        chain: &[(Manifest, Link)],
        providers: &[PublicKey],
    ) -> anyhow::Result<()> {
        for (manifest, link) in chain {
            let previous = (!manifest.is_genesis()).then(|| manifest.previous().clone());
            let appended = self
                .log
                .append(
                    vault_id,
                    default_label(vault_id),
                    link.clone(),
                    previous,
                    manifest.height(),
                )
                .await;
            // Two pulls of the same head can race (a push and the test
            // or sweep that follows it); the second finds the entry
            // already there, which is the outcome it wanted.
            match appended {
                Ok(()) | Err(VaultLogError::Conflict) => {}
                Err(e) => return Err(e.into()),
            }
            self.download_pins(manifest, providers).await?;
        }
        Ok(())
    }

    async fn download_hash(
        &self,
        hash: zim_core::linked_data::Hash,
        peer_ids: &[PublicKey],
    ) -> anyhow::Result<()> {
        if self.blobs.stat(&hash).await.unwrap_or(false) {
            return Ok(());
        }
        let downloader = Downloader::new(self.blobs.protocol().store(), &self.endpoint);
        let discovery = Shuffled::new(
            peer_ids
                .iter()
                .map(crate::iroh::to_iroh_public_key)
                .collect(),
        );
        // `Downloader` speaks iroh hashes; convert at the boundary (the
        // codebase convention — see `blobs::provider`).
        let iroh_hash = crate::iroh::to_iroh_hash(hash);
        downloader.download(iroh_hash, discovery).await?;
        Ok(())
    }

    /// Fetch a version's pinned content from `providers`: the roster's
    /// members and sync peers (a hub mirrors every blob; a member with
    /// no endpoint is skipped by the downloader) plus whoever we pulled
    /// the chain from.
    async fn download_pins(
        &self,
        manifest: &Manifest,
        providers: &[PublicKey],
    ) -> anyhow::Result<()> {
        tracing::debug!(
            height = manifest.height(),
            pins = manifest.pins().iter().count(),
            providers = providers.len(),
            "download_pins: fetching content blobs"
        );

        if providers.is_empty() {
            return Ok(());
        }

        // One unavailable pin must not abort the rest — an offline or dead
        // member shouldn't starve the whole vault. Log + continue; the
        // working copy materialises whatever it could fetch, and a later
        // pull retries the gaps.
        let mut failed = 0usize;
        for hash in manifest.pins().iter() {
            if let Err(e) = self.download_hash(*hash, providers).await {
                tracing::warn!(hash = %hash, "download_pins: pin unavailable, skipping: {e}");
                failed += 1;
            }
        }
        if failed > 0 {
            tracing::warn!(
                failed,
                "download_pins: some pins unavailable (will retry on next pull)"
            );
        }

        Ok(())
    }
}

/// Who to fetch a vault's content from: everyone in the roster but us,
/// plus the peer we pulled from.
fn providers(open: &OpenManifest, me: &PublicKey, source: PublicKey) -> Vec<PublicKey> {
    let mut peers = open.roster.peers(me);
    if !peers.contains(&source) {
        peers.push(source);
    }
    peers
}

/// Background effect runner.
///
/// Drains the channel, [`tokio::spawn`]-ing each effect on its own
/// task so independent effects run in parallel and a slow one doesn't
/// block faster ones following it.
///
/// **Future:** swap this for an [Apalis](https://crates.io/crates/apalis)-backed
/// runner when we need persistence, retry, or visibility. Same
/// interface (consume effects from a channel); the implementation
/// changes behind the trait. See the comment in `Cargo.toml` for the
/// scope of that swap.
pub async fn run_effects<L>(
    coord: Arc<SyncCoordinator<L>>,
    mut rx: mpsc::Receiver<Effect>,
    mut shutdown_rx: tokio::sync::watch::Receiver<()>,
) where
    L: VaultLog + Clone + 'static,
    L::Error: std::error::Error + Send + Sync + 'static,
{
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                tracing::debug!("run_effects: shutdown signal");
                break;
            }
            maybe_effect = rx.recv() => match maybe_effect {
                Some(effect) => {
                    let coord = coord.clone();
                    tokio::spawn(async move {
                        if let Err(e) = coord.execute(effect).await {
                            tracing::error!("effect failed: {e}");
                        }
                    });
                }
                None => {
                    tracing::debug!("run_effects: effect channel closed");
                    break;
                }
            }
        }
    }
}

// ── Test helpers ──

/// In-memory [`PeerSender`] that records all outbound messages for
/// inspection.
#[derive(Debug, Default, Clone)]
pub struct MemoryPeerSender {
    pub sent: Arc<tokio::sync::RwLock<Vec<SentMessage>>>,
}

#[derive(Debug, Clone)]
pub enum SentMessage {
    Head(PublicKey, HeadRequest),
    Probe(PublicKey, ProbeRequest),
    Ancestor(PublicKey, AncestorRequest),
    HeadAdvanced(PublicKey, HeadAdvanced),
    Ping(PublicKey, PingRequest),
    KemKey(PublicKey, KemKeyRequest),
}

#[async_trait::async_trait]
impl PeerSender for MemoryPeerSender {
    async fn send_head(&self, peer_id: PublicKey, req: HeadRequest) -> anyhow::Result<HeadReply> {
        let vault_id = req.vault_id;
        self.sent
            .write()
            .await
            .push(SentMessage::Head(peer_id, req));
        Ok(HeadReply {
            vault_id,
            tips: Vec::new(),
        })
    }
    async fn send_probe(
        &self,
        peer_id: PublicKey,
        req: ProbeRequest,
    ) -> anyhow::Result<ProbeReply> {
        let vault_id = req.vault_id;
        self.sent
            .write()
            .await
            .push(SentMessage::Probe(peer_id, req));
        Ok(ProbeReply {
            vault_id,
            highest: None,
        })
    }
    async fn send_ancestor(
        &self,
        peer_id: PublicKey,
        req: AncestorRequest,
    ) -> anyhow::Result<AncestorReply> {
        let vault_id = req.vault_id;
        self.sent
            .write()
            .await
            .push(SentMessage::Ancestor(peer_id, req));
        Ok(AncestorReply::NotFound { vault_id })
    }
    async fn send_head_advanced(
        &self,
        peer_id: PublicKey,
        req: HeadAdvanced,
    ) -> anyhow::Result<Ack> {
        self.sent
            .write()
            .await
            .push(SentMessage::HeadAdvanced(peer_id, req));
        Ok(Ack)
    }
    async fn send_ping(&self, peer_id: PublicKey, req: PingRequest) -> anyhow::Result<PongReply> {
        self.sent
            .write()
            .await
            .push(SentMessage::Ping(peer_id, req));
        Ok(PongReply {
            peer_id: peer_id.to_hex(),
            version: "memory-sender".into(),
            uptime_secs: 0,
        })
    }
    async fn send_kem_key(
        &self,
        peer_id: PublicKey,
        req: KemKeyRequest,
    ) -> anyhow::Result<KemKeyReply> {
        self.sent
            .write()
            .await
            .push(SentMessage::KemKey(peer_id, req));
        // The recorder holds no peer's secret, so it cannot sign for one.
        Err(anyhow::anyhow!("memory sender holds no peer keys"))
    }
}
