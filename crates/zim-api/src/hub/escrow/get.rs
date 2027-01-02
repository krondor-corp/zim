//! `GET /api/v0/escrow?did=…` — fetch one wrapped key.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use zim_did::DidUrl;

use super::EscrowBlob;
use crate::ApiRequest;

/// `404` when nothing is escrowed under `did`, or it is not the
/// caller's. **Hub route to mirror:** `GET /api/v0/escrow`
/// (RequireBootstrap).
pub struct GetEscrowRequest {
    pub did: DidUrl,
}

impl ApiRequest for GetEscrowRequest {
    type Response = EscrowBlob;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        let mut url = base.join("/api/v0/escrow").expect("static path");
        url.query_pairs_mut()
            .append_pair("did", &self.did.to_string());
        http.get(url)
    }
}
