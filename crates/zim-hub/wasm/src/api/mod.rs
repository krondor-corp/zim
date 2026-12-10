//! Lightweight typed client for the hub HTTP API.
//!
//! Two ways in, because the hub's `RequireUser` accepts either auth:
//!
//! - [`SdkTransport`] — the vault and account routes, as the web key: a
//!   short-lived EdDSA JWT minted from the session key per request. It
//!   is the browser's [`Transport`] under `zim_api::hub::web_key`, which
//!   owns those routes and everything done with them.
//! - [`HubRequest`] + [`call`] — escrow and device enrollment, on the
//!   browser session cookie (sent same-origin), where the key isn't a
//!   peer yet. Each request owns its route and decodes its own reply.
//!
//! Either way reqwest's wasm client is `fetch`-backed and `!Send`, so
//! the exchange runs inside a `SendWrapper` to keep the outer future
//! `Send`.

use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use bytes::Bytes;
use reqwest::{Client, RequestBuilder};
use url::Url;
use zim_api::hub::web_key::{Route, Transport, TransportError};

use crate::SESSION_KEY;

mod client;
mod did;
mod escrow;

pub use client::{HubClient, LocalKey};
pub(crate) use did::{resolve_hub, resolve_user_members};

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

/// The browser's [`Transport`]: `fetch`, authenticated as the session
/// key.
#[derive(Clone, Debug)]
pub(crate) struct SdkTransport {
    base: Url,
    client: Client,
}

impl SdkTransport {
    pub(crate) fn new(base: Url) -> Self {
        Self {
            base,
            client: Client::new(),
        }
    }

    pub(crate) fn base(&self) -> &Url {
        &self.base
    }
}

#[async_trait]
impl Transport for SdkTransport {
    async fn send<R: Route>(&self, route: R) -> Result<Bytes, TransportError> {
        let failed = |message: String| TransportError {
            status: None,
            message,
        };
        let builder = route
            .build(&self.base, &self.client)
            .bearer_auth(mint_jwt(&self.base).map_err(failed)?);
        send_wrapper::SendWrapper::new(async move {
            let resp = builder.send().await.map_err(|e| failed(e.to_string()))?;
            let status = resp.status();
            let bytes = resp.bytes().await.map_err(|e| failed(e.to_string()))?;
            if status.is_success() {
                Ok(bytes)
            } else {
                Err(TransportError {
                    status: Some(status.as_u16()),
                    message: format!("HTTP {status}: {}", String::from_utf8_lossy(&bytes)),
                })
            }
        })
        .await
    }
}

/// A cookie-authed route: escrow and enrollment.
pub(crate) trait HubRequest {
    type Response;
    /// Build the route: path + method + body. Auth is applied by [`call`].
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder;
    /// Decode the 2xx response body.
    fn decode(bytes: Bytes) -> Result<Self::Response, String>;
}

pub(crate) async fn call<R: HubRequest>(
    base: &Url,
    client: &Client,
    req: R,
) -> Result<R::Response, String> {
    let builder = req
        .build_request(base, client)
        .fetch_credentials_same_origin();
    let bytes = send_wrapper::SendWrapper::new(async move {
        let resp = builder.send().await.map_err(|e| e.to_string())?;
        let status = resp.status();
        let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
        if status.is_success() {
            Ok(bytes)
        } else {
            Err(format!(
                "HTTP {status}: {}",
                String::from_utf8_lossy(&bytes)
            ))
        }
    })
    .await?;
    R::decode(bytes)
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
