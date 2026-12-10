//! Resolving a `did:web` to the keys a vault share is sealed to.
//!
//! A member is an identity key, the key agreement key that identity
//! signed, and where to deliver to it. Only a document can supply
//! those, so only a `did:web` resolves to members. A device named by a
//! bare `did:key` is shared with through the peer record made when the
//! two paired, which is where its key agreement key was fetched and
//! checked.

use zim_crypto::{KemPublicKey, PublicKey};

use super::{DidResolver, ResolveError};
use crate::reach::KeyReach;
use crate::web_did::WebDid;

/// One key a share is sealed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMember {
    /// The key's Ed25519 identity.
    pub sign_id: PublicKey,
    /// Its X-Wing key, signed by `sign_id`.
    pub kem_pk: KemPublicKey,
    /// Where to deliver to it: dialed, or through a hub.
    pub reach: KeyReach,
}

/// The keys behind a `did:web`, as its document lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMembers {
    pub members: Vec<ResolvedMember>,
}

impl ResolvedMembers {
    /// The account's one key reached through a relay: the key that is
    /// pinned and never rotates. A host's own DID has none.
    pub fn relay_key(&self) -> Option<PublicKey> {
        self.members
            .iter()
            .find(|member| member.reach.relay().is_some())
            .map(|member| member.sign_id)
    }

    /// Check this resolution of `did` against the relay key pinned
    /// when the account was first resolved. A different one is
    /// [`ResolveError::WebKeyChanged`]: nothing from this resolution
    /// may be stored or sealed to.
    pub fn check_pinned(
        &self,
        did: &WebDid,
        pinned: Option<PublicKey>,
    ) -> Result<(), ResolveError> {
        match pinned {
            Some(pinned) if self.relay_key() != Some(pinned) => {
                Err(ResolveError::WebKeyChanged(did.to_string()))
            }
            _ => Ok(()),
        }
    }
}

/// Resolve a `did:web` to every key it lists.
///
/// Every key comes with the key agreement key it signed and its reach:
/// a [`DidDocument`](crate::DidDocument) that lists one without either
/// does not parse, and an account document without exactly one relayed
/// key does not either, so the resolver fails with
/// [`ResolveError::InvalidDocument`] before this is reached. Sharing to
/// some of an account's keys and silently skipping the rest is never
/// what was asked for.
pub async fn resolve_members<R: DidResolver + ?Sized>(
    did: &WebDid,
    resolver: &R,
) -> Result<ResolvedMembers, ResolveError> {
    let doc = resolver.resolve(did.as_did()).await?;
    let members = doc
        .keys()
        .iter()
        .map(|key| ResolvedMember {
            sign_id: key.sign_id(),
            kem_pk: key.kem_pk().clone(),
            reach: key.reach(),
        })
        .collect();
    Ok(ResolvedMembers { members })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use zim_crypto::PrivateKey;

    use super::*;
    use crate::document::DidDocument;
    use crate::resolver::StaticResolver;

    const BOB: &str = "did:web:hub.example.com:u:bob";

    fn bob() -> WebDid {
        WebDid::parse(BOB).unwrap()
    }

    fn member(key: &PrivateKey, reach: KeyReach) -> ResolvedMember {
        ResolvedMember {
            sign_id: key.public(),
            kem_pk: key.kem().public(),
            reach,
        }
    }

    #[tokio::test]
    async fn alice_shares_to_bobs_account_and_gets_each_key_with_its_reach() {
        // Bob's account lists his laptop, dialed, and his browser key,
        // reached through the hub, each with the key agreement key it
        // signed.
        let hub = PrivateKey::generate().public();
        let relay = KeyReach::Relay { peer: hub };
        let laptop = PrivateKey::generate();
        let browser = PrivateKey::generate();
        let mut docs = HashMap::new();
        docs.insert(
            BOB.to_string(),
            DidDocument::new(
                bob().into(),
                [
                    (laptop.public(), laptop.signed_kem_key(), KeyReach::Peer),
                    (browser.public(), browser.signed_kem_key(), relay),
                ],
            )
            .unwrap(),
        );
        let resolver = StaticResolver::new(docs);

        // Alice resolves the account to share a vault with it.
        let resolved = resolve_members(&bob(), &resolver).await.unwrap();

        // Both keys are members, each sealed to its own key, and each
        // says where to deliver.
        assert_eq!(
            resolved.members,
            vec![member(&laptop, KeyReach::Peer), member(&browser, relay)]
        );
        // The browser key is the one Alice pins.
        assert_eq!(resolved.relay_key(), Some(browser.public()));
    }

    #[test]
    fn a_resolution_with_a_different_relay_key_than_the_pinned_one_is_refused() {
        let hub = PrivateKey::generate().public();
        let relay = KeyReach::Relay { peer: hub };
        let browser = PrivateKey::generate();
        let laptop = PrivateKey::generate();
        let mallory = PrivateKey::generate();
        let pinned = Some(browser.public());

        // Bob adds a laptop: dialed keys come and go, the relay key stays.
        let grown = ResolvedMembers {
            members: vec![member(&browser, relay), member(&laptop, KeyReach::Peer)],
        };
        assert!(grown.check_pinned(&bob(), pinned).is_ok());

        // Mallory's hub serves her key as Bob's relayed key.
        let swapped = ResolvedMembers {
            members: vec![member(&mallory, relay), member(&laptop, KeyReach::Peer)],
        };
        assert!(matches!(
            swapped.check_pinned(&bob(), pinned),
            Err(ResolveError::WebKeyChanged(_))
        ));

        // Nothing pinned yet: the first resolution is what pins.
        assert!(swapped.check_pinned(&bob(), None).is_ok());
    }
}
