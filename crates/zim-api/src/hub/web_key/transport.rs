//! How the web-key client reaches the hub.
//!
//! The stores in this module say *what* to ask; a [`Transport`] says
//! *how*: it attaches the caller's auth and runs the exchange. The
//! browser's is `fetch` with a per-call JWT (in `zim-hub-wasm`); the
//! native one is [`BearerTransport`].

use std::fmt::Debug;

use async_trait::async_trait;
use bytes::Bytes;
use reqwest::{Client as HttpClient, RequestBuilder, Url};

use crate::ApiRequest;

/// Something that builds one HTTP request: every [`ApiRequest`], and
/// the routes whose replies are not JSON.
pub trait Route: Send + 'static {
    fn build(self, base: &Url, http: &HttpClient) -> RequestBuilder;
}

impl<R: ApiRequest + Send + 'static> Route for R {
    fn build(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        self.build_request(base, http)
    }
}

/// A request that did not come back 2xx, or did not come back at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct TransportError {
    /// The HTTP status when the hub answered; `None` when it did not.
    pub status: Option<u16>,
    pub message: String,
}

impl TransportError {
    pub fn is_not_found(&self) -> bool {
        self.status == Some(404)
    }

    pub fn is_conflict(&self) -> bool {
        self.status == Some(409)
    }

    pub(crate) fn decode(e: impl std::fmt::Display) -> Self {
        Self {
            status: None,
            message: format!("decode response: {e}"),
        }
    }
}

#[async_trait]
pub trait Transport: Clone + Debug + Send + Sync + 'static {
    /// Send `route` as the web key and return the body of a 2xx reply.
    async fn send<R: Route>(&self, route: R) -> Result<Bytes, TransportError>;
}

/// Send `req` and decode its typed JSON reply. An empty body decodes
/// as `null`, so `Response = ()` works for 204s.
pub async fn call<T: Transport, R: ApiRequest + Send + 'static>(
    transport: &T,
    req: R,
) -> Result<R::Response, TransportError> {
    let body = transport.send(req).await?;
    let body: &[u8] = if body.is_empty() { b"null" } else { &body };
    serde_json::from_slice(body).map_err(TransportError::decode)
}

/// The native transport: a bearer JWT minted from the key for every
/// request, so a long-lived handle never carries a stale token.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub struct BearerTransport {
    base: Url,
    http: HttpClient,
    key: zim_crypto::PrivateKey,
}

#[cfg(not(target_arch = "wasm32"))]
impl BearerTransport {
    pub fn new(base: Url, key: zim_crypto::PrivateKey) -> Self {
        Self {
            base,
            http: HttpClient::new(),
            key,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Debug for BearerTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BearerTransport")
            .field("base", &self.base.as_str())
            .finish_non_exhaustive()
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[async_trait]
impl Transport for BearerTransport {
    async fn send<R: Route>(&self, route: R) -> Result<Bytes, TransportError> {
        let failed = |e: reqwest::Error| TransportError {
            status: None,
            message: e.to_string(),
        };
        let token = crate::hub::jwt::mint(&self.key, self.base.as_str().trim_end_matches('/'));
        let response = route
            .build(&self.base, &self.http)
            .bearer_auth(token)
            .send()
            .await
            .map_err(failed)?;
        let status = response.status();
        let body = response.bytes().await.map_err(failed)?;
        if status.is_success() {
            Ok(body)
        } else {
            Err(TransportError {
                status: Some(status.as_u16()),
                message: format!("HTTP {status}: {}", String::from_utf8_lossy(&body)),
            })
        }
    }
}
