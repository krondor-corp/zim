//! `GET /api/v0/escrow/list` — the caller's escrowed keys.

use reqwest::{Client as HttpClient, RequestBuilder, Url};

use super::EscrowListItem;
use crate::ApiRequest;

/// DIDs and timestamps only, never the wrapped blobs in bulk. **Hub
/// route to mirror:** `GET /api/v0/escrow/list` (RequireBootstrap).
pub struct ListEscrowRequest;

impl ApiRequest for ListEscrowRequest {
    type Response = Vec<EscrowListItem>;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.get(base.join("/api/v0/escrow/list").expect("static path"))
    }
}
