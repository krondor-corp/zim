//! `DELETE /api/v0/vaults/{vault_id}/mirror` — stop publishing the vault.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use zim_core::vault::VaultId;

use crate::ApiRequest;

/// Replies 204. **Hub route to mirror:** `DELETE /api/v0/vaults/:vault_id/mirror`
/// (RequireUser). Drops the caller's grant; the gateway stops serving the
/// vault once no grant remains.
pub struct UnpublishRequest {
    pub vault_id: VaultId,
}

impl ApiRequest for UnpublishRequest {
    type Response = ();
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.delete(super::route(base, self.vault_id))
    }
}
