//! X-Wing (X25519 + ML-KEM-768) key encapsulation keys.
//!
//! Every holder has ONE 32-byte seed. The Ed25519 identity key *is* that
//! seed (unchanged); the KEM keypair is derived from it with HKDF-SHA256
//! under a versioned label, so nothing new has to be stored or escrowed:
//!
//! ```text
//! seed ──────────────────────────────────────────► Ed25519 signing key
//!   └─ HKDF-SHA256(info = "zim/kem/xwing/v1") ───► X-Wing decapsulation key
//! ```
//!
//! Unlike the old Ed25519→X25519 conversion, the public half is NOT
//! derivable from the Ed25519 public key: a [`KemPublicKey`] has to be
//! distributed (and bound to the identity by an Ed25519 signature).
//!
//! Implementation: RustCrypto `x-wing` (pure Rust, `no_std`, wasm-clean),
//! whose decapsulation key is itself a 32-byte seed expanded with
//! SHAKE-256, so keygen from our derived seed is deterministic.

use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use serde_with::DeserializeAs as _;
use sha2::Sha256;
use x_wing::{Decapsulate, Decapsulator, KeyExport};

use crate::keys::PrivateKey;
use crate::signed::{Signable, Signed};

/// HKDF `info` for deriving the X-Wing seed from a holder seed. Part of
/// the key schedule: changing it changes every holder's KEM keypair.
const KEM_SEED_LABEL: &[u8] = b"zim/kem/xwing/v1";

/// Serialized size of a [`KemPublicKey`]: ML-KEM-768 encapsulation key
/// (1184) || X25519 public key (32).
pub const KEM_PUBLIC_KEY_SIZE: usize = x_wing::ENCAPSULATION_KEY_SIZE;
/// Size of an X-Wing ciphertext: ML-KEM-768 ciphertext (1088) || X25519
/// ephemeral public key (32).
pub const KEM_CIPHERTEXT_SIZE: usize = x_wing::CIPHERTEXT_SIZE;
/// Size of the shared secret an encapsulation yields.
pub const KEM_SHARED_SECRET_SIZE: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum KemError {
    #[error("invalid KEM public key: expected {KEM_PUBLIC_KEY_SIZE} bytes of a valid X-Wing encapsulation key")]
    InvalidPublicKey,
    #[error("invalid KEM ciphertext: expected {KEM_CIPHERTEXT_SIZE} bytes")]
    InvalidCiphertext,
    #[error("system randomness unavailable: {0}")]
    Rng(String),
}

/// A holder's X-Wing decapsulation key. Derived, never stored: get one
/// with [`PrivateKey::kem`].
#[derive(Clone)]
pub struct KemSecretKey(x_wing::DecapsulationKey);

impl PrivateKey {
    /// The X-Wing keypair derived from this holder's seed.
    pub fn kem(&self) -> KemSecretKey {
        let mut seed = [0u8; x_wing::DECAPSULATION_KEY_SIZE];
        Hkdf::<Sha256>::new(None, &self.to_bytes())
            .expand(KEM_SEED_LABEL, &mut seed)
            .expect("32 bytes is a valid HKDF-SHA256 output length");
        KemSecretKey(x_wing::DecapsulationKey::from(seed))
    }

    /// This holder's KEM public key, signed by its identity key — the
    /// form in which it is published.
    pub fn signed_kem_key(&self) -> Signed<KemPublicKey> {
        Signed::sign(self.kem().public(), self)
    }
}

impl KemSecretKey {
    pub fn public(&self) -> KemPublicKey {
        KemPublicKey(Box::new(self.0.encapsulation_key().clone()))
    }

    /// Recover the shared secret from `ciphertext`.
    ///
    /// X-Wing never *fails* on a well-sized ciphertext: one meant for
    /// someone else (or tampered with) yields an unrelated secret
    /// (ML-KEM implicit rejection). Callers detect that with the AEAD
    /// they key from the result — that is what makes trial decryption
    /// of unaddressed shares work.
    pub fn decapsulate(&self, ciphertext: &[u8]) -> Result<[u8; KEM_SHARED_SECRET_SIZE], KemError> {
        let ciphertext =
            x_wing::Ciphertext::try_from(ciphertext).map_err(|_| KemError::InvalidCiphertext)?;
        Ok(self.0.decapsulate(&ciphertext).into())
    }
}

impl std::fmt::Debug for KemSecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print key material.
        f.write_str("KemSecretKey(..)")
    }
}

/// A holder's X-Wing encapsulation key: what a sharer needs to seal
/// something to them. Always a *validated* key — construction from
/// bytes checks the ML-KEM encoding.
///
/// Boxed: the decoded ML-KEM key is ~1.7 KB, and a `KemPublicKey` rides
/// inside rosters, contact rows and wire replies. As a pointer it does
/// not bloat every enum and struct that carries one.
#[derive(Clone, PartialEq, Eq)]
pub struct KemPublicKey(Box<x_wing::EncapsulationKey>);

impl KemPublicKey {
    /// A fresh shared secret and the ciphertext that carries it to the
    /// holder of the matching [`KemSecretKey`].
    pub fn encapsulate(
        &self,
    ) -> Result<([u8; KEM_CIPHERTEXT_SIZE], [u8; KEM_SHARED_SECRET_SIZE]), KemError> {
        // Randomness comes from the same `getrandom` every other
        // primitive in this crate uses (so the wasm backend is already
        // wired), rather than threading a second RNG stack through the
        // `kem` traits. All 64 bytes are fresh OS randomness, which is
        // exactly what `encapsulate_with_rng` would feed in.
        let mut randomness = [0u8; x_wing::ENCAPSULATION_RANDOMNESS_SIZE];
        getrandom::getrandom(&mut randomness).map_err(|e| KemError::Rng(e.to_string()))?;
        let (ciphertext, shared) = self.0.encapsulate_deterministic(&randomness.into());
        Ok((ciphertext.into(), shared.into()))
    }

    pub fn to_bytes(&self) -> [u8; KEM_PUBLIC_KEY_SIZE] {
        self.0.to_bytes().into()
    }
}

/// A KEM key is published signed by the identity it belongs to
/// (`Signed<KemPublicKey>`): it cannot be derived from that identity,
/// so the signature is what binds the two.
impl Signable for KemPublicKey {
    const LABEL: &'static [u8] = b"zim/kem-binding/v1";

    fn signing_bytes(&self) -> Vec<u8> {
        self.to_bytes().to_vec()
    }
}

impl TryFrom<&[u8]> for KemPublicKey {
    type Error = KemError;
    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        x_wing::EncapsulationKey::try_from(bytes)
            .map(|key| Self(Box::new(key)))
            .map_err(|_| KemError::InvalidPublicKey)
    }
}

impl std::hash::Hash for KemPublicKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.to_bytes().hash(state);
    }
}

impl std::fmt::Debug for KemPublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KemPublicKey({}…)", hex::encode(&self.to_bytes()[..4]))
    }
}

impl Serialize for KemPublicKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.to_bytes())
    }
}

impl<'de> Deserialize<'de> for KemPublicKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let bytes: Vec<u8> = serde_with::Bytes::deserialize_as(deserializer)?;
        Self::try_from(bytes.as_slice()).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alice_derives_the_same_kem_keypair_from_her_seed_on_every_device_start() {
        // Alice's daemon restarts: only the 32-byte seed is on disk.
        let seed = [7u8; 32];
        let first_boot = PrivateKey::from(seed);
        let second_boot = PrivateKey::from(seed);

        // Same seed → same Ed25519 identity AND same X-Wing keypair.
        assert_eq!(first_boot.public(), second_boot.public());
        assert_eq!(first_boot.kem().public(), second_boot.kem().public());

        // The derivation is pinned: this is the on-the-wire key for that
        // seed forever (or until the label's version is bumped).
        assert_eq!(
            hex::encode(blake3::hash(&first_boot.kem().public().to_bytes()).as_bytes()),
            PINNED_KEM_PK_FINGERPRINT,
        );
    }

    /// blake3 of the X-Wing public key derived from seed `[7; 32]`.
    const PINNED_KEM_PK_FINGERPRINT: &str =
        "211f74e00d8e09609368c9023dfe01a7d68602ac741367a221c22c97fe014b53";

    #[test]
    fn alice_and_bob_have_unrelated_kem_keys() {
        let alice = PrivateKey::generate();
        let bob = PrivateKey::generate();
        assert_ne!(alice.kem().public(), bob.kem().public());
    }

    #[test]
    fn bob_recovers_the_secret_alice_encapsulated_and_mallory_gets_noise() {
        let bob = PrivateKey::generate();
        let mallory = PrivateKey::generate();

        // Alice encapsulates to Bob's published KEM key.
        let (ciphertext, alice_secret) = bob.kem().public().encapsulate().unwrap();

        // Bob gets the same secret…
        assert_eq!(bob.kem().decapsulate(&ciphertext).unwrap(), alice_secret);
        // …Mallory gets *a* secret (no error to probe), but not that one.
        assert_ne!(
            mallory.kem().decapsulate(&ciphertext).unwrap(),
            alice_secret
        );
    }

    #[test]
    fn two_encapsulations_to_bob_never_repeat() {
        let bob = PrivateKey::generate().kem().public();
        let (ct_a, ss_a) = bob.encapsulate().unwrap();
        let (ct_b, ss_b) = bob.encapsulate().unwrap();
        assert_ne!(ct_a, ct_b);
        assert_ne!(ss_a, ss_b);
    }

    #[test]
    fn bobs_kem_public_key_survives_the_wire() {
        let bob = PrivateKey::generate().kem().public();

        // Raw bytes (what a signature covers).
        let bytes = bob.to_bytes();
        assert_eq!(bytes.len(), KEM_PUBLIC_KEY_SIZE);
        assert_eq!(KemPublicKey::try_from(&bytes[..]).unwrap(), bob);

        // Serde, binary and JSON.
        let bin = bincode::serialize(&bob).unwrap();
        assert_eq!(bincode::deserialize::<KemPublicKey>(&bin).unwrap(), bob);
        let json = serde_json::to_vec(&bob).unwrap();
        assert_eq!(serde_json::from_slice::<KemPublicKey>(&json).unwrap(), bob);
    }

    #[test]
    fn a_truncated_kem_public_key_or_ciphertext_is_refused() {
        let bob = PrivateKey::generate();
        let bytes = bob.kem().public().to_bytes();
        assert!(matches!(
            KemPublicKey::try_from(&bytes[..KEM_PUBLIC_KEY_SIZE - 1]),
            Err(KemError::InvalidPublicKey)
        ));
        assert!(matches!(
            bob.kem().decapsulate(&[0u8; KEM_CIPHERTEXT_SIZE - 1]),
            Err(KemError::InvalidCiphertext)
        ));
    }
}
