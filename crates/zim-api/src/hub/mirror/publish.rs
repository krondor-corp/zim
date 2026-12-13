//! `PUT /api/v0/vaults/{vault_id}/mirror` — publish the vault with a
//! detached share sealed to the hub.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::vault::VaultId;
use zim_crypto::SealedShare;

use crate::ApiRequest;

/// The JSON body — `vault_id` rides in the path, not here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishBody {
    /// The vault's root state sealed to the hub's key.
    pub share: SealedShare,
}

/// Replies 204. **Hub route to mirror:** `PUT /api/v0/vaults/:vault_id/mirror`
/// (RequireUser). Publishing again replaces the caller's previous grant.
pub struct PublishRequest {
    pub vault_id: VaultId,
    pub share: SealedShare,
}

impl ApiRequest for PublishRequest {
    type Response = ();
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.put(super::route(base, self.vault_id))
            .json(&PublishBody { share: self.share })
    }
}
