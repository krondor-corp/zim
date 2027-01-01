//! `PUT /api/v0/escrow` — store a passphrase-wrapped key.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_did::DidUrl;

use super::Kdf;
use crate::hub::wire;
use crate::ApiRequest;

/// The JSON body. First write wins: a DID already escrowed is `409`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutEscrowBody {
    /// The key's DID URL: `did:web:<host>:u:<user>#<device>`.
    pub did: DidUrl,
    /// The KDF salt (unpadded base64url on the wire).
    #[serde(with = "wire::bytes_b64url")]
    pub salt: Vec<u8>,
    pub kdf: Kdf,
    /// The wrapped secret (unpadded base64url on the wire).
    #[serde(with = "wire::bytes_b64url")]
    pub wrapped_secret: Vec<u8>,
}

/// Replies `201` with no body. **Hub route to mirror:**
/// `PUT /api/v0/escrow` (RequireBootstrap).
pub struct PutEscrowRequest(pub PutEscrowBody);

impl ApiRequest for PutEscrowRequest {
    type Response = ();
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.put(base.join("/api/v0/escrow").expect("static path"))
            .json(&self.0)
    }
}
