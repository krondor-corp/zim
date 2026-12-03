//! [`HubClient`] — the JS-facing SDK over the request layer — and
//! [`LocalKey`].

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use reqwest::Client;
use url::Url;
use wasm_bindgen::prelude::*;

use super::escrow::{GetEnrollChallenge, GetEscrow, GetEscrowList, PutEscrow, SelfEnroll};
use super::{call, KDF_LABEL};

#[wasm_bindgen]
pub struct HubClient {
    base: Url,
    client: Client,
}

#[wasm_bindgen]
impl HubClient {
    #[wasm_bindgen(constructor)]
    pub fn new(hub_base: String) -> Result<HubClient, JsError> {
        let base = hub_base
            .parse()
            .map_err(|e| JsError::new(&format!("invalid hub url: {e}")))?;
        Ok(Self {
            base,
            client: Client::new(),
        })
    }

    /// Enroll this browser as a device — all crypto + HTTP in WASM. Generates
    /// an ed25519 key, wraps the secret under `passphrase` (Argon2id +
    /// ChaCha20-Poly1305), escrows the wrapped blob, then proves possession
    /// against a fresh challenge. Returns the bits JS persists locally (the
    /// unlocked seed for the tab cache + the encrypted blob for IndexedDB).
    pub async fn enroll_browser_device(
        &self,
        did_fragment: String,
        passphrase: String,
    ) -> Result<LocalKey, JsError> {
        // 1. Fresh key into the session.
        let pubkey_hex = hex::encode(crate::generate_key());

        // 2. Wrap it under the passphrase.
        let blob = crate::encrypt_key_blob(&passphrase)?;
        let salt = blob.salt();
        let wrapped = blob.encrypted_blob();

        // 3. Escrow the wrapped blob (cookie-authed — key isn't a peer yet).
        call(
            &self.base,
            &self.client,
            PutEscrow {
                did: did_fragment.clone(),
                salt: B64.encode(&salt),
                kdf: KDF_LABEL.to_string(),
                wrapped_secret: B64.encode(&wrapped),
                created_at: String::new(),
            },
        )
        .await
        .map_err(|e| JsError::new(&e))?;

        // 4. Possession proof: challenge → sign `challenge || pubkey`.
        let challenge = call(&self.base, &self.client, GetEnrollChallenge)
            .await
            .map_err(|e| JsError::new(&e))?
            .challenge;
        let signature = crate::sign_enroll_challenge(&challenge)?;

        // 5. Enroll.
        call(
            &self.base,
            &self.client,
            SelfEnroll {
                pubkey: pubkey_hex,
                label: String::new(), // web key = account master identity, no label
                kind: "web".to_string(),
                challenge,
                signature,
                kem_key: crate::session_signed_kem_key()?,
            },
        )
        .await
        .map_err(|e| JsError::new(&e))?;

        Ok(LocalKey {
            did: did_fragment,
            seed_hex: crate::session_seed_hex()?,
            salt,
            wrapped,
        })
    }

    /// Recover the device key on a fresh browser: fetch the escrowed blob,
    /// unwrap it under `passphrase` (loading the secret into the session),
    /// and hand back the bits to persist locally. Mirrors enrollment's
    /// return so the caller caches the same way.
    pub async fn unlock_from_escrow(&self, passphrase: String) -> Result<LocalKey, JsError> {
        let did = call(&self.base, &self.client, GetEscrowList)
            .await
            .map_err(|e| JsError::new(&e))?
            .into_iter()
            .next()
            .map(|item| item.did)
            .ok_or_else(|| JsError::new("no escrowed key for this account"))?;

        let blob = call(&self.base, &self.client, GetEscrow { did: did.clone() })
            .await
            .map_err(|e| JsError::new(&e))?;
        let salt = B64
            .decode(&blob.salt)
            .map_err(|e| JsError::new(&format!("bad salt: {e}")))?;
        let wrapped = B64
            .decode(&blob.wrapped_secret)
            .map_err(|e| JsError::new(&format!("bad wrapped_secret: {e}")))?;

        // Loads the recovered secret into SESSION_KEY (or errors on a bad
        // passphrase / corrupt blob).
        crate::unlock_key_blob(&wrapped, &salt, &passphrase)?;

        Ok(LocalKey {
            did,
            seed_hex: crate::session_seed_hex()?,
            salt,
            wrapped,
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
