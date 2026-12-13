//! `POST /api/v0/auth/device-code/poll` — the daemon's signed poll,
//! which enrolls it once the user has approved the code.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_crypto::{KemPublicKey, PublicKey, Signature, Signed};

use crate::hub::wire;
use crate::ApiRequest;

/// `poll` body: the code, plus what enrolls the daemon. Both proofs
/// ride every poll, so the one that lands after approval enrolls.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCodePollBody {
    pub code: String,
    /// The ed25519 signature over `code_bytes || pubkey_bytes` (128-char
    /// lowercase hex on the wire): proof the poller holds the key it
    /// committed to at `start`.
    #[serde(with = "wire::signature_hex")]
    pub signature: Signature,
    /// The daemon's X-Wing public key signed by its identity key, in
    /// its text form.
    pub kem_key: Signed<KemPublicKey>,
}

/// `poll` `200` reply: the daemon is enrolled.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCodePollOk {
    pub ok: bool,
    /// Echoes the pubkey that was enrolled, so the daemon can confirm the
    /// hub agrees on identity before persisting a session.
    #[serde(with = "wire::pubkey_hex")]
    pub pubkey: PublicKey,
}

/// **Hub route to mirror:** `POST /api/v0/auth/device-code/poll`
/// (public; the signature is the auth). See the module docs for why
/// callers usually match the status themselves.
pub struct DeviceCodePollRequest {
    pub code: String,
    pub signature: Signature,
    pub kem_key: Signed<KemPublicKey>,
}

impl ApiRequest for DeviceCodePollRequest {
    type Response = DeviceCodePollOk;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.post(
            base.join("/api/v0/auth/device-code/poll")
                .expect("static path"),
        )
        .json(&DeviceCodePollBody {
            code: self.code,
            signature: self.signature,
            kem_key: self.kem_key,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zim_crypto::PrivateKey;

    use super::*;

    #[test]
    fn alices_poll_reads_as_hex_and_text_on_the_wire() {
        let alice = PrivateKey::generate();
        let signature = alice.sign(b"ABCD-EFGH");

        // Alice's daemon polls.
        let body = DeviceCodePollBody {
            code: "ABCD-EFGH".into(),
            signature,
            kem_key: alice.signed_kem_key(),
        };
        let wire = serde_json::to_value(&body).unwrap();

        // The JSON is flat and readable: a hex signature, the KEM key's
        // text form.
        assert_eq!(
            wire,
            json!({
                "code": "ABCD-EFGH",
                "signature": hex::encode(signature.to_bytes()),
                "kem_key": alice.signed_kem_key().to_string(),
            })
        );

        // ...and the hub reads back exactly what she sent.
        let back: DeviceCodePollBody = serde_json::from_value(wire).unwrap();
        assert_eq!(back.signature, signature);
        assert!(back.kem_key.verify(&alice.public()).is_ok());
    }

    #[test]
    fn mallory_cannot_poll_without_both_proofs_or_with_a_malformed_one() {
        let mallory = PrivateKey::generate();
        let sig = hex::encode(mallory.sign(b"x").to_bytes());
        let kem = mallory.signed_kem_key().to_string();

        // A bare status check, a proof with no KEM key, and the reverse.
        let bare = json!({"code": "X"});
        let no_kem = json!({"code": "X", "signature": sig});
        let no_sig = json!({"code": "X", "kem_key": kem});
        assert!(serde_json::from_value::<DeviceCodePollBody>(bare).is_err());
        assert!(serde_json::from_value::<DeviceCodePollBody>(no_kem).is_err());
        assert!(serde_json::from_value::<DeviceCodePollBody>(no_sig).is_err());

        // A signature that is not 64 bytes of hex.
        let short = json!({"code": "X", "signature": "abcd", "kem_key": kem});
        assert!(serde_json::from_value::<DeviceCodePollBody>(short).is_err());
    }
}
