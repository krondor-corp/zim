//! Escrow + device enrollment routes (Cookie), and the slices of their
//! wire types this SDK reads.

use bytes::Bytes;
use reqwest::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use url::Url;

use super::{from_json, no_body, route, Auth, HubRequest};

/// `PUT /api/v0/escrow` — store the passphrase-wrapped device key.
#[derive(Serialize)]
pub(super) struct PutEscrow {
    pub(super) did: String,
    pub(super) salt: String,
    pub(super) kdf: String,
    pub(super) wrapped_secret: String,
    pub(super) created_at: String,
}
impl HubRequest for PutEscrow {
    type Response = ();
    const AUTH: Auth = Auth::Cookie;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        client.put(route(base, "/api/v0/escrow")).json(&self)
    }
    fn decode(bytes: Bytes) -> Result<(), String> {
        no_body(bytes)
    }
}

/// `GET /api/v0/devices/enroll-challenge` — issue a possession-proof challenge.
pub(super) struct GetEnrollChallenge;
impl HubRequest for GetEnrollChallenge {
    type Response = ChallengeResponse;
    const AUTH: Auth = Auth::Cookie;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        client.get(route(base, "/api/v0/devices/enroll-challenge"))
    }
    fn decode(bytes: Bytes) -> Result<ChallengeResponse, String> {
        from_json(bytes)
    }
}

/// `POST /api/v0/devices/self` — enroll this key with a signed challenge.
#[derive(Serialize)]
pub(super) struct SelfEnroll {
    pub(super) pubkey: String,
    pub(super) label: String,
    pub(super) kind: String,
    pub(super) challenge: String,
    pub(super) signature: String,
    /// The key's signed X-Wing public key (`Signed<KemPublicKey>` text form).
    pub(super) kem_key: String,
}
impl HubRequest for SelfEnroll {
    type Response = ();
    const AUTH: Auth = Auth::Cookie;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        client.post(route(base, "/api/v0/devices/self")).json(&self)
    }
    fn decode(bytes: Bytes) -> Result<(), String> {
        no_body(bytes)
    }
}

/// `GET /api/v0/escrow/list` — this user's escrowed key fragments.
pub(super) struct GetEscrowList;
impl HubRequest for GetEscrowList {
    type Response = Vec<EscrowListItem>;
    const AUTH: Auth = Auth::Cookie;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        client.get(route(base, "/api/v0/escrow/list"))
    }
    fn decode(bytes: Bytes) -> Result<Vec<EscrowListItem>, String> {
        from_json(bytes)
    }
}

/// `GET /api/v0/escrow?did=…` — the wrapped blob for one fragment.
pub(super) struct GetEscrow {
    pub(super) did: String,
}
impl HubRequest for GetEscrow {
    type Response = EscrowBlob;
    const AUTH: Auth = Auth::Cookie;
    fn build_request(self, base: &Url, client: &Client) -> RequestBuilder {
        let mut url = route(base, "/api/v0/escrow");
        url.query_pairs_mut().append_pair("did", &self.did);
        client.get(url)
    }
    fn decode(bytes: Bytes) -> Result<EscrowBlob, String> {
        from_json(bytes)
    }
}

// ---------------------------------------------------------------------------
// Wire types. Mirror the axum handlers' request/response structs.
// ---------------------------------------------------------------------------

/// `api::v0::devices::ChallengeResponse`.
#[derive(Deserialize)]
pub(super) struct ChallengeResponse {
    pub(super) challenge: String,
}

/// `api::v0::escrow::EscrowListItem` (only the field we use).
#[derive(Deserialize)]
pub(super) struct EscrowListItem {
    pub(super) did: String,
}

/// `api::v0::escrow::EscrowBlob` (only the fields we use; serde drops the rest).
#[derive(Deserialize)]
pub(super) struct EscrowBlob {
    pub(super) salt: String,
    pub(super) wrapped_secret: String,
}
