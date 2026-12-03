//! `/api/v0/index` and `/api/v0/inbox` — what the hub stores for an
//! account's web key without being able to read it.
//!
//! - The **index** is one blob encrypted to the web key itself: its
//!   vault list. Writes are compare-and-swap on a version.
//! - The **inbox** holds invites other members sealed to the web key.
//!   Any signed-in user may drop one for an enrolled web key; only the
//!   owning account reads and dismisses them. The hub records no sender.
//!
//! Shapes and crypto: `zim_core::account`. Spec:
//! `docs/architecture/vaults/hub.md`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use zim_api::hub::account::{
    decode_blob, encode_blob, InboxItem, InboxResponse, IndexResponse, InviteBody, StoreIndexBody,
    MAX_INDEX_BYTES, MAX_INVITE_BYTES,
};
use zim_crypto::PublicKey;

use crate::database::models::{AccountIndex, Invite, PeerKind, UserPeer};
use crate::http::auth::RequireUser;
use crate::state::AppState;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/index", get(index).put(store_index))
        .route("/inbox", get(inbox))
        // One path, two meanings of the segment: a web key to invite
        // (POST), an invite id to dismiss (DELETE).
        .route("/inbox/:key", post(invite).delete(dismiss))
        .with_state(state)
}

fn internal(what: &str, e: sqlx::Error) -> Response {
    tracing::error!("{what}: {e}");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

async fn index(State(state): State<AppState>, RequireUser(user): RequireUser) -> Response {
    match AccountIndex::get(user.id(), &state.db).await {
        Ok(Some(stored)) => Json(IndexResponse {
            version: stored.version,
            blob: encode_blob(&stored.blob),
        })
        .into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, "no index stored").into_response(),
        Err(e) => internal("load account index", e),
    }
}

async fn store_index(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Json(body): Json<StoreIndexBody>,
) -> Response {
    let Some(blob) = decode_blob(&body.blob) else {
        return (StatusCode::BAD_REQUEST, "blob is not base64url").into_response();
    };
    if blob.len() > MAX_INDEX_BYTES {
        return (StatusCode::PAYLOAD_TOO_LARGE, "index too large").into_response();
    }
    match AccountIndex::store(user.id(), body.replaces, &blob, &state.db).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => (StatusCode::CONFLICT, "the index changed; reload it").into_response(),
        Err(e) => internal("store account index", e),
    }
}

async fn inbox(State(state): State<AppState>, RequireUser(user): RequireUser) -> Response {
    match Invite::list(user.id(), &state.db).await {
        Ok(invites) => Json(InboxResponse {
            invites: invites
                .into_iter()
                .map(|invite| InboxItem {
                    id: invite.id,
                    blob: encode_blob(&invite.blob),
                })
                .collect(),
        })
        .into_response(),
        Err(e) => internal("list inbox", e),
    }
}

async fn invite(
    State(state): State<AppState>,
    RequireUser(_sender): RequireUser,
    Path(recipient): Path<String>,
    Json(body): Json<InviteBody>,
) -> Response {
    let Ok(recipient) = PublicKey::from_hex(&recipient) else {
        return (StatusCode::BAD_REQUEST, "recipient is not a public key").into_response();
    };
    let Some(blob) = decode_blob(&body.blob) else {
        return (StatusCode::BAD_REQUEST, "blob is not base64url").into_response();
    };
    if blob.len() > MAX_INVITE_BYTES {
        return (StatusCode::PAYLOAD_TOO_LARGE, "invite too large").into_response();
    }
    // Only a web key reads an inbox; a daemon learns of a vault by push.
    let device = match UserPeer::find_by_pubkey(&recipient, &state.db).await {
        Ok(Some(device)) if device.peer_kind() == Some(PeerKind::Web) => device,
        Ok(_) => return (StatusCode::NOT_FOUND, "no such web key").into_response(),
        Err(e) => return internal("look up invite recipient", e),
    };
    match Invite::deliver(device.user_id(), &blob, &state.db).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => (StatusCode::TOO_MANY_REQUESTS, "that inbox is full").into_response(),
        Err(e) => internal("deliver invite", e),
    }
}

async fn dismiss(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Path(id): Path<String>,
) -> Response {
    match Invite::dismiss(user.id(), &id, &state.db).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => internal("dismiss invite", e),
    }
}
