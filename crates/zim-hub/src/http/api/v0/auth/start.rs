//! `POST /api/v0/auth/device-code/start` — mint a code for the key the
//! daemon commits to. Mirrors `zim_api::hub::DeviceCodeStartRequest`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use zim_api::hub::{DeviceCodeStart, DeviceCodeStartBody};

use crate::database::models::DeviceCodeGrant;
use crate::http::api::body::ApiJson;
use crate::http::auth::device::DEVICE_PATH;
use crate::state::AppState;

pub async fn handler(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<DeviceCodeStartBody>,
) -> Response {
    // A malformed pubkey never gets here: `ApiJson` answers it with 400.
    let label = body.label.trim();
    match DeviceCodeGrant::create(&body.pubkey, label, &state.db).await {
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
