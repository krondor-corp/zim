//! Lightweight typed client for the hub HTTP API.
//!
//! Every endpoint is a [`HubRequest`]: it owns its route (path + method +
//! body) in `build_request` and decodes its own response. [`call`] applies
//! auth, runs the exchange (reqwest's wasm client is `fetch`-backed and
//! `!Send`, so inside a `SendWrapper` to keep the outer future `Send`), maps
//! non-2xx to `Err`, and decodes ([`try_call`] keeps the status). Both the
//! [`crate::fs`] vault stores and the JS-facing [`HubClient`] dispatch
//! through `call`, so routing + auth + error handling live in exactly one
//! place. The requests live a module per subject.
//!
//! Wire shapes come from `zim-api`, the same definitions the hub server
//! serializes; where `zim-api` also defines the request (the mirror
//! routes), this SDK implements [`HubRequest`] on it rather than
//! respelling the route.
//!
//! Two auth modes, because the hub's `RequireUser` accepts either:
//! - [`Auth::Bearer`] — a short-lived EdDSA JWT minted from the session key,
//!   for vault endpoints (the key is an enrolled peer).
//! - [`Auth::Cookie`] — the browser session cookie (sent same-origin), for
//!   escrow + device enrollment, where the key isn't a peer yet.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use bytes::Bytes;
use reqwest::{Client, RequestBuilder, StatusCode};
use url::Url;

use crate::SESSION_KEY;

mod client;
mod did;
mod escrow;
mod mirror;
mod vault;

pub use client::{HubClient, LocalKey};
pub(crate) use did::{resolve_hub_key, resolve_user_keys};
pub(crate) use vault::{GetBlob, GetHead, GetLog, PostHead, PutBlob};

/// Server-opaque label describing the escrow wrap scheme (see
/// [`crate::encrypt_key_blob`]).
pub(crate) const KDF_LABEL: &str = "argon2id-19456-2-1+chacha20poly1305";

// ---------------------------------------------------------------------------
// Auth + dispatch.
// ---------------------------------------------------------------------------

/// Mint an EdDSA JWT for `base` (the audience) from the loaded session key.
/// Format matches `zim-hub`'s verifier: `kid`/`iss` are the pubkey hex.
fn mint_jwt(base: &Url) -> Result<String, String> {
    SESSION_KEY.with(|cell| {
        let borrow = cell.borrow();
        let sk = borrow.as_ref().ok_or("no session key loaded")?;
        let kid = sk.public().to_hex();
        let now = (js_sys::Date::now() / 1000.0) as i64;
        let aud = base.as_str().trim_end_matches('/');
        let header =
            URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"EdDSA","typ":"JWT","kid":"{kid}"}}"#));
        let payload = URL_SAFE_NO_PAD.encode(format!(
            r#"{{"iss":"{kid}","aud":"{aud}","iat":{now},"exp":{}}}"#,
            now + 60
        ));
        let sig =
            URL_SAFE_NO_PAD.encode(sk.sign(format!("{header}.{payload}").as_bytes()).to_bytes());
        Ok(format!("{header}.{payload}.{sig}"))
    })
}

pub(crate) enum Auth {
    /// Bearer JWT minted from the session key.
    Bearer,
    /// Browser session cookie, sent same-origin.
    Cookie,
}

pub(crate) trait HubRequest {
    type Response;
    const AUTH: Auth;
    /// Build the route: path + method + body. Auth is applied by [`call`].
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder;
    /// Decode the 2xx response body.
    fn decode(bytes: Bytes) -> Result<Self::Response, String>;
}

/// A failed [`try_call`]: the HTTP status when the hub answered non-2xx
/// (`None` for transport/auth/decode failures), plus a readable message.
pub(crate) struct CallError {
    pub status: Option<StatusCode>,
    pub message: String,
}

impl From<String> for CallError {
    fn from(message: String) -> Self {
        Self {
            status: None,
            message,
        }
    }
}

/// [`call`] with the failure's HTTP status kept, for callers that branch
/// on it (a 404 blob is "not mirrored yet", not a broken hub).
pub(crate) async fn try_call<R: HubRequest>(
    base: &Url,
    client: &Client,
    req: R,
) -> Result<R::Response, CallError> {
    let builder = req.build_request(base, client);
    let builder = match R::AUTH {
        Auth::Bearer => builder.bearer_auth(mint_jwt(base)?),
        Auth::Cookie => builder.fetch_credentials_same_origin(),
    };
    let bytes = send_wrapper::SendWrapper::new(async move {
        let resp = builder.send().await.map_err(|e| e.to_string())?;
        let status = resp.status();
        let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
        if status.is_success() {
            Ok(bytes)
        } else {
            Err(CallError {
                status: Some(status),
                message: format!("HTTP {status}: {}", String::from_utf8_lossy(&bytes)),
            })
        }
    })
    .await?;
    Ok(R::decode(bytes)?)
}

pub(crate) async fn call<R: HubRequest>(
    base: &Url,
    client: &Client,
    req: R,
) -> Result<R::Response, String> {
    try_call(base, client, req).await.map_err(|e| e.message)
}

/// `base` joined with an absolute hub path. Panics only on a malformed base,
/// which [`HubClient::new`] / `parse_base` already reject.
fn route(base: &Url, path: &str) -> Url {
    base.join(path).expect("valid hub route")
}

fn from_json<T: serde::de::DeserializeOwned>(bytes: Bytes) -> Result<T, String> {
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

fn no_body(_bytes: Bytes) -> Result<(), String> {
    Ok(())
}
