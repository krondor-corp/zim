//! `/api/v0/escrow` — passphrase-wrapped browser identity storage.
//!
//! Every verb is gated on the requesting user owning the
//! `did_fragment`. Convention: every did fragment the hub hosts has
//! the shape `did:web:<host>:u:<user_uuid>#<device_label>`; the
//! gate checks the `u:` segment against the signed-in user — admins
//! included, no bypass. See [`crate::access::can_access_escrow_did`].
//!
//! `list`, `GET` and `PUT` take a bootstrap token too
//! ([`RequireBootstrap`]): a web app without a key yet escrows a new one
//! or recovers an old one with it. `DELETE` stays on [`RequireUser`].
//!
//! Writes are first-write-wins. Phase 3 will add a signed-challenge
//! check on writes/deletes so only someone currently holding the
//! unwrapped key can rotate or revoke.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
// Shared wire types: mirrored by `zim_api::hub::escrow`'s requests.
use zim_api::hub::{EscrowBlob, EscrowListItem, PutEscrowBody};
use zim_did::DidUrl;

use crate::access::can_access_escrow_did;
use crate::database::models::EscrowedKey;
use crate::http::api::body::ApiJson;
use crate::http::auth::{RequireBootstrap, RequireUser};
use crate::state::AppState;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/", get(fetch).put(put_).delete(delete_))
        .route("/list", get(list))
        .with_state(state)
}

/// A stored timestamp (SQLite `strftime`, RFC 3339) as its wire type.
fn stored_at(row: &EscrowedKey) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(row.created_at())
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

/// A stored row as its wire blob. `None` when the row holds something
/// the wire types cannot express (a DID with no fragment, an unknown
/// wrap scheme): that row was not written through this API.
fn blob_of(row: &EscrowedKey) -> Option<EscrowBlob> {
    Some(EscrowBlob {
        did: row.did_fragment().parse().ok()?,
        salt: row.salt().to_vec(),
        kdf: row.kdf().parse().ok()?,
        wrapped_secret: row.wrapped_secret().to_vec(),
        created_at: stored_at(row)?,
    })
}

/// DIDs escrowed by the signed-in user. The recovery path on a
/// fresh browser: list → pick → `GET /?did=…` → unwrap locally.
/// Only DIDs + timestamps — never the wrapped blobs in bulk.
async fn list(State(state): State<AppState>, RequireBootstrap(user): RequireBootstrap) -> Response {
    match EscrowedKey::list_for_user(user.id(), &state.db).await {
        Ok(rows) => Json(
            rows.iter()
                .filter_map(|r| {
                    Some(EscrowListItem {
                        did: r.did_fragment().parse().ok()?,
                        created_at: stored_at(r)?,
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => {
            tracing::warn!("escrow list for {}: {e}", user.email());
            (StatusCode::INTERNAL_SERVER_ERROR, "escrow list failed").into_response()
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct EscrowQuery {
    /// The escrowed key's DID URL, fragment included.
    pub did: DidUrl,
}

async fn fetch(
    State(state): State<AppState>,
    RequireBootstrap(user): RequireBootstrap,
    Query(q): Query<EscrowQuery>,
) -> Response {
    let did = q.did.to_string();
    if !can_access_escrow_did(&user, &did) {
        // 404 (not 403) to avoid confirming the row exists.
        return (StatusCode::NOT_FOUND, "no escrow").into_response();
    }
    match EscrowedKey::find(&did, &state.db).await {
        Ok(Some(row)) => match blob_of(&row) {
            Some(blob) => Json(blob).into_response(),
            None => {
                tracing::error!("escrow row {did} is not a valid blob");
                (StatusCode::INTERNAL_SERVER_ERROR, "escrow lookup failed").into_response()
            }
        },
        Ok(None) => (StatusCode::NOT_FOUND, "no escrow").into_response(),
        Err(e) => {
            tracing::warn!("escrow find {did}: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "escrow lookup failed").into_response()
        }
    }
}

async fn put_(
    State(state): State<AppState>,
    RequireBootstrap(user): RequireBootstrap,
    ApiJson(body): ApiJson<PutEscrowBody>,
) -> Response {
    // The DID, the bytes and the wrap scheme arrive typed: `ApiJson`
    // has already answered a malformed one with 400.
    let did = body.did.to_string();
    if !can_access_escrow_did(&user, &did) {
        return (StatusCode::FORBIDDEN, "not your did").into_response();
    }
    let stored = EscrowedKey::create(
        &did,
        &body.salt,
        body.kdf.as_str(),
        &body.wrapped_secret,
        &state.db,
    )
    .await;
    match stored {
        Ok(_) => StatusCode::CREATED.into_response(),
        Err(sqlx::Error::Database(e)) if is_unique_violation(&*e) => {
            (StatusCode::CONFLICT, "already escrowed").into_response()
        }
        Err(e) => {
            tracing::warn!("escrow put {did}: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "escrow put failed").into_response()
        }
    }
}

async fn delete_(
    State(state): State<AppState>,
    RequireUser(user): RequireUser,
    Query(q): Query<EscrowQuery>,
) -> Response {
    let did = q.did.to_string();
    if !can_access_escrow_did(&user, &did) {
        return (StatusCode::NOT_FOUND, "no escrow").into_response();
    }
    match EscrowedKey::delete(&did, &state.db).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, "no escrow").into_response(),
        Err(e) => {
            tracing::warn!("escrow delete {did}: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "escrow delete failed").into_response()
        }
    }
}

fn is_unique_violation(e: &dyn sqlx::error::DatabaseError) -> bool {
    // sqlite + libsqlite3-sys exposes SQLITE_CONSTRAINT_PRIMARYKEY
    // (code 1555) for PK violations. Map it generically so future
    // back-ends don't have to special-case.
    e.message().contains("UNIQUE constraint failed")
}
