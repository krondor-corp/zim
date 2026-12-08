//! Resolving a [`Did`] to the roster members a vault share is sealed to.
//!
//! A member is an identity key *and* the key agreement key that
//! identity signed. Only a document can supply the second, so only a
//! `did:web` resolves to members. A daemon named by a bare `did:key` is
//! shared with through the contact made when the two peers paired,
//! which is where its key agreement key was fetched and checked.

use zim_crypto::{KemPublicKey, PublicKey};

use super::{host_did, DidResolver, ResolveError};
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
/// Every device comes with the key agreement key it signed: a
/// [`DidDocument`](crate::DidDocument) that lists one without it does
/// not parse, so the resolver fails with
/// [`ResolveError::InvalidDocument`] before this is reached. Sharing to
/// some of an account's devices and silently skipping the rest is never
/// what was asked for.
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
            let members = doc
                .keys()
                .iter()
                .map(|key| ResolvedMember {
                    sign_id: key.sign_id(),
                    kem_pk: key.kem_pk().clone(),
                })
                .collect();
            let host_doc = resolver.resolve(&host_did(did)?).await?;
            let host = host_doc.first_key().sign_id();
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
    use crate::document::DidDocument;
    use crate::resolver::StaticResolver;

    const HUB: &str = "did:web:hub.example.com";
    const BOB: &str = "did:web:hub.example.com:u:bob";

    #[tokio::test]
    async fn alice_shares_to_bobs_account_and_gets_each_device_with_its_own_key() {
        // Bob's account lists his laptop and his browser, each with the
        // key agreement key that device signed.
        let hub = PrivateKey::generate();
        let laptop = PrivateKey::generate();
        let browser = PrivateKey::generate();
        let signed = |key: &PrivateKey| (key.public(), key.signed_kem_key());
        let mut docs = HashMap::new();
        docs.insert(
            HUB.to_string(),
            DidDocument::new(Did::parse(HUB).unwrap(), [signed(&hub)]).unwrap(),
        );
        docs.insert(
            BOB.to_string(),
            DidDocument::new(
                Did::parse(BOB).unwrap(),
                [signed(&laptop), signed(&browser)],
            )
            .unwrap(),
        );
        let resolver = StaticResolver::new(docs);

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
    async fn a_bare_did_key_is_not_a_share_target() {
        // Carol hands Alice only her did:key. It names an identity and
        // no key agreement key, so there is nothing to seal to.
        let carol = Did::from_key(&PrivateKey::generate().public());
        let refused = resolve_members(&carol, &StaticResolver::default()).await;
        assert!(matches!(refused, Err(ResolveError::NoKeyAgreement(_))));
    }
}
