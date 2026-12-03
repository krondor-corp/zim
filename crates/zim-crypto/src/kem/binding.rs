//! Binding a [`KemPublicKey`] to the Ed25519 identity that owns it.
//!
//! A KEM public key cannot be derived from an Ed25519 public key, so it
//! has to be *distributed* — through the hub, a DID document, a peer
//! reply or a pasted contact string. Wherever it travels it goes as a
//! [`SignedKemKey`]: the key plus the owner's Ed25519 signature over
//! `"zim/kem-binding/v1" || kem_pk`. Whoever receives one checks it
//! against the identity they meant to share with before sealing
//! anything to it.
//!
//! **This binding is classical.** An adversary who can forge Ed25519
//! signatures could substitute their own KEM key — but only as an
//! *active* attack at the moment someone shares, not by recording
//! traffic now and decrypting later. That is the accepted trade until
//! identities themselves are post-quantum.

use std::fmt;
use std::str::FromStr;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use ed25519_dalek::Signature;
use serde::{Deserialize, Serialize};
use serde_with::DeserializeAs as _;

use super::{KemError, KemPublicKey, KEM_PUBLIC_KEY_SIZE};
use crate::keys::{PrivateKey, PublicKey};

/// Domain separation for the binding signature.
const KEM_BINDING_LABEL: &[u8] = b"zim/kem-binding/v1";
const SIGNATURE_SIZE: usize = 64;
/// `kem_pk (1216) || signature (64)`.
const SIGNED_KEM_KEY_SIZE: usize = KEM_PUBLIC_KEY_SIZE + SIGNATURE_SIZE;

/// A [`KemPublicKey`] and its owner's signature over it. Not yet
/// trusted: call [`verify`](Self::verify) with the expected owner.
#[derive(Clone, PartialEq, Eq)]
pub struct SignedKemKey {
    kem_pk: KemPublicKey,
    signature: Signature,
}

fn binding_message(kem_pk: &KemPublicKey) -> Vec<u8> {
    let mut message = Vec::with_capacity(KEM_BINDING_LABEL.len() + KEM_PUBLIC_KEY_SIZE);
    message.extend_from_slice(KEM_BINDING_LABEL);
    message.extend_from_slice(&kem_pk.to_bytes());
    message
}

impl PrivateKey {
    /// This holder's KEM public key, signed by its identity key — the
    /// form in which it is published.
    pub fn signed_kem_key(&self) -> SignedKemKey {
        let kem_pk = self.kem().public();
        let signature = self.sign(&binding_message(&kem_pk));
        SignedKemKey { kem_pk, signature }
    }
}

impl SignedKemKey {
    /// The KEM key, if `owner` really signed it.
    pub fn verify(&self, owner: &PublicKey) -> Result<&KemPublicKey, KemError> {
        owner
            .verify(&binding_message(&self.kem_pk), &self.signature)
            .map_err(|_| KemError::BadBinding)?;
        Ok(&self.kem_pk)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(SIGNED_KEM_KEY_SIZE);
        bytes.extend_from_slice(&self.kem_pk.to_bytes());
        bytes.extend_from_slice(&self.signature.to_bytes());
        bytes
    }
}

impl TryFrom<&[u8]> for SignedKemKey {
    type Error = KemError;
    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        if bytes.len() != SIGNED_KEM_KEY_SIZE {
            return Err(KemError::InvalidPublicKey);
        }
        let (kem_pk, signature) = bytes.split_at(KEM_PUBLIC_KEY_SIZE);
        Ok(Self {
            kem_pk: KemPublicKey::try_from(kem_pk)?,
            signature: Signature::from_slice(signature).map_err(|_| KemError::BadBinding)?,
        })
    }
}

/// Text form: unpadded base64url of [`SignedKemKey::to_bytes`]. What
/// JSON bodies, DID documents, database columns and pasted contact
/// strings carry.
impl fmt::Display for SignedKemKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&URL_SAFE_NO_PAD.encode(self.to_bytes()))
    }
}

impl FromStr for SignedKemKey {
    type Err = KemError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = URL_SAFE_NO_PAD
            .decode(s.trim())
            .map_err(|_| KemError::InvalidPublicKey)?;
        Self::try_from(bytes.as_slice())
    }
}

impl fmt::Debug for SignedKemKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SignedKemKey({:?})", self.kem_pk)
    }
}

/// Text in human-readable formats (JSON), raw bytes in binary ones
/// (the iroh wire).
impl Serialize for SignedKemKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            serializer.collect_str(self)
        } else {
            serializer.serialize_bytes(&self.to_bytes())
        }
    }
}

impl<'de> Deserialize<'de> for SignedKemKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if deserializer.is_human_readable() {
            String::deserialize(deserializer)?
                .parse()
                .map_err(serde::de::Error::custom)
        } else {
            let bytes: Vec<u8> = serde_with::Bytes::deserialize_as(deserializer)?;
            Self::try_from(bytes.as_slice()).map_err(serde::de::Error::custom)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alice_checks_bobs_published_kem_key_before_sealing_to_it() {
        // Bob publishes his KEM key, signed by his identity.
        let bob = PrivateKey::generate();
        let published = bob.signed_kem_key();

        // Alice knows Bob by his Ed25519 identity and verifies against it.
        let kem_pk = published.verify(&bob.public()).unwrap();
        assert_eq!(*kem_pk, bob.kem().public());
    }

    #[test]
    fn mallory_cannot_pass_her_kem_key_off_as_bobs() {
        let bob = PrivateKey::generate();
        let mallory = PrivateKey::generate();

        // Mallory serves her own (validly self-signed) key in Bob's place.
        let substituted = mallory.signed_kem_key();
        assert!(matches!(
            substituted.verify(&bob.public()),
            Err(KemError::BadBinding)
        ));

        // Or keeps Bob's signature but swaps in her KEM key.
        let mut spliced = bob.signed_kem_key().to_bytes();
        spliced[..KEM_PUBLIC_KEY_SIZE].copy_from_slice(&mallory.kem().public().to_bytes());
        let spliced = SignedKemKey::try_from(spliced.as_slice()).unwrap();
        assert!(matches!(
            spliced.verify(&bob.public()),
            Err(KemError::BadBinding)
        ));
    }

    #[test]
    fn bobs_signed_kem_key_survives_json_the_wire_and_a_paste() {
        let bob = PrivateKey::generate();
        let key = bob.signed_kem_key();

        // A pasted contact string / database column.
        let text = key.to_string();
        assert_eq!(text.parse::<SignedKemKey>().unwrap(), key);
        assert_eq!(format!("  {text}\n").parse::<SignedKemKey>().unwrap(), key);

        // JSON carries the same text; binary formats carry raw bytes.
        let json = serde_json::to_string(&key).unwrap();
        assert_eq!(json, format!("\"{text}\""));
        assert_eq!(serde_json::from_str::<SignedKemKey>(&json).unwrap(), key);
        let bin = bincode::serialize(&key).unwrap();
        assert_eq!(bincode::deserialize::<SignedKemKey>(&bin).unwrap(), key);

        // Still Bob's after every hop.
        assert!(key.verify(&bob.public()).is_ok());
    }

    #[test]
    fn a_truncated_signed_kem_key_is_refused() {
        let key = PrivateKey::generate().signed_kem_key().to_bytes();
        assert!(SignedKemKey::try_from(&key[..key.len() - 1]).is_err());
        assert!("not base64 at all!".parse::<SignedKemKey>().is_err());
    }
}
