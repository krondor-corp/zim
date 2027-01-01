//! [`HubClient`] — the JS-facing SDK over the escrow and enrollment
//! routes (cookie- or bootstrap-token-authed) — and [`LocalKey`].

use url::Url;
use wasm_bindgen::prelude::*;
use zim_api::hub::{
    EnrollChallengeRequest, GetEscrowRequest, Kdf, ListEscrowRequest, PutEscrowBody,
    PutEscrowRequest, SelfEnrollRequest,
};
use zim_api::Client;
use zim_did::DidUrl;

/// Escrow and device enrollment against one hub, as the signed-in
/// browser session. The requests are `zim_api`'s own; the session
/// cookie rides along because `fetch` sends it to the page's own
/// origin — or, for a hub on another origin, a bootstrap token does
/// ([`HubClient::with_bootstrap`]). The key it enrolls or unlocks is
/// held in the keyring as that hub's web key.
#[wasm_bindgen]
pub struct HubClient {
    base: Url,
    client: Client,
}

fn js_err(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

#[wasm_bindgen]
impl HubClient {
    #[wasm_bindgen(constructor)]
    pub fn new(hub_base: String) -> Result<HubClient, JsError> {
        let base: Url = hub_base
            .parse()
            .map_err(|e| JsError::new(&format!("invalid hub url: {e}")))?;
        Ok(Self {
            client: Client::new(&base).map_err(js_err)?,
            base,
        })
    }

    /// This client, sending `Authorization: Bearer <token>` on its escrow
    /// and enroll calls in place of relying on the session cookie.
    pub fn with_bootstrap(&self, token: String) -> Result<HubClient, JsError> {
        Ok(Self {
            client: Client::with_bearer(&self.base, &token).map_err(js_err)?,
            base: self.base.clone(),
        })
    }

    /// Enroll this browser as a device — all crypto + HTTP in WASM. Generates
    /// an ed25519 key, wraps the secret under `passphrase` (Argon2id +
    /// ChaCha20-Poly1305), escrows the wrapped blob, then proves possession
    /// against a fresh challenge. Returns the bits JS persists locally (the
    /// unlocked seed for the tab cache + the encrypted blob for IndexedDB).
    ///
    /// `did` is the key's DID URL: `did:web:<host>:u:<user>#<device>`.
    pub async fn enroll_browser_device(
        &self,
        did: String,
        passphrase: String,
    ) -> Result<LocalKey, JsError> {
        let did: DidUrl = did
            .parse()
            .map_err(|e| JsError::new(&format!("invalid key DID `{did}`: {e}")))?;

        let hub = self.base.as_str();

        // 1. Fresh key into the keyring, as this hub's.
        crate::generate_key(hub)?;

        // 2. Wrap it under the passphrase.
        let blob = crate::encrypt_key_blob(hub, &passphrase)?;
        let salt = blob.salt();
        let wrapped = blob.encrypted_blob();

        // 3. Escrow the wrapped blob (cookie- or bootstrap-authed — the key
        //    isn't a peer yet).
        self.client
            .call(PutEscrowRequest(PutEscrowBody {
                did: did.clone(),
                salt: salt.clone(),
                kdf: Kdf::Argon2idChaCha20Poly1305,
                wrapped_secret: wrapped.clone(),
            }))
            .await
            .map_err(js_err)?;

        // 4. Possession proof: challenge → sign `challenge || pubkey`.
        let challenge = self
            .client
            .call(EnrollChallengeRequest)
            .await
            .map_err(js_err)?
            .challenge;

        // 5. Enroll.
        self.client
            .call(SelfEnrollRequest(crate::session_web_enrollment(
                hub, challenge,
            )?))
            .await
            .map_err(js_err)?;

        Ok(LocalKey {
            did: did.to_string(),
            seed_hex: crate::session_seed_hex(hub)?,
            salt,
            wrapped,
        })
    }

    /// Recover the device key on a fresh browser: fetch the escrowed blob,
    /// unwrap it under `passphrase` (loading the secret into the keyring as
    /// this hub's web key),
    /// and hand back the bits to persist locally. Mirrors enrollment's
    /// return so the caller caches the same way.
    pub async fn unlock_from_escrow(&self, passphrase: String) -> Result<LocalKey, JsError> {
        let did = self
            .client
            .call(ListEscrowRequest)
            .await
            .map_err(js_err)?
            .into_iter()
            .next()
            .map(|item| item.did)
            .ok_or_else(|| JsError::new("no escrowed key for this account"))?;

        let blob = self
            .client
            .call(GetEscrowRequest { did: did.clone() })
            .await
            .map_err(js_err)?;

        // Loads the recovered secret as this hub's key (or errors on a bad
        // passphrase / corrupt blob). One wrap scheme exists; a second
        // `Kdf` variant makes this match stop compiling.
        match blob.kdf {
            Kdf::Argon2idChaCha20Poly1305 => crate::unlock_key_blob(
                self.base.as_str(),
                &blob.wrapped_secret,
                &blob.salt,
                &passphrase,
            )?,
        }

        Ok(LocalKey {
            did: did.to_string(),
            seed_hex: crate::session_seed_hex(self.base.as_str())?,
            salt: blob.salt,
            wrapped: blob.wrapped_secret,
        })
    }
}

/// The bits a caller persists for a device key: the unlocked seed (tab
/// cache) + the encrypted blob (IndexedDB). Returned by both
/// [`HubClient::enroll_browser_device`] and [`HubClient::unlock_from_escrow`].
#[wasm_bindgen]
pub struct LocalKey {
    did: String,
    seed_hex: String,
    salt: Vec<u8>,
    wrapped: Vec<u8>,
}

#[wasm_bindgen]
impl LocalKey {
    #[wasm_bindgen(getter)]
    pub fn did(&self) -> String {
        self.did.clone()
    }
    /// Hex of the unlocked seed — cache in `sessionStorage` for the tab.
    #[wasm_bindgen(getter)]
    pub fn seed_hex(&self) -> String {
        self.seed_hex.clone()
    }
    /// Argon2 salt — persist with the wrapped blob in IndexedDB.
    #[wasm_bindgen(getter)]
    pub fn salt(&self) -> Vec<u8> {
        self.salt.clone()
    }
    /// Encrypted key blob — persist at rest in IndexedDB.
    #[wasm_bindgen(getter)]
    pub fn wrapped(&self) -> Vec<u8> {
        self.wrapped.clone()
    }
}
