//! `GET /api/v0/vaults/{vault_id}/heads` — every tip the hub holds.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::vault::{Head, VaultId};

use crate::ApiRequest;

/// The vault's tips, greatest (height, link) first, minus those the
/// caller's account pruned. The hub cannot judge them: some may be
/// junk, and the caller resolves the valid head itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadsResponse {
    pub tips: Vec<Head>,
}

/// **Hub route to mirror:** `GET /api/v0/vaults/:vault_id/heads`
/// (RequireUser). 404 when the hub holds nothing for the vault.
pub struct HeadsRequest {
    pub vault_id: VaultId,
}

impl ApiRequest for HeadsRequest {
    type Response = HeadsResponse;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.get(
            base.join(&format!("/api/v0/vaults/{}/heads", self.vault_id))
                .expect("vault id is hex"),
        )
    }
}
