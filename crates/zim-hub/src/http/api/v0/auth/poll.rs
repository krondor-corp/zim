//! `POST /api/v0/auth/device-code/poll` — the daemon's signed poll.
//! Mirrors `zim_api::hub::DeviceCodePollRequest`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use zim_api::hub::{DeviceCodePollBody, DeviceCodePollOk};
use zim_crypto::PublicKey;

use crate::database::models::{DeviceCodeGrant, PeerKind, UserPeer};
use crate::database::Database;
use crate::http::api::body::ApiJson;
use crate::state::AppState;

/// What a poll came to. Each maps to one status code.
#[derive(Debug, PartialEq)]
pub(super) enum Poll {
    /// `200`: the daemon's `user_peers` row exists.
    Enrolled(PublicKey),
    /// `202`: the proofs are good; the user has not approved yet.
    Pending,
    /// `410`: no such code, or it expired.
    Gone(&'static str),
    /// `401`: the signature or the KEM key is not the committed key's.
    Unauthorized(&'static str),
    /// `409`: the key is enrolled under another account.
    Claimed,
}

pub async fn handler(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<DeviceCodePollBody>,
) -> Response {
    match poll(body, &state.db).await {
        Ok(Poll::Enrolled(pubkey)) => Json(DeviceCodePollOk { ok: true, pubkey }).into_response(),
        Ok(Poll::Pending) => (StatusCode::ACCEPTED, "pending").into_response(),
        Ok(Poll::Gone(why)) => (StatusCode::GONE, why).into_response(),
        Ok(Poll::Unauthorized(why)) => (StatusCode::UNAUTHORIZED, why).into_response(),
        // Don't leak who holds it.
        Ok(Poll::Claimed) => (StatusCode::CONFLICT, "pubkey already claimed").into_response(),
        Err(e) => {
            tracing::error!("device-code poll: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "enrollment failed").into_response()
        }
    }
}

pub(super) async fn poll(body: DeviceCodePollBody, db: &Database) -> Result<Poll, sqlx::Error> {
    let code = body.code.trim();
    let Some(grant) = DeviceCodeGrant::find(code, db).await? else {
        return Ok(Poll::Gone("code not found"));
    };
    if grant.is_expired() {
        let _ = DeviceCodeGrant::consume(code, db).await;
        return Ok(Poll::Gone("code expired"));
    }

    // Verify the daemon possesses the pubkey that was committed at
    // start-time. Payload is `code_bytes || pubkey_bytes` — the code is
    // single-use (we consume on success), and the pubkey commits the
    // signer. Checked on every poll, approved or not.
    let pubkey = grant.pubkey();
    let mut payload = Vec::with_capacity(code.len() + 32);
    payload.extend_from_slice(code.as_bytes());
    payload.extend_from_slice(&pubkey.to_bytes());
    if pubkey.verify(&payload, &body.signature).is_err() {
        return Ok(Poll::Unauthorized("signature does not verify"));
    }

    // The KEM key rides the same poll and must be signed by the same
    // device key (see `devices::self_enroll`).
    if body.kem_key.verify(&pubkey).is_err() {
        return Ok(Poll::Unauthorized("kem_key is not signed by pubkey"));
    }

    let Some(user_id) = grant.user_id() else {
        return Ok(Poll::Pending);
    };

    // Idempotent enrollment. If THIS user already owns this pubkey
    // (rare: a re-poll after the first response was lost in flight),
    // treat as success.
    if UserPeer::user_owns_pubkey(user_id, &pubkey, db).await? {
        let _ = DeviceCodeGrant::consume(code, db).await;
        return Ok(Poll::Enrolled(pubkey));
    }

    let label = grant.label().trim();
    let label = (!label.is_empty()).then_some(label);
    match UserPeer::create(user_id, &pubkey, &body.kem_key, label, PeerKind::Daemon, db).await {
        Ok(_) => {}
        Err(sqlx::Error::Database(e)) if e.message().contains("UNIQUE constraint failed") => {
            return Ok(Poll::Claimed);
        }
        Err(e) => return Err(e),
    }

    if let Err(e) = DeviceCodeGrant::consume(code, db).await {
        tracing::warn!("consume grant on poll: {e}");
    }
    tracing::info!(
        user_id = %user_id,
        pubkey = %pubkey.to_hex(),
        "device enrolled via device-code"
    );
    Ok(Poll::Enrolled(pubkey))
}
