//! The browser's two ways into the hub HTTP API, because the hub's
//! `RequireUser` accepts either auth:
//!
//! - [`SdkTransport`] — the vault and account routes, as the web key: a
//!   short-lived EdDSA JWT minted from the session key per request. It
//!   is the browser's [`Transport`] under `zim_api::hub::web_key`, which
//!   owns those routes and everything done with them.
//! - [`HubClient`] — escrow and device enrollment, on the browser
//!   session cookie (sent same-origin), where the key isn't a peer yet.
//!   It sends `zim_api`'s own request types through `zim_api::Client`.
//!
//! reqwest's wasm client is `fetch`-backed and `!Send`, so the
//! [`Transport`] exchange runs inside a `SendWrapper` to keep the outer
//! future `Send`.

use async_trait::async_trait;
use bytes::Bytes;
use reqwest::Client;
use url::Url;
use zim_api::hub::web_key::{Route, Transport, TransportError};

use crate::SESSION_KEY;

mod client;
mod did;

pub use client::{HubClient, LocalKey};
pub(crate) use did::{resolve_hub, resolve_user_members};

// ---------------------------------------------------------------------------
// Auth + dispatch.
// ---------------------------------------------------------------------------

/// Mint an EdDSA JWT for `base` (the audience) from the loaded session
/// key: the same minter the daemons use, on the browser's clock.
fn mint_jwt(base: &Url) -> Result<String, String> {
    SESSION_KEY.with(|cell| {
        let borrow = cell.borrow();
        let sk = borrow.as_ref().ok_or("no session key loaded")?;
        let now = (js_sys::Date::now() / 1000.0) as i64;
        Ok(zim_api::hub::jwt::mint_at_time(sk, base.as_str(), now))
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
