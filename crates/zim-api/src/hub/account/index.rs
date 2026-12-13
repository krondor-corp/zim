//! `GET` / `PUT /api/v0/index` — the caller's encrypted account index.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};

use crate::ApiRequest;

/// The largest index the hub stores.
pub const MAX_INDEX_BYTES: usize = 1024 * 1024;

/// The stored index. `blob` is base64url ciphertext only the account's
/// web key opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexResponse {
    pub version: u64,
    pub blob: String,
}

/// **Hub route to mirror:** `GET /api/v0/index` (RequireUser). 404 when
/// the account has never stored one.
pub struct IndexRequest;

impl ApiRequest for IndexRequest {
    type Response = IndexResponse;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.get(base.join("/api/v0/index").expect("static path"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreIndexBody {
    /// The version this write replaces; 0 when none is stored.
    pub replaces: u64,
    pub blob: String,
}

/// Replies 204. **Hub route to mirror:** `PUT /api/v0/index`
/// (RequireUser). 409 when the stored version is not `replaces`:
/// another session wrote first; reload and retry.
pub struct StoreIndexRequest {
    pub replaces: u64,
    pub blob: String,
}

impl ApiRequest for StoreIndexRequest {
    type Response = ();
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.put(base.join("/api/v0/index").expect("static path"))
            .json(&StoreIndexBody {
                replaces: self.replaces,
                blob: self.blob,
            })
    }
}
