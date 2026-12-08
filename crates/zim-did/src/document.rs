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
//! `docs/product/security.md`).
//!
//! **Strict, and zim-only.** A [`DidDocument`] is valid by
//! construction: it lists at least one identity key, and every identity
//! key comes with a KEM key that identity signed. Parsing checks the
//! same thing, so a document that lists a device without a signed KEM
//! key, carries a KEM key no listed device signed, or has any field
//! zim does not define does not deserialize at all. Documents from
//! other producers are not accepted.
//!
//! [`DidResolver`]: crate::DidResolver

use serde::{Deserialize, Serialize};
use zim_crypto::{KemPublicKey, PublicKey, Signed};

use crate::did::Did;
use crate::did_key::{did_key_decode, did_key_encode};
use crate::did_url::DidUrl;

/// Resolved DID document: the identifier + its current keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "wire::Document", into = "wire::Document")]
pub struct DidDocument {
    id: Did,
    keys: Vec<DocumentKey>,
}

/// One device in a document: its identity key and the KEM key that
/// identity signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentKey {
    sign_id: PublicKey,
    kem_pk: KemPublicKey,
    signed_kem_key: Signed<KemPublicKey>,
}

impl DocumentKey {
    /// The device's Ed25519 identity.
    pub fn sign_id(&self) -> PublicKey {
        self.sign_id
    }

    /// Its X-Wing key, already verified against [`Self::sign_id`].
    pub fn kem_pk(&self) -> &KemPublicKey {
        &self.kem_pk
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DocumentError {
    #[error("entry {0} is not named under the document's own DID")]
    ForeignEntry(String),
    #[error("document lists no keys")]
    NoKeys,
    #[error("verification method {0} is not an ed25519 key: {1}")]
    UndecodableKey(String, String),
    #[error("device {0} is listed without a key agreement key it signed")]
    UnsignedKemKey(String),
    #[error("key agreement entry {0} is not signed by any listed device")]
    UnboundKeyAgreement(String),
}

impl DidDocument {
    /// A document for `id` listing `keys`: each identity key with the
    /// KEM key it signed. Fails if there are none, or if a KEM key is
    /// not signed by the identity key beside it.
    ///
    /// The signature is Ed25519, i.e. classical: forging it is an
    /// *active* attack at share time, not harvest-now-decrypt-later.
    pub fn new(
        id: Did,
        keys: impl IntoIterator<Item = (PublicKey, Signed<KemPublicKey>)>,
    ) -> Result<Self, DocumentError> {
        let keys = keys
            .into_iter()
            .map(|(sign_id, signed_kem_key)| {
                let kem_pk = signed_kem_key
                    .verify(&sign_id)
                    .map_err(|_| DocumentError::UnsignedKemKey(sign_id.to_hex()))?
                    .clone();
                Ok(DocumentKey {
                    sign_id,
                    kem_pk,
                    signed_kem_key,
                })
            })
            .collect::<Result<Vec<_>, DocumentError>>()?;
        if keys.is_empty() {
            return Err(DocumentError::NoKeys);
        }
        Ok(Self { id, keys })
    }

    /// The document's canonical DID. Should equal the URL the caller
    /// resolved; mismatch is a useful sanity check the resolver can
    /// run.
    pub fn id(&self) -> &Did {
        &self.id
    }

    /// Every device the document lists. Never empty.
    pub fn keys(&self) -> &[DocumentKey] {
        &self.keys
    }

    /// The first listed device: for a host's own document, the host.
    /// DIDs describe where to find a key — routing decisions belong to
    /// the caller.
    pub fn first_key(&self) -> &DocumentKey {
        &self.keys[0]
    }
}

/// The JSON shape. Only this module sees it: everything else holds a
/// validated [`DidDocument`].
mod wire {
    use super::*;

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Document {
        id: Did,
        #[serde(rename = "verificationMethod")]
        verification_method: Vec<VerificationMethod>,
        /// One entry per identity key above, signed by it.
        #[serde(rename = "keyAgreement")]
        key_agreement: Vec<KeyAgreement>,
    }

    /// One identity key. Just a name and the key material — no
    /// controller/type/relationship semantics.
    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct VerificationMethod {
        /// e.g. `"did:web:hub.example.com#key-0"`: the document's own
        /// DID and a per-entry fragment.
        id: DidUrl,
        /// Multibase-encoded public key: the bytes after `did:key:`.
        /// The multicodec prefix already says "ed25519", which is why
        /// there is no `type` field.
        #[serde(rename = "publicKeyMultibase")]
        public_key_multibase: String,
    }

    /// One KEM key, bound to an identity key by that key's signature.
    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct KeyAgreement {
        /// e.g. `"did:web:hub.example.com#kem-0"`: the document's own
        /// DID and a per-entry fragment.
        id: DidUrl,
        /// The X-Wing public key and its owner's signature over it;
        /// unpadded base64url.
        #[serde(rename = "signedKemKey")]
        signed_kem_key: Signed<KemPublicKey>,
    }

    impl TryFrom<Document> for DidDocument {
        type Error = DocumentError;

        fn try_from(doc: Document) -> Result<Self, Self::Error> {
            // Every entry is named under this document's DID. One named
            // under another was lifted from somewhere else.
            let entry_ids = doc
                .verification_method
                .iter()
                .map(|vm| &vm.id)
                .chain(doc.key_agreement.iter().map(|ka| &ka.id));
            for id in entry_ids {
                if id.did != doc.id {
                    return Err(DocumentError::ForeignEntry(id.to_string()));
                }
            }
            let mut agreements: Vec<Option<KeyAgreement>> =
                doc.key_agreement.into_iter().map(Some).collect();
            let mut keys = Vec::with_capacity(doc.verification_method.len());
            for method in doc.verification_method {
                let sign_id = did_key_decode(&method.public_key_multibase)
                    .map_err(|e| DocumentError::UndecodableKey(method.id.to_string(), e))?;
                // The entry this device signed, wherever it sits in the
                // list. One signed by anyone else does not count.
                let signed_kem_key = agreements
                    .iter_mut()
                    .find(|slot| {
                        slot.as_ref()
                            .is_some_and(|ka| ka.signed_kem_key.verify(&sign_id).is_ok())
                    })
                    .and_then(Option::take)
                    .ok_or_else(|| DocumentError::UnsignedKemKey(method.id.to_string()))?
                    .signed_kem_key;
                keys.push((sign_id, signed_kem_key));
            }
            if let Some(stray) = agreements.into_iter().flatten().next() {
                return Err(DocumentError::UnboundKeyAgreement(stray.id.to_string()));
            }
            DidDocument::new(doc.id, keys)
        }
    }

    impl From<DidDocument> for Document {
        fn from(doc: DidDocument) -> Self {
            // `#key-N` / `#kem-N` are per-entry labels; nothing
            // references them.
            let did = &doc.id;
            let verification_method = doc
                .keys
                .iter()
                .enumerate()
                .map(|(i, key)| VerificationMethod {
                    id: DidUrl::new(did.clone(), format!("key-{i}")),
                    public_key_multibase: did_key_encode(&key.sign_id),
                })
                .collect();
            let key_agreement = doc
                .keys
                .iter()
                .enumerate()
                .map(|(i, key)| KeyAgreement {
                    id: DidUrl::new(did.clone(), format!("kem-{i}")),
                    signed_kem_key: key.signed_kem_key.clone(),
                })
                .collect();
            Document {
                id: doc.id,
                verification_method,
                key_agreement,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zim_crypto::PrivateKey;

    use super::*;

    const BOB: &str = "did:web:hub.example.com:u:bob";

    fn method(key: &PrivateKey, index: usize) -> serde_json::Value {
        json!({
            "id": format!("{BOB}#key-{index}"),
            "publicKeyMultibase": did_key_encode(&key.public()),
        })
    }

    fn agreement(signer: &PrivateKey, index: usize) -> serde_json::Value {
        json!({
            "id": format!("{BOB}#kem-{index}"),
            "signedKemKey": signer.signed_kem_key().to_string(),
        })
    }

    fn bob() -> Did {
        Did::parse(BOB).unwrap()
    }

    fn parse(doc: serde_json::Value) -> Result<DidDocument, String> {
        serde_json::from_value(doc).map_err(|e| e.to_string())
    }

    #[test]
    fn bobs_document_lists_each_device_with_the_kem_key_it_signed() {
        let laptop = PrivateKey::generate();
        let browser = PrivateKey::generate();

        // The hub builds Bob's document from his enrolled devices.
        let doc = DidDocument::new(
            bob(),
            [
                (laptop.public(), laptop.signed_kem_key()),
                (browser.public(), browser.signed_kem_key()),
            ],
        )
        .unwrap();

        // On the wire it keeps the spec's names, one entry per device
        // in each list.
        let wire = serde_json::to_value(&doc).unwrap();
        assert_eq!(
            wire,
            json!({
                "id": BOB,
                "verificationMethod": [method(&laptop, 0), method(&browser, 1)],
                "keyAgreement": [agreement(&laptop, 0), agreement(&browser, 1)],
            })
        );

        // Alice parses it and reads each device's verified KEM key.
        let read = parse(wire).unwrap();
        assert_eq!(read, doc);
        assert_eq!(read.id(), &bob());
        assert_eq!(read.first_key().sign_id(), laptop.public());
        let devices: Vec<_> = read
            .keys()
            .iter()
            .map(|k| (k.sign_id(), k.kem_pk().clone()))
            .collect();
        assert_eq!(
            devices,
            vec![
                (laptop.public(), laptop.kem().public()),
                (browser.public(), browser.kem().public()),
            ]
        );
    }

    #[test]
    fn a_document_that_lists_a_device_without_a_signed_kem_key_is_rejected() {
        let laptop = PrivateKey::generate();
        let browser = PrivateKey::generate();

        // Two devices, but only the laptop's KEM key.
        let one_short = json!({
            "id": BOB,
            "verificationMethod": [method(&laptop, 0), method(&browser, 1)],
            "keyAgreement": [agreement(&laptop, 0)],
        });
        assert!(parse(one_short)
            .unwrap_err()
            .contains("without a key agreement key"));

        // No keyAgreement at all, or an empty one.
        let missing = json!({"id": BOB, "verificationMethod": [method(&laptop, 0)]});
        let empty = json!({
            "id": BOB,
            "verificationMethod": [method(&laptop, 0)],
            "keyAgreement": [],
        });
        assert!(parse(missing).is_err());
        assert!(parse(empty).is_err());

        // And a document with no devices is not a document.
        let nobody = json!({"id": BOB, "verificationMethod": [], "keyAgreement": []});
        assert!(parse(nobody).unwrap_err().contains("no keys"));
        assert!(parse(json!({"id": BOB})).is_err());
    }

    #[test]
    fn mallorys_kem_key_for_bobs_device_is_rejected() {
        let browser = PrivateKey::generate();
        let mallory = PrivateKey::generate();

        // Mallory runs the host. She lists Bob's browser with a KEM key
        // she signed herself, hoping shares get sealed to it.
        let swapped = json!({
            "id": BOB,
            "verificationMethod": [method(&browser, 0)],
            "keyAgreement": [agreement(&mallory, 0)],
        });
        assert!(parse(swapped)
            .unwrap_err()
            .contains("without a key agreement key"));

        // She keeps Bob's real entry and adds hers beside it.
        let extra = json!({
            "id": BOB,
            "verificationMethod": [method(&browser, 0)],
            "keyAgreement": [agreement(&browser, 0), agreement(&mallory, 1)],
        });
        assert!(parse(extra)
            .unwrap_err()
            .contains("not signed by any listed device"));

        // The hub's own code cannot build such a document either.
        let built = DidDocument::new(bob(), [(browser.public(), mallory.signed_kem_key())]);
        assert_eq!(
            built,
            Err(DocumentError::UnsignedKemKey(browser.public().to_hex()))
        );
        assert_eq!(DidDocument::new(bob(), []), Err(DocumentError::NoKeys));
    }

    #[test]
    fn a_document_with_fields_zim_does_not_define_is_rejected() {
        let laptop = PrivateKey::generate();

        // A W3C-shaped producer's extras, at either level.
        let context = json!({
            "@context": ["https://www.w3.org/ns/did/v1"],
            "id": BOB,
            "verificationMethod": [method(&laptop, 0)],
            "keyAgreement": [agreement(&laptop, 0)],
        });
        let mut typed = method(&laptop, 0);
        typed["type"] = json!("Ed25519VerificationKey2020");
        let typed = json!({
            "id": BOB,
            "verificationMethod": [typed],
            "keyAgreement": [agreement(&laptop, 0)],
        });
        assert!(parse(context).is_err());
        assert!(parse(typed).is_err());

        // A verification method that is not an ed25519 key.
        let not_a_key = json!({
            "id": BOB,
            "verificationMethod": [{"id": format!("{BOB}#key-0"), "publicKeyMultibase": "zNope"}],
            "keyAgreement": [agreement(&laptop, 0)],
        });
        assert!(parse(not_a_key).unwrap_err().contains("not an ed25519 key"));
    }

    #[test]
    fn an_entry_named_under_another_did_is_rejected() {
        let laptop = PrivateKey::generate();
        let mallorys = "did:web:hub.example.com:u:mallory";

        // Bob's document, but its key entry is named under Mallory's DID.
        let mut lifted = method(&laptop, 0);
        lifted["id"] = json!(format!("{mallorys}#key-0"));
        let foreign_key = json!({
            "id": BOB,
            "verificationMethod": [lifted],
            "keyAgreement": [agreement(&laptop, 0)],
        });
        assert!(parse(foreign_key)
            .unwrap_err()
            .contains("not named under the document's own DID"));

        // The same for a key agreement entry.
        let mut lifted = agreement(&laptop, 0);
        lifted["id"] = json!(format!("{mallorys}#kem-0"));
        let foreign_kem = json!({
            "id": BOB,
            "verificationMethod": [method(&laptop, 0)],
            "keyAgreement": [lifted],
        });
        assert!(parse(foreign_kem)
            .unwrap_err()
            .contains("not named under the document's own DID"));

        // An entry id with no fragment, or none at all, is not an entry id.
        let mut bare = method(&laptop, 0);
        bare["id"] = json!(BOB);
        let no_fragment = json!({
            "id": BOB,
            "verificationMethod": [bare],
            "keyAgreement": [agreement(&laptop, 0)],
        });
        let mut nameless = method(&laptop, 0);
        nameless.as_object_mut().unwrap().remove("id");
        let no_id = json!({
            "id": BOB,
            "verificationMethod": [nameless],
            "keyAgreement": [agreement(&laptop, 0)],
        });
        assert!(parse(no_fragment).is_err());
        assert!(parse(no_id).is_err());
    }
}
