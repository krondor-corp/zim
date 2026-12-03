//! Opening a vault from a log that cannot be trusted to name its head.
//!
//! A hub keeps every branch it is pushed and cannot judge any of them,
//! so what it serves is a set of tips. A member that reads a vault
//! through a hub (the web key) picks its head here, with the rules in
//! [`validate`], and cleans up after itself:
//!
//! 1. Resolve the valid head among the log's tips, from the head the
//!    reader last trusted (its anchor), or by adopting one on first
//!    contact.
//! 2. Open the vault there.
//! 3. Merge any write of the reader's own that was left on a side
//!    branch (it wrote while someone else did).
//! 4. Ask the log to prune the tips that were invalid, and the side
//!    branches just merged.
//!
//! Specified in `docs/architecture/vaults/hub.md`.

use std::fmt::{Debug, Display};

use zim_crypto::PrivateKey;

use super::chain;
use super::validate::{self, ValidateError};
use super::{Vault, VaultError, VaultId, VaultLog, VaultLogError};
use crate::blobs::BlobStore;
use crate::fs::{FsError, Manifest};
use crate::linked_data::Link;

#[cfg(test)]
mod tests;

#[derive(Debug, thiserror::Error)]
pub enum ResolveError<L: Display + Debug> {
    /// The log has nothing for this vault.
    #[error("the vault is not here")]
    NotFound,
    /// First contact, and no tip opens with the reader's key and
    /// chains to the vault id: the reader is not a member of anything
    /// on offer.
    #[error("nothing here opens for this key")]
    NotAMember,
    #[error(transparent)]
    Validate(#[from] ValidateError),
    #[error(transparent)]
    Vault(#[from] VaultError<L>),
    #[error("merge: {0}")]
    Merge(FsError),
}

impl<L: Display + Debug> From<VaultLogError<L>> for ResolveError<L> {
    fn from(e: VaultLogError<L>) -> Self {
        Self::Vault(e.into())
    }
}

/// Open vault `id` at its valid head among `log`'s tips.
///
/// `anchor` is the head the reader last validated, `None` on first
/// contact. The caller keeps the returned vault's
/// [`manifest_link`](Vault::manifest_link) as its next anchor.
pub async fn open_resolved<B: BlobStore, L: VaultLog>(
    id: VaultId,
    blobs: B,
    log: L,
    key: &PrivateKey,
    anchor: Option<&Link>,
) -> Result<Vault<B, L>, ResolveError<L::Error>> {
    let tips: Vec<Link> = log
        .tips(id, &[])
        .await?
        .into_iter()
        .map(|tip| tip.link)
        .collect();
    if tips.is_empty() {
        return Err(ResolveError::NotFound);
    }

    let anchor = match anchor {
        Some(anchor) => anchor.clone(),
        None => first_contact(&blobs, key, id, &tips).await?,
    };
    let resolution = validate::resolve(&blobs, key, &anchor, &tips).await?;
    let mut vault =
        Vault::open_with_head(id, resolution.head.link.clone(), blobs, log, key).await?;

    // Entries to retire: the invalid part of each invalid branch, and
    // our own side branches once they are merged.
    let mut retire = Vec::new();
    for tip in &resolution.invalid {
        retire.extend(invalid_part(vault.blobs(), key, &resolution.head.link, tip).await);
    }
    for tip in &tips {
        if resolution.invalid.contains(tip) || resolution.unavailable.contains(tip) {
            continue;
        }
        if merge_own_orphan(&mut vault, key, tip).await? {
            retire.push(tip.clone());
        }
    }

    // Pruning tidies what the log serves next time. A failure costs a
    // repeat of this work, not correctness.
    if !retire.is_empty() {
        if let Err(e) = vault.log().prune(id, &retire).await {
            tracing::debug!(vault_id = %id, "prune after resolve: {e}");
        }
    }
    Ok(vault)
}

/// Rule 3: with no history of its own, the reader takes the highest tip
/// that opens for it and chains to the vault id. Rule 2 is applied
/// across all the tips afterwards, so which one is tried first does not
/// decide the head.
async fn first_contact<B: BlobStore, E: Display + Debug>(
    blobs: &B,
    key: &PrivateKey,
    id: VaultId,
    tips: &[Link],
) -> Result<Link, ResolveError<E>> {
    let mut unavailable = None;
    for tip in tips {
        match validate::adopt(blobs, key, id, tip).await {
            Ok(head) => return Ok(head.link),
            Err(ValidateError::Invalid(_)) => continue,
            Err(e) => unavailable = Some(e),
        }
    }
    // A tip we could not fetch might have been ours: say so rather
    // than claim we are not a member.
    Err(unavailable.map_or(ResolveError::NotAMember, ResolveError::Validate))
}

/// The entries of an invalid branch that have to go: from `tip` down to
/// the last manifest on it that is still valid. Pruning only the tip
/// would uncover the invalid manifest below it as the next tip. When
/// the branch cannot be walked (junk, a missing blob), that is the tip
/// alone.
async fn invalid_part<B: BlobStore>(
    blobs: &B,
    key: &PrivateKey,
    head: &Link,
    tip: &Link,
) -> Vec<Link> {
    let mut doomed = vec![tip.clone()];
    let Ok(verdict) = validate::judge(blobs, key, head, tip).await else {
        return doomed;
    };
    // Valid against the final head after all: leave it be.
    if verdict.theirs.link.hash() == tip.hash() {
        return Vec::new();
    }
    let mut link = tip.clone();
    loop {
        let Ok(manifest) = blobs.get_cbor::<Manifest, _>(&link).await else {
            break;
        };
        if manifest.is_genesis() {
            break;
        }
        link = manifest.previous().clone();
        if link.hash() == verdict.theirs.link.hash() {
            break;
        }
        doomed.push(link.clone());
    }
    doomed
}

/// If `tip` is a valid branch this reader wrote that the head does not
/// include, replay it onto the head and save. Returns whether it did.
///
/// Only the reader's own branches: anyone else's is theirs to merge,
/// and two members merging the same pair fork again at the merge.
async fn merge_own_orphan<B: BlobStore, L: VaultLog>(
    vault: &mut Vault<B, L>,
    key: &PrivateKey,
    tip: &Link,
) -> Result<bool, ResolveError<L::Error>> {
    let head = vault.manifest_link().clone();
    if head.hash() == tip.hash() {
        return Ok(false);
    }
    let blobs = vault.blobs().clone();
    let Ok(verdict) = validate::judge(&blobs, key, &head, tip).await else {
        return Ok(false);
    };
    // Cut somewhere, or already below the head.
    if verdict.theirs.link.hash() != tip.hash() || verdict.fork.link.hash() == tip.hash() {
        return Ok(false);
    }
    let open = |link: Link| {
        let blobs = blobs.clone();
        async move {
            let manifest: Manifest = blobs.get_cbor(&link).await.map_err(VaultError::from)?;
            manifest.open(key).map_err(VaultError::from)
        }
    };
    let theirs = open(tip.clone()).await?;
    if theirs.author != key.public() {
        return Ok(false);
    }
    let fork = open(verdict.fork.link.clone()).await?;

    vault.merge_roster(&fork.roster, &theirs.roster)?;
    chain::merge(vault.fs(), &head, key, tip, Some(&verdict.fork.link))
        .await
        .map_err(ResolveError::Merge)?;
    vault.save().await?;
    Ok(true)
}
