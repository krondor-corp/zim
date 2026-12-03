//! Cryptographic primitives for Zim.
//!
//! - **Identity**: Ed25519 keypairs (`PrivateKey`/`PublicKey`).
//! - **Content encryption**: ChaCha20-Poly1305 with per-item `Secret` keys.
//! - **Key sharing (post-quantum)**: X-Wing (X25519 + ML-KEM-768) keys derived
//!   from the same seed as the identity ([`PrivateKey::kem`]); the vault root
//!   ratchet is sealed to them as unaddressed [`SealedShare`]s.
//! - **Vouched-for values**: [`Signed<T>`], a value plus its owner's Ed25519
//!   signature under a per-type label — how a KEM public key travels.
//! - **Roster encryption**: an AEAD key derived from the root ratchet
//!   ([`EntryRatchet::roster_key`]).
//!
//! The classical X25519 + AES-KW [`RatchetShare`] is still what manifests
//! carry; it is deleted when the manifest switches to [`SealedShare`].

mod jwt;
mod kem;
mod keys;
mod ratchet;
mod ratchet_share;
mod sealed_share;
mod secret;
mod signed;

pub use ed25519_dalek::Signature;
pub use jwt::{JwtClaims, JwtError};
pub use kem::{
    KemError, KemPublicKey, KemSecretKey, SignedKemKey, KEM_CIPHERTEXT_SIZE, KEM_PUBLIC_KEY_SIZE,
    KEM_SHARED_SECRET_SIZE,
};
pub use keys::{PrivateKey, PublicKey, SharingPrivateKey, SharingPublicKey};
pub use ratchet::{EntryId, EntryRatchet};
pub use ratchet_share::{RatchetShare, RatchetShareError};
pub use sealed_share::{RootGrant, SealedShare, SealedShareError, VaultNonce};
pub use secret::{Secret, SecretError, BLAKE3_HASH_SIZE};
pub use signed::{Signable, Signed, SignedError};
