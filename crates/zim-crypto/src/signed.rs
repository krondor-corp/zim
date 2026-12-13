//! A value and the Ed25519 signature of the identity that vouches for
//! it.
//!
//! Some values cannot be derived from an identity and have to be
//! *distributed* — through a hub, a DID document, a peer reply or a
//! pasted string. Wherever one travels it goes as a [`Signed<T>`]: the
//! value plus its owner's signature over `T::LABEL || value bytes`.
//! Whoever receives one calls [`Signed::verify`] with the identity they
//! expect before using the value; there is no other way to read it.
//!
//! The label is per type ([`Signable::LABEL`]), so a signature made
//! over one kind of value never verifies as another.
//!
//! **The signature is classical.** An adversary who can forge Ed25519
//! signatures could substitute their own value — but only as an
//! *active* attack at the moment it is used, not by recording traffic
//! now and decrypting later. That is the accepted trade until
//! identities themselves are post-quantum.

use std::fmt;
use std::str::FromStr;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use ed25519_dalek::Signature;
use serde::{Deserialize, Serialize};
use serde_with::DeserializeAs as _;

use crate::keys::{PrivateKey, PublicKey};

const SIGNATURE_SIZE: usize = Signature::BYTE_SIZE;

/// A value an identity can vouch for.
pub trait Signable {
    /// Domain separation for the signature: what kind of value this is.
    /// Distinct per type, and versioned.
    const LABEL: &'static [u8];

    /// The value's canonical bytes — what is signed (after the label)
    /// and what the wire carries.
    fn signing_bytes(&self) -> Vec<u8>;
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SignedError {
    #[error("not signed by the expected identity")]
    BadSignature,
    #[error("malformed signed value")]
    Malformed,
}

/// A `T` and its owner's signature over it. Not yet trusted: call
/// [`verify`](Self::verify) with the expected owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed<T: Signable> {
    value: T,
    signature: Signature,
}

fn message<T: Signable>(value: &T) -> Vec<u8> {
    let bytes = value.signing_bytes();
    let mut message = Vec::with_capacity(T::LABEL.len() + bytes.len());
    message.extend_from_slice(T::LABEL);
    message.extend_from_slice(&bytes);
    message
}

impl<T: Signable> Signed<T> {
    /// Vouch for `value` as `key`'s identity.
    pub fn sign(value: T, key: &PrivateKey) -> Self {
        let signature = key.sign(&message(&value));
        Self { value, signature }
    }

    /// The value, if `owner` really signed it.
    pub fn verify(&self, owner: &PublicKey) -> Result<&T, SignedError> {
        owner
            .verify(&message(&self.value), &self.signature)
            .map_err(|_| SignedError::BadSignature)?;
        Ok(&self.value)
    }

    /// `value bytes || signature (64)`.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = self.value.signing_bytes();
        bytes.extend_from_slice(&self.signature.to_bytes());
        bytes
    }
}

/// Reads [`Signed::to_bytes`] back: the last 64 bytes are the
/// signature, the rest must decode as a `T`.
impl<T> TryFrom<&[u8]> for Signed<T>
where
    T: Signable + for<'a> TryFrom<&'a [u8]>,
{
    type Error = SignedError;

    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        let value_size = bytes
            .len()
            .checked_sub(SIGNATURE_SIZE)
            .ok_or(SignedError::Malformed)?;
        let (value, signature) = bytes.split_at(value_size);
        Ok(Self {
            value: T::try_from(value).map_err(|_| SignedError::Malformed)?,
            signature: Signature::from_slice(signature).map_err(|_| SignedError::Malformed)?,
        })
    }
}

/// Text form: unpadded base64url of [`Signed::to_bytes`]. What JSON
/// bodies, DID documents and pasted strings carry.
impl<T: Signable> fmt::Display for Signed<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&URL_SAFE_NO_PAD.encode(self.to_bytes()))
    }
}

impl<T> FromStr for Signed<T>
where
    T: Signable + for<'a> TryFrom<&'a [u8]>,
{
    type Err = SignedError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = URL_SAFE_NO_PAD
            .decode(s.trim())
            .map_err(|_| SignedError::Malformed)?;
        Self::try_from(bytes.as_slice())
    }
}

/// Text in human-readable formats (JSON), raw bytes in binary ones
/// (the iroh wire).
impl<T: Signable> Serialize for Signed<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() {
            serializer.collect_str(self)
        } else {
            serializer.serialize_bytes(&self.to_bytes())
        }
    }
}

impl<'de, T> Deserialize<'de> for Signed<T>
where
    T: Signable + for<'a> TryFrom<&'a [u8]>,
{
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
    use crate::kem::{KemPublicKey, KEM_PUBLIC_KEY_SIZE};

    /// A second kind of signed value, with the same bytes as a KEM key
    /// but its own label.
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Lookalike(Vec<u8>);

    impl Signable for Lookalike {
        const LABEL: &'static [u8] = b"zim/test-lookalike/v1";
        fn signing_bytes(&self) -> Vec<u8> {
            self.0.clone()
        }
    }

    impl TryFrom<&[u8]> for Lookalike {
        type Error = &'static str;
        fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
            if bytes.is_empty() {
                return Err("empty");
            }
            Ok(Self(bytes.to_vec()))
        }
    }

    fn signed_kem_key(key: &PrivateKey) -> Signed<KemPublicKey> {
        Signed::sign(key.kem().public(), key)
    }

    #[test]
    fn alice_checks_bobs_published_kem_key_before_sealing_to_it() {
        // Bob publishes his KEM key, signed by his identity.
        let bob = PrivateKey::generate();
        let published = signed_kem_key(&bob);

        // Alice knows Bob by his Ed25519 identity and verifies against it.
        let kem_pk = published.verify(&bob.public()).unwrap();
        assert_eq!(*kem_pk, bob.kem().public());
    }

    #[test]
    fn mallory_cannot_pass_her_kem_key_off_as_bobs() {
        let bob = PrivateKey::generate();
        let mallory = PrivateKey::generate();

        // Mallory serves her own (validly self-signed) key in Bob's place.
        let substituted = signed_kem_key(&mallory);
        assert_eq!(
            substituted.verify(&bob.public()),
            Err(SignedError::BadSignature)
        );

        // Or keeps Bob's signature but swaps in her KEM key.
        let mut spliced = signed_kem_key(&bob).to_bytes();
        spliced[..KEM_PUBLIC_KEY_SIZE].copy_from_slice(&mallory.kem().public().to_bytes());
        let spliced = Signed::<KemPublicKey>::try_from(spliced.as_slice()).unwrap();
        assert_eq!(
            spliced.verify(&bob.public()),
            Err(SignedError::BadSignature)
        );
    }

    #[test]
    fn mallory_cannot_replay_bobs_signature_as_another_kind_of_value() {
        let bob = PrivateKey::generate();

        // Bob signs a lookalike value whose bytes happen to be his KEM key.
        let kem_bytes = bob.kem().public().to_bytes().to_vec();
        let lookalike = Signed::sign(Lookalike(kem_bytes), &bob);
        assert!(lookalike.verify(&bob.public()).is_ok());

        // Mallory relabels it as a signed KEM key: same bytes, Bob's
        // real signature — but made under the other type's label.
        let replayed = Signed::<KemPublicKey>::try_from(lookalike.to_bytes().as_slice()).unwrap();
        assert_eq!(
            replayed.verify(&bob.public()),
            Err(SignedError::BadSignature)
        );

        // And the other way round.
        let kem = signed_kem_key(&bob);
        let replayed = Signed::<Lookalike>::try_from(kem.to_bytes().as_slice()).unwrap();
        assert_eq!(
            replayed.verify(&bob.public()),
            Err(SignedError::BadSignature)
        );
    }

    #[test]
    fn bobs_signed_kem_key_survives_json_the_wire_and_a_paste() {
        let bob = PrivateKey::generate();
        let key = signed_kem_key(&bob);

        // The wire layout: the key, then the 64-byte signature.
        let bytes = key.to_bytes();
        assert_eq!(bytes.len(), KEM_PUBLIC_KEY_SIZE + SIGNATURE_SIZE);
        assert_eq!(bytes[..KEM_PUBLIC_KEY_SIZE], bob.kem().public().to_bytes());

        // A pasted contact string.
        let text = key.to_string();
        assert_eq!(text.parse::<Signed<KemPublicKey>>().unwrap(), key);
        assert_eq!(
            format!("  {text}\n")
                .parse::<Signed<KemPublicKey>>()
                .unwrap(),
            key
        );

        // JSON carries the same text; binary formats carry raw bytes.
        let json = serde_json::to_string(&key).unwrap();
        assert_eq!(json, format!("\"{text}\""));
        assert_eq!(
            serde_json::from_str::<Signed<KemPublicKey>>(&json).unwrap(),
            key
        );
        let bin = bincode::serialize(&key).unwrap();
        assert_eq!(
            bincode::deserialize::<Signed<KemPublicKey>>(&bin).unwrap(),
            key
        );

        // Still Bob's after every hop.
        assert!(key.verify(&bob.public()).is_ok());
    }

    #[test]
    fn a_truncated_signed_kem_key_is_refused() {
        let key = signed_kem_key(&PrivateKey::generate()).to_bytes();
        assert_eq!(
            Signed::<KemPublicKey>::try_from(&key[..key.len() - 1]),
            Err(SignedError::Malformed)
        );
        assert_eq!(
            Signed::<KemPublicKey>::try_from(&key[..10]),
            Err(SignedError::Malformed)
        );
        assert_eq!(
            "not base64 at all!".parse::<Signed<KemPublicKey>>(),
            Err(SignedError::Malformed)
        );
    }
}
