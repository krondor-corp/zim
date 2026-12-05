//! Resolving a [`Did`] to the roster members a vault share is sealed to.
//!
//! A member is an identity key *and* the key agreement key that
//! identity signed. Only a document can supply the second, so only a
//! `did:web` resolves to members. A daemon named by a bare `did:key` is
//! shared with through the contact made when the two peers paired,
//! which is where its key agreement key was fetched and checked.

use zim_crypto::{KemPublicKey, PublicKey};

use super::{host_did, pick_pubkey, DidResolver, ResolveError};
use crate::did::{Did, DidMethod};

/// One device a share is sealed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMember {
    /// The device's Ed25519 identity.
    pub sign_id: PublicKey,
    /// Its X-Wing key, signed by `sign_id`.
    pub kem_pk: KemPublicKey,
}

/// The devices behind an account, and the hub that hosts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMembers {
    pub members: Vec<ResolvedMember>,
    /// The peer key of the hub hosting the account. It holds the
    /// account's vaults without being a member of them.
    pub host: PublicKey,
}

/// Resolve an account `did:web` to every device it lists.
///
/// Every listed device must come with a key agreement entry that the
/// device itself signed. One without it, or with an entry that does
/// not verify, fails the whole resolution with
/// [`ResolveError::InvalidDocument`]: sharing to some of an account's
/// devices and silently skipping the rest is never what was asked for.
///
/// A `did:key` is refused with [`ResolveError::NoKeyAgreement`].
pub async fn resolve_members<R: DidResolver + ?Sized>(
    did: &Did,
    resolver: &R,
) -> Result<ResolvedMembers, ResolveError> {
    match did.method() {
        DidMethod::Key => Err(ResolveError::NoKeyAgreement(did.to_string())),
        DidMethod::Web => {
            let doc = resolver.resolve(did).await?;
            let mut members = Vec::with_capacity(doc.verification_method.len());
            for method in &doc.verification_method {
                let sign_id = method.pubkey().map_err(|_| {
                    ResolveError::InvalidDocument(format!(
                        "undecodable verification method {} in {did}",
                        method.id
                    ))
                })?;
                let kem_pk = doc.kem_key_for(&sign_id).ok_or_else(|| {
                    ResolveError::InvalidDocument(format!(
                        "{did} lists device {} without a key agreement key it signed",
                        method.id
                    ))
                })?;
                members.push(ResolvedMember { sign_id, kem_pk });
            }
            if members.is_empty() {
                return Err(ResolveError::InvalidDocument(format!(
                    "no verification method in {did}"
                )));
            }
            let host_doc = resolver.resolve(&host_did(did)?).await?;
            let host = pick_pubkey(&host_doc)?;
            Ok(ResolvedMembers { members, host })
        }
        DidMethod::Other(m) => Err(ResolveError::UnsupportedMethod(m.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use zim_crypto::PrivateKey;

    use super::*;
    use crate::did_key::did_key_encode;
    use crate::document::{DidDocument, KeyAgreement, VerificationMethod};
    use crate::resolver::StaticResolver;

    const HUB: &str = "did:web:hub.example.com";
    const BOB: &str = "did:web:hub.example.com:u:bob";

    fn method(key: &PrivateKey, index: usize) -> VerificationMethod {
        VerificationMethod {
            id: format!("{BOB}#key-{index}"),
            public_key_multibase: did_key_encode(&key.public()),
        }
    }

    fn agreement(signer: &PrivateKey, index: usize) -> KeyAgreement {
        KeyAgreement {
            id: format!("{BOB}#kem-{index}"),
            signed_kem_key: signer.signed_kem_key(),
        }
    }

    /// A hub hosting Bob's account, whose document is `bobs`.
    fn hub_serving(hub: &PrivateKey, bobs: DidDocument) -> StaticResolver {
        let mut docs = HashMap::new();
        docs.insert(
            HUB.to_string(),
            DidDocument {
                id: HUB.into(),
                verification_method: vec![VerificationMethod {
                    id: format!("{HUB}#key-0"),
                    public_key_multibase: did_key_encode(&hub.public()),
                }],
                key_agreement: vec![],
            },
        );
        docs.insert(BOB.to_string(), bobs);
        StaticResolver::new(docs)
    }

    #[tokio::test]
    async fn alice_shares_to_bobs_account_and_gets_each_device_with_its_own_key() {
        // Bob's account lists his laptop and his browser, each with the
        // key agreement key that device signed.
        let hub = PrivateKey::generate();
        let laptop = PrivateKey::generate();
        let browser = PrivateKey::generate();
        let resolver = hub_serving(
            &hub,
            DidDocument {
                id: BOB.into(),
                verification_method: vec![method(&laptop, 0), method(&browser, 1)],
                key_agreement: vec![agreement(&laptop, 0), agreement(&browser, 1)],
            },
        );

        // Alice resolves the account to share a vault with it.
        let resolved = resolve_members(&Did::parse(BOB).unwrap(), &resolver)
            .await
            .unwrap();

        // Both devices are members, each sealed to its own key, and the
        // hub is named as the account's host.
        assert_eq!(
            resolved.members,
            vec![
                ResolvedMember {
                    sign_id: laptop.public(),
                    kem_pk: laptop.kem().public(),
                },
                ResolvedMember {
                    sign_id: browser.public(),
                    kem_pk: browser.kem().public(),
                },
            ]
        );
        assert_eq!(resolved.host, hub.public());
    }

    #[tokio::test]
    async fn a_device_listed_without_a_key_agreement_key_fails_the_whole_share() {
        // Bob's document lists two devices but only the laptop's key
        // agreement key.
        let hub = PrivateKey::generate();
        let laptop = PrivateKey::generate();
        let browser = PrivateKey::generate();
        let resolver = hub_serving(
            &hub,
            DidDocument {
                id: BOB.into(),
                verification_method: vec![method(&laptop, 0), method(&browser, 1)],
                key_agreement: vec![agreement(&laptop, 0)],
            },
        );

        // Alice does not get a share to the laptop alone.
        let refused = resolve_members(&Did::parse(BOB).unwrap(), &resolver).await;
        assert!(matches!(refused, Err(ResolveError::InvalidDocument(_))));
    }

    #[tokio::test]
    async fn mallorys_hub_cannot_slip_its_own_key_in_for_bobs_browser() {
        // Mallory runs the hub. She lists Bob's browser, but the key
        // agreement entry beside it is one she signed herself.
        let mallory = PrivateKey::generate();
        let browser = PrivateKey::generate();
        let resolver = hub_serving(
            &mallory,
            DidDocument {
                id: BOB.into(),
                verification_method: vec![method(&browser, 0)],
                key_agreement: vec![agreement(&mallory, 0)],
            },
        );

        // The entry is not signed by the browser, so nothing is sealed.
        let refused = resolve_members(&Did::parse(BOB).unwrap(), &resolver).await;
        assert!(matches!(refused, Err(ResolveError::InvalidDocument(_))));
    }

    #[tokio::test]
    async fn a_bare_did_key_is_not_a_share_target() {
        // Carol hands Alice only her did:key. It names an identity and
        // no key agreement key, so there is nothing to seal to.
        let carol = Did::from_key(&PrivateKey::generate().public());
        let refused = resolve_members(&carol, &StaticResolver::default()).await;
        assert!(matches!(refused, Err(ResolveError::NoKeyAgreement(_))));
    }
}
