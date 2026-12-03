//! Wire-level Request/Reply structs for the sync protocol.
//!
//! Three families, all serde-serializable so they can ride any
//! transport (iroh bidirectional streams, HTTP, in-memory test bus):
//!
//! - **Head** — "what are your tips for this vault?" A member answers
//!   with its head; a relay with every branch it holds.
//! - **Probe** — initiator-driven bisect: "do you have any of these
//!   `(height, link)` pairs in your log?" One round-trip handles the
//!   common case (recent divergence ≤ 2^sample_size versions).
//! - **Ancestor** — higher-level "find the common ancestor between us
//!   for this vault." The responder may handle this by running its own
//!   probe loop and returning the answer in one round-trip, or may
//!   reply with `Defer { sample }` asking the initiator to bisect.
//!
//! These types know nothing about transport. The coordinator owns the
//! send/receive plumbing.

use serde::{Deserialize, Serialize};

use zim_core::vault::{Head, VaultId};
use zim_crypto::SignedKemKey;

// ─── Head ───────────────────────────────────────────────────────────

/// "What are your tips for vault `vault_id`?"
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeadRequest {
    pub vault_id: VaultId,
}

/// Reply to [`HeadRequest`]: every tip of the responder's log, greatest
/// (height, link) first. Empty if the responder doesn't know the vault.
///
/// A member's log has been validated, so it normally answers with one
/// head. A relay (a hub) cannot validate: it answers with every branch
/// it was pushed, and the asker judges each one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeadReply {
    pub vault_id: VaultId,
    pub tips: Vec<Head>,
}

// ─── Probe ──────────────────────────────────────────────────────────

/// "Do you have any of these chain positions in your log? Reply
/// with the deepest match."
///
/// `sample` is built via [`zim_core::vault::VaultLog::exponential_sample`]
/// and should be in descending-by-height order. The responder scans it
/// and returns the first entry it shares.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeRequest {
    pub vault_id: VaultId,
    pub sample: Vec<Head>,
}

/// Reply to [`ProbeRequest`]. `highest` is `None` if no sample entry
/// is in our log (we either don't know this vault or diverged before
/// any sampled height).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeReply {
    pub vault_id: VaultId,
    pub highest: Option<Head>,
}

// ─── Ancestor ───────────────────────────────────────────────────────

/// "Tell me the common ancestor between your chain and mine for
/// vault `vault_id`, given my current head."
///
/// Higher-level than [`ProbeRequest`]: the initiator names only its
/// head and the responder decides how to answer (one-shot if they can
/// compute it locally, or by asking for a probe sample via
/// [`AncestorReply::NeedProbe`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AncestorRequest {
    pub vault_id: VaultId,
    pub initiator_head: Head,
}

/// Reply to [`AncestorRequest`].
///
/// There is deliberately no "divergent vaults" variant: vault ids
/// derive from the genesis hash, so two verified chains for the same
/// id always intersect — at worst at genesis. A chain that doesn't
/// is *not this vault* and fails verification upstream.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AncestorReply {
    /// We computed the ancestor and here it is.
    Found { vault_id: VaultId, ancestor: Head },
    /// We don't know this vault.
    NotFound { vault_id: VaultId },
    /// We can't compute the ancestor from the initiator's head alone
    /// (e.g. our log doesn't have a fast index). Send us a probe
    /// sample and we'll answer with the deepest match.
    NeedProbe { vault_id: VaultId },
}

impl AncestorReply {
    pub fn vault_id(&self) -> VaultId {
        match self {
            Self::Found { vault_id, .. }
            | Self::NotFound { vault_id }
            | Self::NeedProbe { vault_id } => *vault_id,
        }
    }
}

// ─── Ping ───────────────────────────────────────────────────────────

/// "Are you there? Tell me about yourself." Cheap connectivity probe;
/// the reply carries identity + version + uptime so the caller can
/// render `peers ping <nick>` output without round-tripping anything
/// else.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PingRequest;

/// Reply payload for [`PingRequest`]. `version` is whatever string
/// the responder chose to advertise — typically `BuildInfo::version`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PongReply {
    /// Hex of the responder's pubkey — lets the caller sanity-check
    /// against the address-book entry they thought they were dialing.
    pub peer_id: String,
    pub version: String,
    pub uptime_secs: u64,
}

// ─── KEM key ────────────────────────────────────────────────────────

/// "What is your X-Wing public key?" Asked before sealing a vault share
/// to a peer known only by its Ed25519 identity (a `did:key` contact):
/// the KEM key cannot be derived from that identity, so the peer hands
/// it over, signed.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KemKeyRequest;

/// Reply to [`KemKeyRequest`]: the responder's KEM public key signed by
/// its identity key. The asker verifies it against the identity it
/// dialed — never trusts it as-is. That signature is classical
/// (Ed25519): forging it is an active attack at share time, not
/// harvest-now-decrypt-later.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KemKeyReply {
    pub key: SignedKemKey,
}

// ─── Head advanced (push) ───────────────────────────────────────────

/// "I just advanced to this head on `vault_id` — come pull." The sole
/// notify push: a fire-and-forget message the receiver acks, then
/// turns into an `Effect::PullFromPeer`. Acceptance is decided by the
/// receiver's [`AcceptPolicy`](crate::AcceptPolicy); a known vault
/// fast-forwards.
///
/// It names no recipient: a peer pushes to every sync peer and member
/// in the vault's roster, and a peer that holds the vault for others
/// (a hub) keeps no list of whom it holds it for.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeadAdvanced {
    pub vault_id: VaultId,
    pub head: Head,
}

// ─── Ack ────────────────────────────────────────────────────────────

/// Bare acknowledgement — wire-level "I got it." Carries no payload;
/// the unit struct exists only so every `WireReply` variant has a
/// uniformly-shaped body (lets the `wire_protocol!` macro stay
/// special-case-free).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Ack;
