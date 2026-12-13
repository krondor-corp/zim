//! `GET /api/v0/vaults` — vaults the signed-in user owns (mirrored here).
//!
//! JSON form of the server-rendered workspace index: walk the relay's
//! vaults, keep the ones whose head-manifest shareholders include one of the
//! user's peers, return id + name + which of the user's own keys hold it.
//! The SPA renders the list, and its device-share wizard diffs `devices`
//! against the roster. Admins get no bypass: everyone sees only their own
//! vaults, and only their own keys.

use std::collections::HashSet;

use axum::extract::State;
use axum::Json;
// Shared wire types — mirrored by `zim_api::hub::VaultsRequest`.
use zim_api::hub::{VaultItem, VaultsResponse};
use zim_core::vault::VaultId;
use zim_crypto::PublicKey;

use crate::access::{read_manifest_meta, ManifestMeta};
use crate::database::models::{User, UserPeer};
use crate::database::Database;
use crate::http::auth::RequireOnboardedUser;
use crate::state::AppState;

pub async fn handler(
    State(state): State<AppState>,
    RequireOnboardedUser(user): RequireOnboardedUser,
) -> Json<VaultsResponse> {
    let listings = state.peer.list_vaults().await.unwrap_or_else(|e| {
        tracing::warn!("list_vaults failed: {e}");
        Vec::new()
    });

    let mut heads = Vec::new();
    for v in listings {
        if let Some(meta) = read_manifest_meta(&state, v.id).await {
            heads.push((v.id, meta));
        }
    }
    Json(VaultsResponse {
        vaults: visible_to(&user, heads, &state.db).await,
    })
}

/// The vaults among `heads` that one of `user`'s keys holds, each with
/// those keys. A roster lookup failure shows nothing rather than guess.
async fn visible_to(
    user: &User,
    heads: Vec<(VaultId, ManifestMeta)>,
    db: &Database,
) -> Vec<VaultItem> {
    let own: HashSet<PublicKey> = match UserPeer::list_for_user(user.id(), db).await {
        Ok(peers) => peers.iter().filter_map(|p| p.peer_pubkey()).collect(),
        Err(e) => {
            tracing::warn!("list_for_user failed: {e}");
            return Vec::new();
        }
    };
    heads
        .into_iter()
        .filter_map(|(vault_id, meta)| {
            let devices: Vec<PublicKey> = meta
                .shareholders
                .into_iter()
                .filter(|pk| own.contains(pk))
                .collect();
            (!devices.is_empty()).then_some(VaultItem {
                vault_id,
                name: meta.name,
                devices,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::models::PeerKind;
    use crate::test_fixtures::{enroll_web_key, user};
    use zim_crypto::PrivateKey;

    fn vault(seed: u8) -> VaultId {
        format!("{seed:02x}").repeat(32).parse().unwrap()
    }

    fn head(name: &str, shareholders: &[PublicKey]) -> ManifestMeta {
        ManifestMeta {
            name: name.to_string(),
            shareholders: shareholders.to_vec(),
        }
    }

    #[tokio::test]
    async fn alices_list_shows_which_of_her_vaults_her_new_laptop_is_missing() {
        let db = Database::in_memory().await;
        let alice = user(&db, "alice").await;
        let bob = user(&db, "bob").await;
        let alice_web = enroll_web_key(&db, &alice).await;
        let bob_web = enroll_web_key(&db, &bob).await;

        // Alice's "notes" predates her laptop; "photos" was made after.
        // Bob shares "plans" with Alice; "diary" is Bob's alone.
        let alice_laptop = PrivateKey::generate().public();
        let bob_phone = PrivateKey::generate().public();
        let heads = vec![
            (vault(1), head("notes", &[alice_web])),
            (vault(2), head("photos", &[alice_web, alice_laptop])),
            (vault(3), head("plans", &[bob_web, bob_phone, alice_web])),
            (vault(4), head("diary", &[bob_web])),
        ];

        // Alice approves her laptop: it joins her roster.
        UserPeer::create(
            alice.id(),
            &alice_laptop,
            Some("laptop"),
            PeerKind::Daemon,
            &db,
        )
        .await
        .unwrap();

        let listed = visible_to(&alice, heads, &db).await;

        let names: Vec<&str> = listed.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["notes", "photos", "plans"], "never Bob's diary");
        let missing: Vec<&str> = listed
            .iter()
            .filter(|v| !v.devices.contains(&alice_laptop))
            .map(|v| v.name.as_str())
            .collect();
        assert_eq!(missing, ["notes", "plans"]);
        // Bob's devices never show up on Alice's list.
        for v in &listed {
            assert!(!v.devices.contains(&bob_web));
            assert!(!v.devices.contains(&bob_phone));
        }
    }
}
