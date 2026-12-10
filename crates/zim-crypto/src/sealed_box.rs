//! Sealing a short message to a holder's X-Wing key, post-quantum.
//!
//! The same construction as a [`SealedShare`](crate::SealedShare), for
//! an arbitrary payload: an invite dropped in an account's inbox.
//!
//! ```text
//! (kem_ct, ss) = X-Wing.Encap(recipient_kem_pk)
//! key          = HKDF-SHA256(ikm = ss, info = "zim/sealed-box/v1" || context)
//! body         = ChaCha20-Poly1305(key, nonce = 0, aad = tag, plaintext)
//! sealed       = tag (1) || kem_ct (1120) || body
//! ```
//!
//! Unaddressed and unauthenticated: it names neither recipient nor
//! sender, and anyone who has the recipient's public key can make one.
//! A box that opens proves nothing about who sealed it. The zero nonce
//! is safe because `key` comes from a fresh encapsulation every time.

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, KeyInit, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;

use crate::kem::{KemError, KemPublicKey, KemSecretKey, KEM_CIPHERTEXT_SIZE};

/// Algorithm tag: X-Wing + HKDF-SHA256 + ChaCha20-Poly1305.
const ALG_XWING_CHACHA20POLY1305: u8 = 0x01;
/// HKDF `info` prefix for the box key. Part of the format.
const BOX_KEY_LABEL: &[u8] = b"zim/sealed-box/v1";

#[derive(thiserror::Error, Debug)]
pub enum SealedBoxError {
    /// The box did not open with this key and context: it is for
    /// someone else, or it was tampered with. Indistinguishable by
    /// design.
    #[error("box is not sealed to this recipient")]
    NotForRecipient,
    #[error("box is malformed")]
    Malformed,
    #[error("kem error: {0}")]
    Kem(#[from] KemError),
}

/// Seal `plaintext` to the holder of `recipient`. `context` separates
/// one use of a box from another: a box lifted into a different context
/// does not open.
pub fn seal(
    recipient: &KemPublicKey,
    context: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, SealedBoxError> {
    let (kem_ciphertext, shared_secret) = recipient.encapsulate()?;
    let body = cipher(&shared_secret, context)
        .encrypt(
            &Nonce::default(),
            Payload {
                msg: plaintext,
                aad: &[ALG_XWING_CHACHA20POLY1305],
            },
        )
        .map_err(|_| SealedBoxError::Malformed)?;
    let mut sealed = Vec::with_capacity(1 + KEM_CIPHERTEXT_SIZE + body.len());
    sealed.push(ALG_XWING_CHACHA20POLY1305);
    sealed.extend_from_slice(&kem_ciphertext);
    sealed.extend_from_slice(&body);
    Ok(sealed)
}

/// Open a box as `recipient`.
pub fn open(
    recipient: &KemSecretKey,
    context: &[u8],
    sealed: &[u8],
) -> Result<Vec<u8>, SealedBoxError> {
    let (&tag, rest) = sealed.split_first().ok_or(SealedBoxError::Malformed)?;
    if tag != ALG_XWING_CHACHA20POLY1305 || rest.len() <= KEM_CIPHERTEXT_SIZE {
        return Err(SealedBoxError::Malformed);
    }
    let (kem_ciphertext, body) = rest.split_at(KEM_CIPHERTEXT_SIZE);
    let shared_secret = recipient.decapsulate(kem_ciphertext)?;
    cipher(&shared_secret, context)
        .decrypt(
            &Nonce::default(),
            Payload {
                msg: body,
                aad: &[tag],
            },
        )
        .map_err(|_| SealedBoxError::NotForRecipient)
}

fn cipher(shared_secret: &[u8], context: &[u8]) -> ChaCha20Poly1305 {
    let mut key = Key::default();
    Hkdf::<Sha256>::new(None, shared_secret)
        .expand_multi_info(&[BOX_KEY_LABEL, context], &mut key)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    ChaCha20Poly1305::new(&key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PrivateKey;

    #[test]
    fn alice_seals_an_invite_only_bob_can_open() {
        let bob = PrivateKey::generate();
        let mallory = PrivateKey::generate();

        // Alice knows Bob's key agreement key and seals a note to it.
        let sealed = seal(&bob.kem().public(), b"invite", b"come look at this vault").unwrap();

        // Bob opens it.
        assert_eq!(
            open(&bob.kem(), b"invite", &sealed).unwrap(),
            b"come look at this vault"
        );
        // Mallory, holding the same bytes, cannot.
        assert!(matches!(
            open(&mallory.kem(), b"invite", &sealed),
            Err(SealedBoxError::NotForRecipient)
        ));
    }

    #[test]
    fn a_box_does_not_open_in_another_context_or_after_tampering() {
        let bob = PrivateKey::generate();
        let sealed = seal(&bob.kem().public(), b"invite", b"hello").unwrap();

        assert!(matches!(
            open(&bob.kem(), b"something else", &sealed),
            Err(SealedBoxError::NotForRecipient)
        ));

        let mut flipped = sealed.clone();
        *flipped.last_mut().unwrap() ^= 1;
        assert!(matches!(
            open(&bob.kem(), b"invite", &flipped),
            Err(SealedBoxError::NotForRecipient)
        ));

        assert!(matches!(
            open(&bob.kem(), b"invite", &[]),
            Err(SealedBoxError::Malformed)
        ));
    }

    #[test]
    fn two_boxes_of_the_same_message_differ() {
        let bob = PrivateKey::generate();
        let a = seal(&bob.kem().public(), b"invite", b"hello").unwrap();
        let b = seal(&bob.kem().public(), b"invite", b"hello").unwrap();
        assert_ne!(a, b);
    }
}
