//! [`ApiJson`] and [`KeyPath`] — how `/api` routes read identifiers.
//!
//! The wire types in `zim-api` carry domain types (keys, signatures,
//! DIDs), so a malformed identifier fails while the body is decoded,
//! before any handler runs. Axum's own `Json` answers that with `422`;
//! this answers `400` with the decoder's message, which is what the
//! handlers said when they parsed those fields by hand.

use async_trait::async_trait;
use axum::extract::{FromRequest, FromRequestParts, Path, Request};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::Json;
use serde::de::DeserializeOwned;
use zim_crypto::PublicKey;

/// A JSON request body. Anything that does not decode to `T` is a `400`.
pub struct ApiJson<T>(pub T);

#[async_trait]
impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = (StatusCode, String);

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(body)) => Ok(ApiJson(body)),
            Err(rejection) => Err((StatusCode::BAD_REQUEST, rejection.body_text())),
        }
    }
}

/// A route's single path segment, read as a hex public key. Anything
/// else is a `400`.
pub struct KeyPath(pub PublicKey);

#[async_trait]
impl<S: Send + Sync> FromRequestParts<S> for KeyPath {
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let invalid = (StatusCode::BAD_REQUEST, "path is not a public key");
        let Path(hex) = Path::<String>::from_request_parts(parts, state)
            .await
            .map_err(|_| invalid)?;
        PublicKey::from_hex(&hex).map(KeyPath).map_err(|_| invalid)
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::routing::{delete, post};
    use axum::Router;
    use tower::ServiceExt;
    use zim_api::hub::DeviceCodeStartBody;
    use zim_crypto::PrivateKey;

    use super::*;

    /// A route that only decodes its body, like the hub's handlers do.
    async fn start_login(body: serde_json::Value) -> StatusCode {
        let app = Router::new().route(
            "/start",
            post(|ApiJson(_): ApiJson<DeviceCodeStartBody>| async { StatusCode::OK }),
        );
        let req = Request::post("/start")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        app.oneshot(req).await.unwrap().status()
    }

    #[tokio::test]
    async fn alices_daemon_is_heard_and_mallorys_malformed_key_is_a_400() {
        let alice = PrivateKey::generate().public();

        // Alice's daemon commits to its real key.
        let hers = serde_json::json!({ "pubkey": alice.to_hex(), "label": "laptop" });
        assert_eq!(start_login(hers).await, StatusCode::OK);

        // Mallory sends something that is not a key: rejected at the
        // boundary, before a handler sees it.
        let not_hex = serde_json::json!({ "pubkey": "not-a-key", "label": "x" });
        assert_eq!(start_login(not_hex).await, StatusCode::BAD_REQUEST);

        // ...and so is a body with no key at all.
        let missing = serde_json::json!({ "label": "x" });
        assert_eq!(start_login(missing).await, StatusCode::BAD_REQUEST);
    }

    /// A route that only reads the key in its path.
    async fn remove_device(segment: &str) -> StatusCode {
        let app = Router::new().route(
            "/devices/:pubkey",
            delete(|KeyPath(_): KeyPath| async { StatusCode::NO_CONTENT }),
        );
        let req = Request::delete(format!("/devices/{segment}"))
            .body(Body::empty())
            .unwrap();
        app.oneshot(req).await.unwrap().status()
    }

    #[tokio::test]
    async fn alice_names_her_laptop_by_key_and_mallorys_junk_path_is_a_400() {
        let laptop = PrivateKey::generate().public();

        // Alice removes her laptop by its key.
        assert_eq!(
            remove_device(&laptop.to_hex()).await,
            StatusCode::NO_CONTENT
        );

        // Mallory's path is not a key: too short, or not hex at all.
        assert_eq!(remove_device("abcd").await, StatusCode::BAD_REQUEST);
        assert_eq!(
            remove_device(&"z".repeat(64)).await,
            StatusCode::BAD_REQUEST
        );
    }
}
