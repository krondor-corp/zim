//! `GET|PUT|DELETE /api/v0/vaults/{vault_id}/mirror` — whether you publish
//! a vault through the hub's public gateway, publish it, or stop.
//!
//! Publishing hands the hub a read capability: a
//! [`Share`](zim_core::fs::Share) sealed to the hub's key that stays *off*
//! the manifest (`Vault::detached_share`). The hub can read every version
//! from there on and serve it at `/gw/{vault_id}/…`, yet it never joins
//! the share set, so it can't author a version anyone accepts.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::fs::Share;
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
        http.get(mirror_url(base, self.vault_id))
    }
}

/// The JSON body — `vault_id` rides in the path, not here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishBody {
    /// The vault's root state sealed to the hub's key.
    pub share: Share,
}

/// Replies 204. **Hub route to mirror:** `PUT /api/v0/vaults/:vault_id/mirror`
/// (RequireUser). Publishing again replaces the caller's previous grant.
pub struct PublishRequest {
    pub vault_id: VaultId,
    pub share: Share,
}

impl ApiRequest for PublishRequest {
    type Response = ();
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.put(mirror_url(base, self.vault_id))
            .json(&PublishBody { share: self.share })
    }
}

/// Replies 204. **Hub route to mirror:** `DELETE /api/v0/vaults/:vault_id/mirror`
/// (RequireUser). Drops the caller's grant; the gateway stops serving the
/// vault once no grant remains.
pub struct UnpublishRequest {
    pub vault_id: VaultId,
}

impl ApiRequest for UnpublishRequest {
    type Response = ();
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.delete(mirror_url(base, self.vault_id))
    }
}

fn mirror_url(base: &Url, vault_id: VaultId) -> Url {
    base.join(&format!("/api/v0/vaults/{vault_id}/mirror"))
        .expect("vault id is hex")
}
