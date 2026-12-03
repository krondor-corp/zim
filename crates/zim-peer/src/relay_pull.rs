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
use zim_core::vault::{default_label, Head, VaultId, VaultLog, VaultLogError};
use zim_crypto::PublicKey;

/// Walk the chain backward from `target`, appending each manifest to
/// `log` and downloading every pinned content hash. No decryption —
/// the walk reads only the plaintext half of each manifest.
///
/// The walk stops at the first manifest the log already holds, or at
/// genesis. Height plays no part: a branch that forks below our
/// highest entry, or ends lower than it, is stored like any other. A
/// relay keeps every branch because it cannot tell which one is valid.
pub async fn apply_chain_log_only<L: VaultLog>(
    vault_id: VaultId,
    target: Head,
    peer_id: PublicKey,
    blobs: &BlobsProvider,
    log: &L,
    endpoint: &Endpoint,
) -> anyhow::Result<()> {
    let held = |link: Link| async move {
        log.has(vault_id, link)
            .await
            .map(|heights| !heights.is_empty())
            .map_err(|e| anyhow::anyhow!("log.has({vault_id}): {e}"))
    };

    // Walk target → first held manifest (or genesis), collecting each
    // (manifest, link) pair.
    let mut manifests: Vec<(Manifest, Link)> = Vec::new();
    let mut current_link = target.link.clone();
    loop {
        if held(current_link.clone()).await? {
            break;
        }
        download_hash(current_link.hash(), &[peer_id], blobs, endpoint)
            .await
            .map_err(|e| anyhow::anyhow!("download manifest blob {}: {e}", current_link.hash()))?;
        let manifest: Manifest = blobs.get_cbor(&current_link).await?;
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
    // pushed: who else holds the vault is in the roster, which a hub
    // cannot read.
    for (manifest, link) in &manifests {
        let previous = (!manifest.is_genesis()).then(|| manifest.previous().clone());
        let appended = log
            .append(
                vault_id,
                default_label(vault_id),
                link.clone(),
                previous,
                manifest.height(),
            )
            .await;
        // Two pushes of one branch can race; the second finds it there.
        match appended {
            Ok(()) | Err(VaultLogError::Conflict) => {}
            Err(e) => anyhow::bail!("log.append height {}: {e}", manifest.height()),
        }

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
