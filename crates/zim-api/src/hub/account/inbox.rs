//! `/api/v0/inbox` — invites sealed to an account's web key.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_crypto::PublicKey;

use crate::ApiRequest;

/// The largest invite the hub stores.
pub const MAX_INVITE_BYTES: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InviteBody {
    /// base64url of a `zim_core::account::Invite` sealed to the
    /// recipient's key agreement key.
    pub blob: String,
}

/// Replies 204. **Hub route to mirror:** `POST /api/v0/inbox/:pubkey`
/// (RequireUser): drop an invite for the account whose web key is
/// `recipient`. 404 when `recipient` is not a web key enrolled here.
pub struct InviteRequest {
    pub recipient: PublicKey,
    pub blob: String,
}

impl ApiRequest for InviteRequest {
    type Response = ();
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.post(
            base.join(&format!("/api/v0/inbox/{}", self.recipient.to_hex()))
                .expect("key is hex"),
        )
        .json(&InviteBody { blob: self.blob })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxItem {
    pub id: String,
    pub blob: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxResponse {
    pub invites: Vec<InboxItem>,
}

/// **Hub route to mirror:** `GET /api/v0/inbox` (RequireUser): the
/// caller's invites, oldest first.
pub struct InboxRequest;

impl ApiRequest for InboxRequest {
    type Response = InboxResponse;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.get(base.join("/api/v0/inbox").expect("static path"))
    }
}

/// Replies 204. **Hub route to mirror:** `DELETE /api/v0/inbox/:id`
/// (RequireUser): drop one of the caller's invites. Unknown ids are
/// ignored.
pub struct DismissInviteRequest {
    pub id: String,
}

impl ApiRequest for DismissInviteRequest {
    type Response = ();
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        // Ids are hub-minted UUIDs; anything else cannot match a row.
        let mut url = base.join("/api/v0/inbox/").expect("static path");
        url.path_segments_mut()
            .expect("http url")
            .pop_if_empty()
            .push(&self.id);
        http.delete(url)
    }
}
