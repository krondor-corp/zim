//! Log-only chain pull for relay-mode peers (hubs, future browser
//! mirrors).
//!
//! What a peer that is not a member of the vault does with a pushed
//! head. It cannot open a roster, so it cannot validate anything: it
//! walks the chain by decoding the plaintext half of each manifest and
//! following `previous` links, appends every entry to its log and
//! pulls the pinned content blobs. Judging the chain is left to
//! members (`zim_core::vault::validate`).
//!
//! Used by `SyncCoordinator::pull_from_peer` when no share opens with
//! the local key — the hub-mirror path.

use crate::blobs::BlobsProvider;
use crate::iroh::{Downloader, Endpoint, Shuffled};
use zim_core::blobs::BlobStore;
use zim_core::fs::Manifest;
use zim_core::linked_data::{Hash, Link};
use zim_core::vault::{default_label, Head, VaultId, VaultLog};
use zim_crypto::PublicKey;

/// Walk the chain backward from `target_link`, appending each
/// (manifest, link) into `log` and downloading every pinned content
/// hash. No decryption — the manifest blob is plaintext DAG-CBOR.
///
/// `ancestor` (when supplied) bounds the walk: if we encounter it,
/// we stop. Pass `None` to fetch from genesis (first-contact
/// mirroring).
#[allow(clippy::too_many_arguments)]
pub async fn apply_chain_log_only<L: VaultLog>(
    vault_id: VaultId,
    target: Head,
    ancestor: Option<Link>,
    peer_id: PublicKey,
    blobs: &BlobsProvider,
    log: &L,
    endpoint: &Endpoint,
) -> anyhow::Result<()> {
    // No-op if we already have this height.
    if log
        .exists(vault_id)
        .await
        .map_err(|e| anyhow::anyhow!("log.exists({vault_id}): {e}"))?
    {
        let ours = log
            .head(vault_id, None)
            .await
            .map_err(|e| anyhow::anyhow!("log.head({vault_id}): {e}"))?;
        if ours.height >= target.height {
            return Ok(());
        }
    }

    // Pre-download the head manifest blob so the loop below can
    // decode it.
    let target_link = target.link;
    let head_hash = target_link.hash();
    download_hash(head_hash, &[peer_id], blobs, endpoint)
        .await
        .map_err(|e| anyhow::anyhow!("download head manifest blob {head_hash}: {e}"))?;

    // Walk the chain target_link → ancestor (or genesis), collecting
    // each (manifest, link) pair.
    let mut manifests: Vec<(Manifest, Link)> = Vec::new();
    let stop = ancestor.as_ref();
    let mut current_link = target_link.clone();
    loop {
        download_hash(current_link.hash(), &[peer_id], blobs, endpoint).await?;
        let manifest: Manifest = blobs.get_cbor(&current_link).await?;

        if stop.is_some_and(|sl| sl == &current_link) {
            break;
        }

        manifests.push((manifest.clone(), current_link.clone()));

        if *manifest.previous() == Link::default() {
            break;
        }
        current_link = manifest.previous().clone();
    }
    manifests.reverse();

    // Self-certification: if the walk reached a genesis, its hash
    // must equal the claimed vault id (see `zim_core::vault::VaultId`).
    if let Some((first_manifest, first_link)) = manifests.first() {
        if *first_manifest.previous() == Link::default() {
            let derived = VaultId::from_genesis_link(first_link);
            if derived != vault_id {
                anyhow::bail!(
                    "chain genesis hashes to {derived}, not the claimed vault id {vault_id} — \
                     chain rejected"
                );
            }
        }
    }

    // Append every entry and download every pin from the peer that
    // pushed: who else holds the vault is in the roster, which a relay
    // cannot read.
    for (manifest, link) in &manifests {
        let previous = (!manifest.is_genesis()).then(|| manifest.previous().clone());
        log.append(
            vault_id,
            default_label(vault_id),
            link.clone(),
            previous,
            manifest.height(),
        )
        .await
        .map_err(|e| anyhow::anyhow!("log.append height {}: {e}", manifest.height()))?;

        for hash in manifest.pins().iter() {
            download_hash(*hash, &[peer_id], blobs, endpoint).await?;
        }
    }

    Ok(())
}

async fn download_hash(
    hash: Hash,
    peer_ids: &[PublicKey],
    blobs: &BlobsProvider,
    endpoint: &Endpoint,
) -> anyhow::Result<()> {
    if blobs.stat(&hash).await.unwrap_or(false) {
        return Ok(());
    }
    let downloader = Downloader::new(blobs.protocol().store(), endpoint);
    let discovery = Shuffled::new(
        peer_ids
            .iter()
            .map(crate::iroh::to_iroh_public_key)
            .collect(),
    );
    downloader
        .download(crate::iroh::to_iroh_hash(hash), discovery)
        .await?;
    Ok(())
}
