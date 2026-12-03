//! `/api/v0/auth/*` — device-code OAuth flow for daemons.
//!
//! Two daemon-callable public endpoints. The browser-side approval
//! lives at `/auth/device` (see [`crate::http::auth::device`]).
//!
//! ```text
//!     daemon                                 browser           hub
//!       |   POST /api/v0/auth/device-code/start                  |
//!       |    { pubkey, label }                                   |
//!       | ----------------------------------------------------> |
//!       | <-------- { code, verification_url, expires_at } ---- |
//!       |                                                       |
//!       |   user opens verification_url:                        |
//!       |       GET /auth/device?code=…                         |
//!       |                                                       |
//!       |                          (signs in if needed)         |
//!       |                          verifies pubkey + label,     |
//!       |                          clicks Approve →             |
//!       |                          POST /auth/device/approve    |
//!       |                                                       |
//!       |   POST /api/v0/auth/device-code/poll                  |
//!       |    { code, signature }                                |
//!       |    signature = sign(code_bytes || pubkey_bytes)       |
//!       | ----------------------------------------------------> |
//!       | <----- 200 {ok}  /  202 pending  /  410 gone --------- |
//! ```
//!
//! 200 from `poll` means the daemon's `user_peers` row already
//! exists (atomic with the poll). The daemon authenticates every
//! subsequent request by signing a short-lived Ed25519 JWT with the
//! same identity key — there's no long-lived bearer token to leak
//! or rotate.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use zim_crypto::PublicKey;
// Shared wire types — mirrored by `zim_api::hub::{DeviceCodeStartRequest,
// DeviceCodePollRequest}`. Field semantics are documented there.
use zim_api::hub::{DeviceCodePollBody, DeviceCodePollOk, DeviceCodeStart, DeviceCodeStartBody};

use crate::database::models::{DeviceCodeGrant, PeerKind, UserPeer};
use crate::http::auth::device::DEVICE_PATH;
use crate::state::AppState;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/device-code/start", post(device_code_start))
        .route("/device-code/poll", post(device_code_poll))
        .with_state(state)
}

async fn device_code_start(
    State(state): State<AppState>,
    Json(body): Json<DeviceCodeStartBody>,
) -> Response {
    // Validate the pubkey here so a malformed daemon gets a clear
    // 400 instead of a silent mismatch at poll time.
    if PublicKey::from_hex(body.pubkey.trim()).is_err() {
        return (StatusCode::BAD_REQUEST, "invalid pubkey hex").into_response();
    }
    let label = body.label.trim();
    match DeviceCodeGrant::create(body.pubkey.trim(), label, &state.db).await {
        Ok(grant) => {
            let base = state.auth.host_name.trim_end_matches('/');
            let url = format!("{base}{DEVICE_PATH}?code={}", grant.code());
            Json(DeviceCodeStart {
                code: grant.code().to_string(),
                verification_url: url,
                expires_at: grant.expires_at().to_string(),
                poll_interval_secs: 5,
            })
            .into_response()
        }
        Err(e) => {
            tracing::error!("device-code start: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "could not mint code").into_response()
        }
    }
}

async fn device_code_poll(
    State(state): State<AppState>,
    Json(body): Json<DeviceCodePollBody>,
) -> Response {
    let code = body.code.trim();
    let grant = match DeviceCodeGrant::find(code, &state.db).await {
        Ok(Some(g)) => g,
        Ok(None) => return (StatusCode::GONE, "code not found").into_response(),
        Err(e) => {
            tracing::error!("device-code poll lookup: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "lookup failed").into_response();
        }
    };
    if grant.is_expired() {
        let _ = DeviceCodeGrant::consume(code, &state.db).await;
        return (StatusCode::GONE, "code expired").into_response();
    }
    let Some(user_id) = grant.user_id() else {
        return (StatusCode::ACCEPTED, "pending").into_response();
    };

    // Pending-signature status check: caller just wants to know
    // whether the grant has been approved yet. Don't enroll.
    let Some(sig_hex) = body.signature.as_deref() else {
        return (StatusCode::ACCEPTED, "approved; resend with signature").into_response();
    };

    // Verify the daemon possesses the pubkey that was committed at
    // start-time. Payload is `code_bytes || pubkey_bytes` — the
    // code is single-use (we consume on success), and the pubkey
    // commits the signer.
    let pubkey = match PublicKey::from_hex(grant.pubkey_hex()) {
        Ok(p) => p,
        Err(_) => {
            tracing::error!("grant {code} has corrupt pubkey on row");
            return (StatusCode::INTERNAL_SERVER_ERROR, "corrupt grant").into_response();
        }
    };
    let sig_bytes = match decode_signature(sig_hex) {
        Some(b) => b,
        None => return (StatusCode::BAD_REQUEST, "invalid signature hex").into_response(),
    };
    let mut payload = Vec::with_capacity(code.len() + 32);
    payload.extend_from_slice(code.as_bytes());
    payload.extend_from_slice(&pubkey.to_bytes());
    if pubkey.verify_bytes(&payload, &sig_bytes).is_err() {
        return (StatusCode::UNAUTHORIZED, "signature does not verify").into_response();
    }

    // The KEM key rides the same poll and must be signed by the same
    // device key (see `devices::self_enroll`).
    let kem_key = match body
        .kem_key
        .as_deref()
        .map(str::parse::<zim_crypto::SignedKemKey>)
    {
        Some(Ok(k)) if k.verify(&pubkey).is_ok() => k,
        Some(Ok(_)) => {
            return (StatusCode::UNAUTHORIZED, "kem_key is not signed by pubkey").into_response()
        }
        Some(Err(_)) | None => {
            return (StatusCode::BAD_REQUEST, "missing or invalid kem_key").into_response()
        }
    };

    // Idempotent enrollment. If THIS user already owns this pubkey
    // (rare: re-poll after the grant was already consumed but the
    // first response was lost in flight), treat as success. The PK
    // collision below would also catch this but returning 200
    // explicitly here gives a clearer audit trail.
    match UserPeer::user_owns_pubkey(user_id, &pubkey, &state.db).await {
        Ok(true) => {
            let _ = DeviceCodeGrant::consume(code, &state.db).await;
            return Json(DeviceCodePollOk {
                ok: true,
                pubkey: grant.pubkey_hex().to_string(),
            })
            .into_response();
        }
        Ok(false) => {}
        Err(e) => {
            tracing::error!("user_owns_pubkey: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "lookup failed").into_response();
        }
    }

    let label = grant.label().trim();
    let label = (!label.is_empty()).then_some(label);
    match UserPeer::create(
        user_id,
        &pubkey,
        &kem_key,
        label,
        PeerKind::Daemon,
        &state.db,
    )
    .await
    {
        Ok(_) => {}
        Err(sqlx::Error::Database(e)) if e.message().contains("UNIQUE constraint failed") => {
            // Pubkey is claimed by a different user. Don't leak who.
            return (StatusCode::CONFLICT, "pubkey already claimed").into_response();
        }
        Err(e) => {
            tracing::error!("user_peers insert: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "enrollment failed").into_response();
        }
    }

    if let Err(e) = DeviceCodeGrant::consume(code, &state.db).await {
        tracing::warn!("consume grant on poll: {e}");
    }
    tracing::info!(
        user_id = %user_id,
        pubkey = grant.pubkey_hex(),
        "device enrolled via device-code"
    );
    Json(DeviceCodePollOk {
        ok: true,
        pubkey: grant.pubkey_hex().to_string(),
    })
    .into_response()
}

fn decode_signature(s: &str) -> Option<[u8; 64]> {
    let s = s.trim();
    if s.len() != 128 {
        return None;
    }
    let mut out = [0u8; 64];
    hex::decode_to_slice(s, &mut out).ok()?;
    Some(out)
}
