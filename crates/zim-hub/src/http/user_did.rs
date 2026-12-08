//! `GET /u/{user_id}/did.json` — a user's `did:web` document.
//!
//! Per the did:web resolution convention, `did:web:<host>:u:<user_id>`
//! resolves to `https://<host>/u/<user_id>/did.json`. The document lists
//! **one key per enrolled device** (web key + daemons), straight from
//! `user_peers`, and under `keyAgreement` the X-Wing KEM key each device
//! registered (signed by that device, so the hub cannot substitute one) — so resolving a user's DID yields the full, current set of
//! pubkeys that can act as them. This is the foundation for identity-based
//! vault sharing: seal a vault secret to every key the DID resolves to, and
//! new devices gain access as soon as they're enrolled.
//!
//! The payload is `zim_did::DidDocument` — deliberately minimal, not a
//! W3C DID Core conformance claim (see that type's docs): the document is
//! a key roster, nothing more, because the host serving it is trusted for
//! the roster anyway.
//!
//! Unauthenticated by design: a DID document is public (pubkeys, never
//! secrets), exactly like the hub's own `/.well-known/did.json`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use uuid::Uuid;
// Emit the same document type the daemons/SDK parse — one definition.
use zim_did::{Did, DidDocument, KeyReach};

use crate::database::models::{PeerKind, UserPeer};
use crate::state::AppState;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/:user_id/did.json", get(did_doc))
        .with_state(state)
}

async fn did_doc(State(state): State<AppState>, Path(user_id): Path<String>) -> Response {
    let uuid = match Uuid::parse_str(user_id.trim()) {
        Ok(u) => u,
        Err(_) => return (StatusCode::NOT_FOUND, "no such identity").into_response(),
    };

    let peers = match UserPeer::list_for_user(uuid, &state.db).await {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("user did doc: list peers: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "lookup failed").into_response();
        }
    };
    if peers.is_empty() {
        // No keys → no resolvable identity. 404 (not an empty doc) so callers
        // can't tell an empty account from a non-existent one.
        return (StatusCode::NOT_FOUND, "no such identity").into_response();
    }

    // did:web:<host>:u:<user_id>. `state.did` is `did:web:<host>`.
    let user_did = match Did::parse(&format!("{}:u:{}", state.did, uuid)) {
        Ok(did) => did,
        Err(e) => {
            tracing::error!("user did for {uuid}: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "invalid hub identity").into_response();
        }
    };

    // An account is resolvable once it has its browser key: that is
    // the one key reached through this hub, which resolvers pin. Until
    // then there is no document to serve.
    if !peers.iter().any(|p| p.peer_kind() == Some(PeerKind::Web)) {
        return (StatusCode::NOT_FOUND, "no such identity").into_response();
    }

    // Each device with the KEM key it enrolled. Enrollment checked the
    // signature; a row that fails it now is not served as a keyless
    // device, it fails the document.
    //
    // Each key says where it is reached. The browser key has no
    // endpoint of its own, so it is reached through this hub; whoever
    // resolves the account pins it. An account has exactly one (the
    // `user_peers_one_web_per_user` index), and a document without it
    // is refused by `DidDocument::new`.
    let hub = state.peer.secret().public();
    let keys = peers.iter().filter_map(|p| {
        let reach = match p.peer_kind()? {
            PeerKind::Web => KeyReach::Relay { peer: hub },
            PeerKind::Daemon => KeyReach::Peer,
        };
        Some((p.peer_pubkey()?, p.kem_key().clone(), reach))
    });
    match DidDocument::new(user_did, keys) {
        Ok(doc) => Json(doc).into_response(),
        Err(e) => {
            tracing::error!("user did doc for {uuid}: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "invalid identity document",
            )
                .into_response()
        }
    }
}
