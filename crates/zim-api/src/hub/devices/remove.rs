//! `DELETE /api/v0/devices/{pubkey}` — unenroll a device.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use zim_crypto::PublicKey;

use crate::ApiRequest;

/// Replies 204, so the response is `()`. **Hub route to mirror:**
/// `DELETE /api/v0/devices/:pubkey` (RequireUser).
pub struct RemoveDeviceRequest {
    /// The device's ed25519 public key; lowercase hex in the path.
    pub pubkey: PublicKey,
}

impl ApiRequest for RemoveDeviceRequest {
    type Response = ();
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.delete(
            base.join(&format!("/api/v0/devices/{}", self.pubkey.to_hex()))
                .expect("pubkey is hex"),
        )
    }
}
