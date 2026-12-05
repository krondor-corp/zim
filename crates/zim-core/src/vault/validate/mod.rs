//! Manifest validation: the rules every member applies before it
//! accepts someone else's manifests into its chain.
//!
//! Shared by the daemon and the web key; specified in
//! `docs/architecture/vaults/manifest.md`. A peer that is not a member
//! (a hub) cannot run any of this — it has no key that opens a roster.
//!
//! Validation is always **anchored**:
//!
//! - [`adopt`] is first contact. The reader was handed a head (by an
//!   invite, or by the member who shared the vault) and trusts it. The
//!   check is that the head opens, that rule 1 holds for as far back
//!   as the reader can read, and that the plaintext chain ends at the
//!   genesis the vault id names (rule 3).
//! - [`judge`] is every later contact. The reader holds a head it
//!   already trusts (the anchor) and is offered another (the tip).
//!   Everything on the tip's branch above the fork point must open and
//!   pass rule 1, and rule 2 is applied across the two branches.
//! - [`resolve`] folds [`judge`] over a set of tips, for a reader that
//!   is handed many at once (the web key, by a hub).
//!
//! A reader with no anchor must never pick a head out of a set of tips
//! on its own: a manifest that merely *opens* proves only that its
//! author knew the reader's public key.

use std::collections::BTreeSet;

use zim_crypto::{KemSecretKey, PrivateKey, PublicKey, SealedShare};

use super::id::VaultId;
use super::log::Head;
use crate::blobs::{BlobError, BlobStore};
use crate::fs::{Manifest, ManifestError, OpenManifest};
use crate::linked_data::Link;

#[cfg(test)]
mod tests;

/// Who is reading: what a manifest is opened with.
///
/// A member reads with its own key, which finds its share in each
/// manifest. A hub serving a published vault reads with the detached
/// share its publisher handed it; the same rules then apply to what
/// that share opens.
#[derive(Clone, Copy)]
pub enum Reader<'a> {
    Member(&'a PrivateKey),
    Grant {
        share: &'a SealedShare,
        kem: &'a KemSecretKey,
    },
}

impl Reader<'_> {
    fn open(&self, manifest: &Manifest) -> Result<OpenManifest, ManifestError> {
        match self {
            Reader::Member(key) => manifest.open(key),
            Reader::Grant { share, kem } => manifest.open_with_share(share, kem),
        }
    }
}

impl<'a> From<&'a PrivateKey> for Reader<'a> {
    fn from(key: &'a PrivateKey) -> Self {
        Reader::Member(key)
    }
}

/// Why a manifest (and everything above it) is not acceptable.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Rejection {
    /// The blob is not a manifest.
    #[error("not a manifest")]
    Undecodable,
    /// The chain below it is broken: a height that does not follow its
    /// parent's, a different vault nonce, or no ancestor in common
    /// with the chain the reader holds.
    #[error("not chained to this vault")]
    Unchained,
    /// It does not open with the reader's key, or its signature is bad.
    #[error("does not open")]
    Unreadable,
    /// Rule 1: its author was not a member in the previous manifest.
    #[error("author was not a member")]
    AuthorNotMember,
    /// The branch forks from a point the reader cannot read (before it
    /// joined), so nothing on it can be checked.
    #[error("forks from before the reader joined")]
    ForkUnreadable,
}

#[derive(Debug, thiserror::Error)]
pub enum ValidateError {
    /// The candidate is invalid. Safe to discard (and to ask a hub to
    /// prune).
    #[error("invalid: {0}")]
    Invalid(#[from] Rejection),
    /// A blob needed to decide is missing or the store failed. Says
    /// nothing about validity; try again later.
    #[error("cannot validate yet: {0}")]
    Unavailable(BlobError),
    /// The reader's own anchor does not open. The reader is on a chain
    /// it cannot read — a bug or a corrupted store, not an attack.
    #[error("the trusted head does not open")]
    Anchor,
}

/// The outcome of weighing a tip against the head the reader trusts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// The last manifest both lineages share.
    pub fork: Head,
    /// The last valid manifest on the reader's own lineage. The anchor
    /// itself, unless rule 2 cut it.
    pub ours: Head,
    /// The last valid manifest on the tip's branch. The tip itself when
    /// the whole branch is valid; `fork` when none of it is.
    pub theirs: Head,
}

impl Verdict {
    /// The head to stand on when the two lineages are not merged: the
    /// surviving end with the greater height, then the greater link.
    pub fn head(&self) -> &Head {
        if (self.theirs.height, &self.theirs.link) > (self.ours.height, &self.ours.link) {
            &self.theirs
        } else {
            &self.ours
        }
    }
}

/// What [`resolve`] made of a set of tips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    /// The valid head.
    pub head: Head,
    /// Tips that are invalid, whole or in part. A hub should prune them.
    pub invalid: Vec<Link>,
    /// Tips that could not be judged because blobs were missing.
    pub unavailable: Vec<Link>,
}

/// A manifest on a branch above the fork point, opened.
struct Step {
    head: Head,
    author: PublicKey,
    /// Members the previous manifest listed and this one does not.
    removed: Vec<PublicKey>,
}

async fn load<B: BlobStore>(blobs: &B, link: &Link) -> Result<Manifest, ValidateError> {
    match blobs.get_cbor::<Manifest, _>(link).await {
        Ok(manifest) => Ok(manifest),
        Err(BlobError::Decode(_)) => Err(Rejection::Undecodable.into()),
        Err(e) => Err(ValidateError::Unavailable(e)),
    }
}

/// Load the parent of `child`, checking the plaintext chain: the height
/// must step down by one and the vault nonce must not change.
async fn parent<B: BlobStore>(
    blobs: &B,
    child: &Manifest,
) -> Result<(Link, Manifest), ValidateError> {
    if child.height() == 0 {
        return Err(Rejection::Unchained.into());
    }
    let link = child.previous().clone();
    let manifest = load(blobs, &link).await?;
    if manifest.height() + 1 != child.height() || manifest.nonce() != child.nonce() {
        return Err(Rejection::Unchained.into());
    }
    Ok((link, manifest))
}

/// First contact (rule 3): check a head the reader was *given* and has
/// no history for.
///
/// The head must open. Walking back, every manifest the reader can
/// open must have been written by a member of the one before it
/// (rule 1); from the first manifest that does not open, history is
/// trusted by hash, and the plaintext chain must end at the genesis
/// `vault_id` names.
pub async fn adopt<'a, B: BlobStore>(
    blobs: &B,
    reader: impl Into<Reader<'a>>,
    vault_id: VaultId,
    tip: &Link,
) -> Result<Head, ValidateError> {
    let reader = reader.into();
    let manifest = load(blobs, tip).await?;
    let head = Head::new(tip.clone(), manifest.height());
    let mut open = Some(reader.open(&manifest).map_err(|_| Rejection::Unreadable)?);
    let mut link = tip.clone();
    let mut manifest = manifest;

    while manifest.height() > 0 {
        let (below_link, below) = parent(blobs, &manifest).await?;
        // Once one manifest does not open, nothing below it is tried:
        // that is where the reader joined.
        let below_open = match &open {
            Some(_) => reader.open(&below).ok(),
            None => None,
        };
        if let (Some(above), Some(below_open)) = (&open, &below_open) {
            if !below_open.roster.is_member(&above.author) {
                return Err(Rejection::AuthorNotMember.into());
            }
        }
        open = below_open;
        link = below_link;
        manifest = below;
    }

    if !manifest.is_genesis() || VaultId::from_genesis_link(&link) != vault_id {
        return Err(Rejection::Unchained.into());
    }
    if let Some(genesis) = &open {
        if !genesis.roster.is_member(&genesis.author) {
            return Err(Rejection::AuthorNotMember.into());
        }
    }
    Ok(head)
}

/// Weigh `tip` against `anchor`, a head the reader already trusts.
///
/// Finds the fork point, checks rule 1 along the tip's branch (cutting
/// it back to its valid prefix), then applies rule 2 both ways.
/// `Err(Invalid)` means nothing of the tip is usable.
pub async fn judge<'a, B: BlobStore>(
    blobs: &B,
    reader: impl Into<Reader<'a>>,
    anchor: &Link,
    tip: &Link,
) -> Result<Verdict, ValidateError> {
    let reader = reader.into();
    let mut ours = (anchor.clone(), load(blobs, anchor).await.map_err(own)?);
    let mut theirs = (tip.clone(), load(blobs, tip).await?);
    if theirs.1.nonce() != ours.1.nonce() {
        return Err(Rejection::Unchained.into());
    }
    let anchor_head = Head::new(anchor.clone(), ours.1.height());

    // Walk both lineages down, the higher one first, to the manifest
    // they share. Heights strictly decrease, so this terminates.
    let mut ours_above = Vec::new();
    let mut theirs_above = Vec::new();
    while ours.0.hash() != theirs.0.hash() {
        if theirs.1.height() >= ours.1.height() {
            let below = parent(blobs, &theirs.1).await?;
            theirs_above.push(std::mem::replace(&mut theirs, below));
        } else {
            let below = parent(blobs, &ours.1).await.map_err(own)?;
            ours_above.push(std::mem::replace(&mut ours, below));
        }
    }
    ours_above.reverse();
    theirs_above.reverse();

    let (fork_link, fork) = ours;
    let fork_head = Head::new(fork_link, fork.height());
    let fork_open = match reader.open(&fork) {
        Ok(open) => open,
        // Nothing above the anchor: the anchor itself must open.
        Err(_) if ours_above.is_empty() => return Err(ValidateError::Anchor),
        Err(_) => return Err(Rejection::ForkUnreadable.into()),
    };

    // Our own lineage is already trusted; open it for its removals.
    let mut ours_steps = Vec::with_capacity(ours_above.len());
    let mut below = fork_open.clone();
    for (link, manifest) in &ours_above {
        let open = reader.open(manifest).map_err(|_| ValidateError::Anchor)?;
        ours_steps.push(step(link, manifest, &below, &open));
        below = open;
    }

    // Rule 1 along their branch: keep the prefix that opens and whose
    // authors were members.
    let mut theirs_steps = Vec::with_capacity(theirs_above.len());
    let mut below = fork_open;
    for (link, manifest) in &theirs_above {
        let Ok(open) = reader.open(manifest) else {
            break;
        };
        if !below.roster.is_member(&open.author) {
            break;
        }
        theirs_steps.push(step(link, manifest, &below, &open));
        below = open;
    }

    let (ours_len, theirs_len) = cut_removed(&ours_steps, &theirs_steps);

    let end = |steps: &[Step], len: usize| match len {
        0 => fork_head.clone(),
        n => steps[n - 1].head.clone(),
    };
    Ok(Verdict {
        ours: if ours_len == ours_steps.len() {
            anchor_head
        } else {
            end(&ours_steps, ours_len)
        },
        theirs: end(&theirs_steps, theirs_len),
        fork: fork_head,
    })
}

/// A failure on the reader's own lineage is never the tip's fault.
fn own(e: ValidateError) -> ValidateError {
    match e {
        ValidateError::Invalid(_) => ValidateError::Anchor,
        other => other,
    }
}

fn step(link: &Link, manifest: &Manifest, below: &OpenManifest, open: &OpenManifest) -> Step {
    Step {
        head: Head::new(link.clone(), manifest.height()),
        author: open.author,
        removed: below.roster.removed_in(&open.roster),
    }
}

/// Where `victim` must be cut because `remover` removed one of its
/// authors: the index of the victim's first manifest by a removed
/// member, and the index of the manifest that removed them.
fn cut_by(victim: &[Step], remover: &[Step]) -> Option<(usize, usize)> {
    victim.iter().enumerate().find_map(|(at, step)| {
        remover
            .iter()
            .position(|r| r.removed.contains(&step.author))
            .map(|by| (at, by))
    })
}

/// Rule 2: removal overrides concurrent branches. Returns how many
/// manifests of each branch survive.
///
/// A removal only counts while the manifest that made it survives, so
/// cuts are applied one at a time until nothing changes. When each
/// branch's removal would erase the other's, the removal written by
/// the member with the smaller identity stands: a fixed property of
/// the two members, which neither can change after the fork.
fn cut_removed(ours: &[Step], theirs: &[Step]) -> (usize, usize) {
    let (mut ours_len, mut theirs_len) = (ours.len(), theirs.len());
    loop {
        let (a, b) = (&ours[..ours_len], &theirs[..theirs_len]);
        match (cut_by(a, b), cut_by(b, a)) {
            (None, None) => return (ours_len, theirs_len),
            (Some((cut_a, _)), None) => ours_len = cut_a,
            (None, Some((cut_b, _))) => theirs_len = cut_b,
            (Some((cut_a, by_b)), Some((cut_b, by_a))) => {
                // Does each side's removing manifest outlive its own cut?
                match (by_a < cut_a, by_b < cut_b) {
                    (true, true) => (ours_len, theirs_len) = (cut_a, cut_b),
                    (true, false) => theirs_len = cut_b,
                    (false, true) => ours_len = cut_a,
                    (false, false) if a[by_a].author < b[by_b].author => theirs_len = cut_b,
                    (false, false) => ours_len = cut_a,
                }
            }
        }
    }
}

/// Resolve the valid head among `tips`, starting from `anchor`, the
/// head the reader already trusts.
///
/// Each tip is judged against the best head so far. A tip that is cut
/// anywhere is invalid; when rule 2 cuts the best head instead, the
/// tip that carries the removal takes over. The result does not depend
/// on the order of `tips`.
pub async fn resolve<'a, B: BlobStore>(
    blobs: &B,
    reader: impl Into<Reader<'a>>,
    anchor: &Link,
    tips: &[Link],
) -> Result<Resolution, ValidateError> {
    let reader = reader.into();
    let anchor_height = load(blobs, anchor).await.map_err(own)?.height();
    let mut best = Head::new(anchor.clone(), anchor_height);
    let mut invalid = BTreeSet::new();
    let mut unavailable = BTreeSet::new();

    // Moving `best` can change how an earlier tip is judged, so repeat
    // until a pass leaves it alone. Every move either rejects a tip or
    // raises `best`, which bounds the passes.
    for _ in 0..=tips.len() * 2 {
        let before = best.clone();
        unavailable.clear();
        for tip in tips {
            if invalid.contains(tip) || tip.hash() == best.link.hash() {
                continue;
            }
            let verdict = match judge(blobs, reader, &best.link, tip).await {
                Ok(verdict) => verdict,
                Err(ValidateError::Invalid(_)) => {
                    invalid.insert(tip.clone());
                    continue;
                }
                Err(ValidateError::Unavailable(_)) => {
                    unavailable.insert(tip.clone());
                    continue;
                }
                Err(ValidateError::Anchor) => return Err(ValidateError::Anchor),
            };
            if verdict.theirs.link.hash() != tip.hash() {
                invalid.insert(tip.clone());
            }
            if verdict.ours != best {
                // Rule 2 cut the head we stood on.
                if let Some(cut) = tips.iter().find(|t| t.hash() == best.link.hash()) {
                    invalid.insert(cut.clone());
                }
            }
            best = verdict.head().clone();
        }
        if best == before {
            break;
        }
    }

    Ok(Resolution {
        head: best,
        invalid: invalid.into_iter().collect(),
        unavailable: unavailable.into_iter().collect(),
    })
}
