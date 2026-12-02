//! Vault routes (Bearer): blobs, head, log. Mirror `zim_hub::http::api::v0`.

use bytes::Bytes;
use reqwest::{Client, RequestBuilder};
use url::Url;
use zim_api::hub::blob::WriteBlobResponse;
use zim_api::hub::vault::{HeadResponse, LogResponse, WriteHeadBody};
use zim_core::linked_data::Hash;
use zim_core::vault::VaultId;

use super::{from_json, no_body, route, Auth, HubRequest};

/// `GET /api/v0/blob/{hash}` — fetch ciphertext (raw body).
pub(crate) struct GetBlob(pub Hash);
impl HubRequest for GetBlob {
    type Response = Bytes;
    const AUTH: Auth = Auth::Bearer;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        client.get(route(base, &format!("/api/v0/blob/{}", self.0.to_hex())))
    }
    fn decode(bytes: Bytes) -> Result<Bytes, String> {
        Ok(bytes)
    }
}

/// `PUT /api/v0/blob` — store ciphertext, returns its hash.
pub(crate) struct PutBlob(pub Vec<u8>);
impl HubRequest for PutBlob {
    type Response = WriteBlobResponse;
    const AUTH: Auth = Auth::Bearer;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        client.put(route(base, "/api/v0/blob")).body(self.0)
    }
    fn decode(bytes: Bytes) -> Result<WriteBlobResponse, String> {
        from_json(bytes)
    }
}

/// `GET /api/v0/vaults/{id}/head` — current canonical head + height.
pub(crate) struct GetHead(pub VaultId);
impl HubRequest for GetHead {
    type Response = HeadResponse;
    const AUTH: Auth = Auth::Bearer;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        client.get(route(base, &format!("/api/v0/vaults/{}/head", self.0)))
    }
    fn decode(bytes: Bytes) -> Result<HeadResponse, String> {
        from_json(bytes)
    }
}

/// `POST /api/v0/vaults/{id}/head` — advance the head to a new manifest.
pub(crate) struct PostHead {
    pub id: VaultId,
    pub manifest_hash: String,
}
impl HubRequest for PostHead {
    type Response = ();
    const AUTH: Auth = Auth::Bearer;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        client
            .post(route(base, &format!("/api/v0/vaults/{}/head", self.id)))
            .json(&WriteHeadBody {
                manifest_hash: self.manifest_hash,
            })
    }
    fn decode(bytes: Bytes) -> Result<(), String> {
        no_body(bytes)
    }
}

/// `GET /api/v0/vaults/{id}/log?from=&limit=` — paginated chain walk.
pub(crate) struct GetLog {
    pub id: VaultId,
    pub from: u64,
    pub limit: u64,
}
impl HubRequest for GetLog {
    type Response = LogResponse;
    const AUTH: Auth = Auth::Bearer;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        client.get(route(
            base,
            &format!(
                "/api/v0/vaults/{}/log?from={}&limit={}",
                self.id, self.from, self.limit
            ),
        ))
    }
    fn decode(bytes: Bytes) -> Result<LogResponse, String> {
        from_json(bytes)
    }
}
