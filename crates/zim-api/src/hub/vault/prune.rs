//! `POST /api/v0/vaults/{vault_id}/prune` — stop serving the caller
//! entries it found invalid.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::linked_data::Link;
use zim_core::vault::VaultId;

use crate::ApiRequest;

/// The most links one prune may name.
pub const MAX_PRUNE_LINKS: usize = 1024;

/// The JSON body — `vault_id` rides in the path, not here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PruneBody {
    pub links: Vec<Link>,
}

/// Replies 204. **Hub route to mirror:**
/// `POST /api/v0/vaults/:vault_id/prune` (RequireUser).
///
/// A prune is the caller's own verdict. The hub hides the entries from
/// the caller's account (and from the gateway, for a vault that account
/// publishes) and from no one else: it cannot check the claim.
pub struct PruneRequest {
    pub vault_id: VaultId,
    pub links: Vec<Link>,
}

impl ApiRequest for PruneRequest {
    type Response = ();
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.post(
            base.join(&format!("/api/v0/vaults/{}/prune", self.vault_id))
                .expect("vault id is hex"),
        )
        .json(&PruneBody { links: self.links })
    }
}
