//! `GET /api/v0/vaults/{vault_id}/mirror` — whether you publish the vault.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::vault::VaultId;

use crate::ApiRequest;

/// Replies [`PublicationResponse`]. **Hub route to mirror:**
/// `GET /api/v0/vaults/:vault_id/mirror` (RequireUser).
pub struct PublicationRequest {
    pub vault_id: VaultId,
}

/// Whether the caller holds a grant on the vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicationResponse {
    pub published: bool,
}

impl ApiRequest for PublicationRequest {
    type Response = PublicationResponse;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.get(super::route(base, self.vault_id))
    }
}
