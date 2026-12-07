//! DID document types — the shape returned by a [`DidResolver`].
//!
//! **Deliberately minimal, and NOT a claim of W3C DID Core
//! conformance.** Zim uses a DID document for exactly one thing:
//! *identifier → current key list* — the Ed25519 identity keys
//! (`verificationMethod`) and, for each, the post-quantum key to seal
//! vault shares to (`keyAgreement`). We keep the spec's field names
//! (`verificationMethod`, `publicKeyMultibase`, `keyAgreement`) so the shape stays
//! recognizable, but we neither emit nor honor the spec's semantic
//! surface — no `controller` (delegation), no `type` (suite
//! conformance), no `authentication`/`assertionMethod` (verification
//! relationships), no `@context` (JSON-LD). Those imply security
//! guarantees zim does not ship: the trust model is simply "the host
//! serving the document is trusted for the roster" (see
//! `docs/product/security.md`). Spec-shaped documents from other
//! producers still parse — unknown fields are ignored.
//!
//! [`DidResolver`]: crate::DidResolver

use serde::{Deserialize, Serialize};
use zim_crypto::{KemPublicKey, PublicKey, Signed};

use crate::did_key::did_key_decode;

/// Resolved DID document: the identifier + its current keys. Every
/// other document-level key is ignored on parse and never emitted.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DidDocument {
    /// The document's canonical DID. Should equal the URL the caller
    /// resolved; mismatch is a useful sanity check the resolver can
    /// run.
    pub id: String,

    #[serde(rename = "verificationMethod", default)]
    pub verification_method: Vec<VerificationMethod>,

    /// One X-Wing KEM key per identity key above — what a sharer seals
    /// a vault share to. Each entry is signed by the identity key it
    /// belongs to, so it is only ever used via [`Self::kem_key_for`].
    #[serde(
        rename = "keyAgreement",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub key_agreement: Vec<KeyAgreement>,
}

impl DidDocument {
    /// The KEM key to seal to for the identity key `owner`, if the
    /// document carries one that `owner` signed. An entry whose
    /// signature does not verify is ignored — the host cannot swap in a
    /// KEM key for an identity key it does not hold.
    ///
    /// The signature is Ed25519, i.e. classical: forging it is an
    /// *active* attack at share time, not harvest-now-decrypt-later.
    pub fn kem_key_for(&self, owner: &PublicKey) -> Option<KemPublicKey> {
        self.key_agreement
            .iter()
            .find_map(|ka| ka.signed_kem_key.verify(owner).ok().cloned())
    }
}

/// One KEM key, bound to an identity key by that key's signature.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyAgreement {
    /// e.g. `"did:web:hub.example.com#kem-0"` — a display handle.
    #[serde(default)]
    pub id: String,

    /// The X-Wing public key and its owner's signature over it (see
    /// [`Signed<KemPublicKey>`]); unpadded base64url.
    #[serde(rename = "signedKemKey")]
    pub signed_kem_key: Signed<KemPublicKey>,
}

/// One key. Just a human-addressable name and the key material —
/// no controller/type/relationship semantics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationMethod {
    /// e.g. `"did:web:hub.example.com#key-0"` — a display/reference
    /// handle, nothing more.
    #[serde(default)]
    pub id: String,

    /// Multibase-encoded public key. Format matches the bytes after
    /// `did:key:` (multibase-prefixed multicodec + key bytes), so
    /// [`did_key_decode`] is the bridge — the multicodec prefix already
    /// says "ed25519", which is why there's no `type` field.
    #[serde(rename = "publicKeyMultibase")]
    pub public_key_multibase: String,
}

impl VerificationMethod {
    /// Decode `public_key_multibase` to an ed25519 pubkey. Errors
    /// surface as a human-readable string suitable for logging.
    pub fn pubkey(&self) -> Result<PublicKey, String> {
        did_key_decode(&self.public_key_multibase)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserialize_minimal_document() {
        let body = r#"{
            "id": "did:web:hub.example.com",
            "verificationMethod": [{
                "id": "did:web:hub.example.com#key-0",
                "publicKeyMultibase": "z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"
            }]
        }"#;
        let doc: DidDocument = serde_json::from_str(body).unwrap();
        assert_eq!(doc.id, "did:web:hub.example.com");
        assert_eq!(doc.verification_method.len(), 1);
        assert!(doc.verification_method[0].pubkey().is_ok());
    }

    #[test]
    fn spec_shaped_documents_still_parse_with_extras_ignored() {
        // A W3C-conformant producer's doc: @context, controller, type,
        // authentication all present — and all ignored.
        let body = r##"{
            "@context": ["https://www.w3.org/ns/did/v1"],
            "id": "did:web:x",
            "verificationMethod": [{
                "id": "#a",
                "controller": "did:web:x",
                "type": "Ed25519VerificationKey2020",
                "publicKeyMultibase": "z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"
            }],
            "authentication": ["#a"]
        }"##;
        let doc: DidDocument = serde_json::from_str(body).unwrap();
        assert!(doc.verification_method[0].pubkey().is_ok());
    }

    #[test]
    fn alice_finds_bobs_kem_key_in_his_document_and_ignores_mallorys() {
        use crate::did_key::did_key_encode;
        use zim_crypto::PrivateKey;

        let bob = PrivateKey::generate();
        let mallory = PrivateKey::generate();

        // The host serves Bob's identity key, but Mallory (on the host)
        // lists HER KEM key first, hoping shares get sealed to it.
        let doc = DidDocument {
            id: "did:web:hub.example.com:u:bob".into(),
            verification_method: vec![VerificationMethod {
                id: "#key-0".into(),
                public_key_multibase: did_key_encode(&bob.public()),
            }],
            key_agreement: vec![
                KeyAgreement {
                    id: "#kem-0".into(),
                    signed_kem_key: mallory.signed_kem_key(),
                },
                KeyAgreement {
                    id: "#kem-1".into(),
                    signed_kem_key: bob.signed_kem_key(),
                },
            ],
        };

        // Alice asks for the KEM key of Bob's identity: only the entry
        // Bob signed qualifies.
        assert_eq!(doc.kem_key_for(&bob.public()), Some(bob.kem().public()));

        // The document round-trips through JSON with the spec's name.
        let json = serde_json::to_string(&doc).unwrap();
        assert!(json.contains("\"keyAgreement\""));
        let back: DidDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(back.kem_key_for(&bob.public()), Some(bob.kem().public()));

        // A device with no published KEM key has nothing to seal to.
        let carol = PrivateKey::generate();
        assert_eq!(doc.kem_key_for(&carol.public()), None);
    }

    #[test]
    fn missing_verification_method_defaults_to_empty() {
        let body = r#"{"id":"did:web:x"}"#;
        let doc: DidDocument = serde_json::from_str(body).unwrap();
        assert!(doc.verification_method.is_empty());
    }
}
