//! `POST /api/v0/vaults/{vault_id}/head` — add a head to the vault.
//!
//! The browser (or any authenticated client) submits the blake3 hash
//! of a new manifest blob it already pushed via `PUT /api/v0/blob`.
//!
//! The hub **cannot validate** a manifest: the author, the signature
//! and the roster are all encrypted to the vault's members. It checks
//! only what the plaintext half lets it check — that the manifest is
//! chained to something it already holds for this vault — and leaves
//! the rest to members (`zim_core::vault::validate`). The hub:
//!
//! 1. Fetches the manifest blob from the store (must already be there).
//! 2. Checks the plaintext chain: a genesis must hash to the vault id;
//!    anything else must name a `previous` the log holds for this vault,
//!    one height below.
//! 3. Appends the new head to the log.
//! 4. Tags the manifest blob persistent (it would otherwise be GC'd).
//! 5. Pushes the head to the writer's own daemons.

use std::str::FromStr;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use zim_core::blobs::BlobStore;
use zim_core::fs::Manifest;
use zim_core::linked_data::{Hash, Link, LD_CBOR_CODEC};
use zim_core::vault::{default_label, Head, VaultId};
use zim_peer::{Effect, VaultLog};
// Shared wire types — mirrored by `zim_api::hub::vault::WriteHeadRequest`.
use zim_api::hub::vault::{WriteHeadBody, WriteHeadResponse};

use crate::database::models::{PeerKind, UserPeer};
use crate::http::auth::RequireUser;
use crate::state::AppState;

pub async fn handler(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Path(vault_id): Path<VaultId>,
    Json(req): Json<WriteHeadBody>,
) -> Response {
    let hash = match Hash::from_str(&req.manifest_hash) {
        Ok(h) => h,
        Err(_) => return (StatusCode::BAD_REQUEST, "invalid manifest hash").into_response(),
    };
    let manifest_link = Link::new(LD_CBOR_CODEC, hash);

    let coord = state.peer.coord();
    let blobs = coord.blobs();
    let log = coord.log();

    // 1. Fetch the manifest blob — must already be in the store.
    let manifest: Manifest = match blobs.get_cbor(&manifest_link).await {
        Ok(m) => m,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                "manifest blob not found — push blobs first",
            )
                .into_response()
        }
    };

    // 2. Plaintext chain.
    let previous_link = if manifest.is_genesis() {
        if VaultId::from_genesis_link(&manifest_link) != vault_id {
            return (
                StatusCode::BAD_REQUEST,
                "genesis manifest does not hash to this vault id",
            )
                .into_response();
        }
        None
    } else {
        let previous = manifest.previous().clone();
        let heights = match log.has(vault_id, previous.clone()).await {
            Ok(heights) => heights,
            Err(e) => {
                tracing::error!("log.has: {e}");
                return (StatusCode::INTERNAL_SERVER_ERROR, "log error").into_response();
            }
        };
        if heights.is_empty() {
            return (
                StatusCode::CONFLICT,
                "previous link is not a version this hub holds for the vault",
            )
                .into_response();
        }
        if !heights.contains(&manifest.height().wrapping_sub(1)) {
            return (StatusCode::CONFLICT, "height must be previous + 1").into_response();
        }
        Some(previous)
    };

    // 3. Append to log.
    if let Err(e) = log
        .append(
            vault_id,
            default_label(vault_id),
            manifest_link.clone(),
            previous_link,
            manifest.height(),
        )
        .await
    {
        tracing::error!("log.append: {e}");
        return (StatusCode::INTERNAL_SERVER_ERROR, "log append failed").into_response();
    }

    // 4. Tag the manifest blob AND everything it pins (file-content blobs,
    //    dir bodies, the prior manifest) so none of them are GC'd. The
    //    manifest's `pins` set is exactly that closure.
    if let Err(e) = blobs.tag(hash).await {
        tracing::warn!("failed to tag manifest blob: {e}");
    }
    for pin in manifest.pins().iter() {
        if let Err(e) = blobs.tag(*pin).await {
            tracing::warn!(pin = %pin, "failed to tag pinned blob: {e}");
        }
    }

    tracing::info!(
        vault_id = %vault_id,
        height = manifest.height(),
        "head POST (vault advanced)"
    );

    // 5. Push the new head to the writer's daemons over iroh, so
    //    browser-side changes reach them through the same protocol peers
    //    use with each other. Fire-and-forget.
    let head = Head::new(manifest_link, manifest.height());
    announce_to_writers_daemons(&state, user.id(), vault_id, head).await;

    (
        StatusCode::OK,
        Json(WriteHeadResponse {
            hash: req.manifest_hash,
            height: manifest.height(),
        }),
    )
        .into_response()
}

/// Push `head` to the daemons enrolled to the account that just wrote
/// it. The hub does not know who a vault's members are, so it cannot
/// fan a write out to them; what it does know is which devices belong
/// to the signed-in writer. Each daemon turns the push into a pull (it
/// accepts because the hub is in its address book, via `zim hub login`)
/// and validates what it pulls. Everyone else learns of the head from
/// those daemons, or from their own sweep of the hub. Fire-and-forget:
/// dial failures (an offline daemon) are logged, never surfaced.
async fn announce_to_writers_daemons(
    state: &AppState,
    user_id: uuid::Uuid,
    vault_id: VaultId,
    head: Head,
) {
    let devices = match UserPeer::list_for_user(user_id, &state.db).await {
        Ok(devices) => devices,
        Err(e) => {
            tracing::warn!(%vault_id, "list devices for head fan-out: {e}");
            return;
        }
    };
    for device in devices {
        if device.peer_kind() != Some(PeerKind::Daemon) {
            continue;
        }
        let Some(peer_id) = device.peer_pubkey() else {
            continue;
        };
        if let Err(e) = state
            .peer
            .coord()
            .submit(Effect::AnnounceHead {
                peer_id,
                vault_id,
                head: Box::new(head.clone()),
            })
            .await
        {
            tracing::warn!(
                peer = %peer_id.to_hex(),
                vault_id = %vault_id,
                "failed to enqueue AnnounceHead: {e}"
            );
        }
    }
}
