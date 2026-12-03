//! Sealing a root [`EntryRatchet`] *state* to a shareholder, post-quantum.
//!
//! The vault root is ratcheted like every other entity, but its key is
//! what gets *distributed*: shareholders must hold the ratchet state,
//! not just a derived key, so they can bring it forward to any later
//! height themselves (`advanced_by(height - sealed_at)`). That is what
//! lets a save just advance instead of re-minting every share, and what
//! makes a grant "from this version onward" by construction.
//!
//! Construction (algorithm tag `0x01`):
//!
//! ```text
//! (kem_ct, ss) = X-Wing.Encap(recipient_kem_pk)
//! key          = HKDF-SHA256(ikm = ss, info = "zim/share/xwing-chacha20poly1305/v1" || context)
//! body         = ChaCha20-Poly1305(key, nonce = 0, aad = tag, bincode { ratchet, sealed_at })
//! share        = tag (1) || kem_ct (1120) || body
//! ```
//!
//! - **Unaddressed.** A share names no recipient and every share is the
//!   same size, so a holder of the manifest learns how many grants
//!   exist but not whose they are. Recipients find theirs by *trial
//!   decryption*: [`SealedShare::open`] fails with
//!   [`SealedShareError::NotForRecipient`] on everyone else's.
//! - **`sealed_at` is inside the AEAD**, so it is authenticated and does
//!   not reveal when a member joined.
//! - **`context`** is the vault's genesis nonce ([`VaultNonce`]), so a
//!   share lifted into another vault does not open. It cannot be the
//!   vault id: the id is the hash of the genesis manifest, which
//!   contains the shares. The nonce is constant across a vault's
//!   versions, so it separates vaults, not versions.
//! - The zero nonce is safe because `key` is single-use — it comes from
//!   a fresh encapsulation every time.
//!
//! Revocation consequence: a holder can derive every *later* key from
//! their state, so revoking someone means re-seeding the root lineage
//! and re-sealing to the remaining holders. Nothing here enforces that;
//! the vault does.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, KeyInit, Nonce};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use serde_with::DeserializeAs as _;
use sha2::Sha256;

use crate::kem::{KemError, KemPublicKey, KemSecretKey, KEM_CIPHERTEXT_SIZE};
use crate::ratchet::EntryRatchet;

mod vault_nonce;

pub use vault_nonce::VaultNonce;

/// Algorithm tag: X-Wing + HKDF-SHA256 + ChaCha20-Poly1305.
const ALG_XWING_CHACHA20POLY1305: u8 = 0x01;
/// HKDF `info` prefix for the share-wrapping key. Part of the format.
const SHARE_KEY_LABEL: &[u8] = b"zim/share/xwing-chacha20poly1305/v1";
/// tag || kem ciphertext.
const HEADER_SIZE: usize = 1 + KEM_CIPHERTEXT_SIZE;

#[derive(thiserror::Error, Debug)]
pub enum SealedShareError {
    /// The share did not open with this key and context. Expected for
    /// every share but the recipient's own during trial decryption;
    /// indistinguishable (by design) from a tampered share.
    #[error("share is not sealed to this recipient")]
    NotForRecipient,
    #[error("unknown share algorithm tag {0:#04x}")]
    UnknownAlgorithm(u8),
    #[error("share is malformed")]
    Malformed,
    #[error("kem error: {0}")]
    Kem(#[from] KemError),
    #[error("ratchet state malformed: {0}")]
    Codec(String),
}

/// What a share carries: the root ratchet state and the manifest height
/// whose root key that state derives. The holder advances by
/// `current_height - sealed_at` to catch up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootGrant {
    pub ratchet: EntryRatchet,
    pub sealed_at: u64,
}

/// A [`RootGrant`] sealed to one (unnamed) recipient.
///
/// Serializes as raw bytes in binary formats (the manifest) and as
/// unpadded base64url text in human-readable ones (JSON bodies).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SealedShare(Vec<u8>);

impl std::fmt::Display for SealedShare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&URL_SAFE_NO_PAD.encode(&self.0))
    }
}

impl std::str::FromStr for SealedShare {
    type Err = SealedShareError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        URL_SAFE_NO_PAD
            .decode(s)
            .map(Self)
            .map_err(|_| SealedShareError::Malformed)
    }
}

impl Serialize for SealedShare {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            serializer.collect_str(self)
        } else {
            serializer.serialize_bytes(&self.0)
        }
    }
}

impl<'de> Deserialize<'de> for SealedShare {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if deserializer.is_human_readable() {
            String::deserialize(deserializer)?
                .parse()
                .map_err(serde::de::Error::custom)
        } else {
            serde_with::Bytes::deserialize_as(deserializer).map(Self)
        }
    }
}

impl SealedShare {
    /// Seal `ratchet` — the root state that derives the root key at
    /// manifest height `sealed_at` — to the holder of `recipient`, for
    /// the vault whose genesis nonce is `context`.
    pub fn seal(
        ratchet: &EntryRatchet,
        sealed_at: u64,
        recipient: &KemPublicKey,
        context: &VaultNonce,
    ) -> Result<Self, SealedShareError> {
        let grant = RootGrant {
            ratchet: ratchet.clone(),
            sealed_at,
        };
        let plaintext =
            bincode::serialize(&grant).map_err(|e| SealedShareError::Codec(e.to_string()))?;

        let (kem_ciphertext, shared_secret) = recipient.encapsulate()?;
        let body = cipher(&shared_secret, context)
            .encrypt(
                &Nonce::default(),
                Payload {
                    msg: &plaintext,
                    aad: &[ALG_XWING_CHACHA20POLY1305],
                },
            )
            .map_err(|_| SealedShareError::Malformed)?;

        let mut sealed = Vec::with_capacity(HEADER_SIZE + body.len());
        sealed.push(ALG_XWING_CHACHA20POLY1305);
        sealed.extend_from_slice(&kem_ciphertext);
        sealed.extend_from_slice(&body);
        Ok(Self(sealed))
    }

    /// Try to open the share as `recipient`, as a share of the vault
    /// whose genesis nonce is `context`. This is the trial
    /// decryption step: [`SealedShareError::NotForRecipient`] means
    /// "not mine, try the next one".
    pub fn open(
        &self,
        recipient: &KemSecretKey,
        context: &VaultNonce,
    ) -> Result<RootGrant, SealedShareError> {
        let (&tag, rest) = self.0.split_first().ok_or(SealedShareError::Malformed)?;
        if tag != ALG_XWING_CHACHA20POLY1305 {
            return Err(SealedShareError::UnknownAlgorithm(tag));
        }
        if rest.len() <= KEM_CIPHERTEXT_SIZE {
            return Err(SealedShareError::Malformed);
        }
        let (kem_ciphertext, body) = rest.split_at(KEM_CIPHERTEXT_SIZE);

        let shared_secret = recipient.decapsulate(kem_ciphertext)?;
        let plaintext = cipher(&shared_secret, context)
            .decrypt(
                &Nonce::default(),
                Payload {
                    msg: body,
                    aad: &[tag],
                },
            )
            .map_err(|_| SealedShareError::NotForRecipient)?;
        bincode::deserialize(&plaintext).map_err(|e| SealedShareError::Codec(e.to_string()))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// The single-use AEAD keyed from a KEM shared secret for `context`.
fn cipher(shared_secret: &[u8], context: &VaultNonce) -> ChaCha20Poly1305 {
    let mut key = Key::default();
    Hkdf::<Sha256>::new(None, shared_secret)
        .expand_multi_info(&[SHARE_KEY_LABEL, context.as_bytes()], &mut key)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    ChaCha20Poly1305::new(&key)
}

impl std::fmt::Debug for SealedShare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SealedShare({} bytes)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::PrivateKey;

    #[test]
    fn bob_recovers_the_root_state_alice_sealed_and_catches_up() {
        let vault = VaultNonce::generate();
        // Alice seals the root ratchet at height 3 to Bob's KEM key.
        let bob = PrivateKey::generate();
        let root_at_3 = EntryRatchet::seed().advanced_by(3);
        let share = SealedShare::seal(&root_at_3, 3, &bob.kem().public(), &vault).unwrap();

        // Bob recovers the exact state and the height it was sealed at…
        let grant = share.open(&bob.kem(), &vault).unwrap();
        assert_eq!(grant.ratchet, root_at_3);
        assert_eq!(grant.sealed_at, 3);

        // …and brings it forward to height 5 to read the current version.
        assert_eq!(
            grant.ratchet.advanced_by(5 - grant.sealed_at).key(),
            root_at_3.advanced_by(2).key()
        );
    }

    #[test]
    fn bob_finds_his_share_among_unaddressed_ones_by_trial_decryption() {
        let vault = VaultNonce::generate();
        // Alice shares a vault with Bob and Carol. The manifest carries
        // three shares and no hint of whose is whose.
        let alice = PrivateKey::generate();
        let bob = PrivateKey::generate();
        let carol = PrivateKey::generate();
        let root = EntryRatchet::seed();
        let shares: Vec<SealedShare> = [&carol, &alice, &bob]
            .iter()
            .map(|holder| SealedShare::seal(&root, 0, &holder.kem().public(), &vault).unwrap())
            .collect();

        // Every share looks the same from outside.
        assert!(shares
            .iter()
            .all(|s| s.as_bytes().len() == shares[0].as_bytes().len()));

        // Bob tries each: exactly one opens, the rest say "not yours".
        let bob_kem = bob.kem();
        let outcomes: Vec<_> = shares.iter().map(|s| s.open(&bob_kem, &vault)).collect();
        assert!(matches!(
            outcomes[0],
            Err(SealedShareError::NotForRecipient)
        ));
        assert!(matches!(
            outcomes[1],
            Err(SealedShareError::NotForRecipient)
        ));
        assert_eq!(outcomes[2].as_ref().unwrap().ratchet, root);
    }

    #[test]
    fn a_share_sealed_to_bob_is_useless_to_mallory() {
        let vault = VaultNonce::generate();
        let bob = PrivateKey::generate();
        let mallory = PrivateKey::generate();
        let share =
            SealedShare::seal(&EntryRatchet::seed(), 0, &bob.kem().public(), &vault).unwrap();
        assert!(matches!(
            share.open(&mallory.kem(), &vault),
            Err(SealedShareError::NotForRecipient)
        ));
    }

    #[test]
    fn mallory_cannot_replay_bobs_share_into_another_vault() {
        // Mallory copies Bob's share from vault A's manifest into a
        // manifest for vault B. Bob's client opens shares with the nonce
        // of the vault it is reading as context, so the transplant does
        // not open.
        let bob = PrivateKey::generate();
        let vault_a = VaultNonce::generate();
        let vault_b = VaultNonce::generate();
        let share =
            SealedShare::seal(&EntryRatchet::seed(), 0, &bob.kem().public(), &vault_a).unwrap();
        assert!(share.open(&bob.kem(), &vault_a).is_ok());
        assert!(matches!(
            share.open(&bob.kem(), &vault_b),
            Err(SealedShareError::NotForRecipient)
        ));
    }

    #[test]
    fn mallory_flipping_any_part_of_bobs_share_breaks_it() {
        let vault = VaultNonce::generate();
        let bob = PrivateKey::generate();
        let share =
            SealedShare::seal(&EntryRatchet::seed(), 9, &bob.kem().public(), &vault).unwrap();

        // In the KEM ciphertext, and in the body (where sealed_at lives).
        for index in [1, HEADER_SIZE, share.0.len() - 1] {
            let mut tampered = share.clone();
            tampered.0[index] ^= 0x01;
            assert!(matches!(
                tampered.open(&bob.kem(), &vault),
                Err(SealedShareError::NotForRecipient)
            ));
        }
    }

    #[test]
    fn a_share_with_an_unknown_algorithm_tag_is_named_as_such() {
        let vault = VaultNonce::generate();
        // A future format bob's build does not know yet.
        let bob = PrivateKey::generate();
        let mut share =
            SealedShare::seal(&EntryRatchet::seed(), 0, &bob.kem().public(), &vault).unwrap();
        share.0[0] = 0x7f;
        assert!(matches!(
            share.open(&bob.kem(), &vault),
            Err(SealedShareError::UnknownAlgorithm(0x7f))
        ));

        // And junk that is too short to be a share at all.
        assert!(matches!(
            SealedShare(Vec::new()).open(&bob.kem(), &vault),
            Err(SealedShareError::Malformed)
        ));
        assert!(matches!(
            SealedShare(vec![ALG_XWING_CHACHA20POLY1305; HEADER_SIZE]).open(&bob.kem(), &vault),
            Err(SealedShareError::Malformed)
        ));
    }

    #[test]
    fn sealed_share_round_trips_through_serde() {
        let vault = VaultNonce::generate();
        let bob = PrivateKey::generate();
        let share =
            SealedShare::seal(&EntryRatchet::seed(), 7, &bob.kem().public(), &vault).unwrap();
        let bytes = bincode::serialize(&share).unwrap();
        let back: SealedShare = bincode::deserialize(&bytes).unwrap();
        assert_eq!(back, share);
        assert_eq!(back.open(&bob.kem(), &vault).unwrap().sealed_at, 7);

        // In JSON (an HTTP body) it is one base64url string.
        let json = serde_json::to_string(&share).unwrap();
        assert_eq!(json, format!("\"{share}\""));
        let back: SealedShare = serde_json::from_str(&json).unwrap();
        assert_eq!(back, share);
        assert!("not base64 !!".parse::<SealedShare>().is_err());
    }
}
