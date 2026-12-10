//! Per-user access predicates.
//!
//! The hub serves one shared peer's blob store + log. It cannot tell
//! whose a vault is: membership is in the encrypted roster. Vault
//! ciphertext is therefore served to any signed-in user who names the
//! vault or blob by its hash — the hash is the capability, and what it
//! unlocks is ciphertext. What the hub *can* scope per user is what it
//! stores per user:
//!
//! - [`can_access_escrow_did`] — owner iff the DID fragment's
//!   `u:<user_uuid>` segment matches the requesting user.
//!
//! No admin bypass: admins manage accounts (approve, promote), not
//! other users' data.

use crate::database::models::User;

/// True iff the DID fragment belongs to the user.
///
/// Convention: every browser-side DID the hub hosts has the shape
/// `did:web:<hub_host>:u:<user_uuid>#<device_label>`. The middle
/// `u:<user_uuid>` segment is the authorization marker.
pub fn can_access_escrow_did(user: &User, did_fragment: &str) -> bool {
    did_belongs_to(user.id(), did_fragment)
}

fn did_belongs_to(user_id: uuid::Uuid, did_fragment: &str) -> bool {
    extract_user_segment(did_fragment) == Some(user_id.to_string().as_str())
}

/// Pull the `u:<value>` segment out of `did:web:host:u:<value>#frag`.
fn extract_user_segment(did: &str) -> Option<&str> {
    let base = did.split('#').next()?;
    let parts: Vec<&str> = base.split(':').collect();
    if parts.len() < 5 {
        return None;
    }
    if parts[0] != "did" || parts[1] != "web" || parts[3] != "u" {
        return None;
    }
    Some(parts[4])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_user_segment_with_fragment() {
        assert_eq!(
            extract_user_segment(
                "did:web:hub.example.com:u:11111111-1111-4111-a111-111111111111#laptop"
            ),
            Some("11111111-1111-4111-a111-111111111111")
        );
    }

    #[test]
    fn rejects_did_key() {
        assert!(
            extract_user_segment("did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK")
                .is_none()
        );
    }

    #[test]
    fn alice_reaches_only_her_own_escrow() {
        let alice = uuid::Uuid::parse_str("11111111-1111-4111-a111-111111111111").unwrap();
        let bob = uuid::Uuid::parse_str("22222222-2222-4222-a222-222222222222").unwrap();
        let alices_key = "did:web:hub.example.com:u:11111111-1111-4111-a111-111111111111#web";
        assert!(did_belongs_to(alice, alices_key));
        // Bob — admin or not; there is no bypass — can't reach it.
        assert!(!did_belongs_to(bob, alices_key));
    }

    #[test]
    fn rejects_malformed_did_web() {
        assert!(extract_user_segment("did:web:hub.example.com#nope").is_none());
        assert!(extract_user_segment("did:web:hub:other:value").is_none());
    }
}
