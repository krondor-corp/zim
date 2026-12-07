//! `POST /api/v0/auth/device-code/{start,poll}` — the daemon side of the
//! device-code pairing flow.
//!
//! The daemon commits to its pubkey at `start`, the user approves the
//! returned code on the hub's `/auth/device` page, and the daemon's
//! signed `poll` *is* the enrollment. See the hub handler
//! (`zim-hub/src/http/api/v0/auth.rs`) for the full sequence.
//!
//! `poll` answers with its status code, not just its body: `200` +
//! [`DeviceCodePollOk`] once enrolled, `202` while pending approval, `410`
//! once the code is gone or expired. Callers that need the pending/gone
//! distinction send [`DeviceCodePollRequest::build_request`] themselves
//! and match on the status instead of going through
//! [`Client::call`](crate::Client::call), which treats any 2xx as a
//! decodable body.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};

use zim_crypto::{KemPublicKey, PublicKey, Signature, Signed};

use crate::hub::wire;
use crate::ApiRequest;

/// `start` body: the pubkey the daemon commits to, plus a display label.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCodeStartBody {
    /// The daemon's ed25519 public key (64-char lowercase hex on the
    /// wire). The approve page renders it so the user can match it
    /// against what the daemon shows, and the poll signature has a
    /// fixed target.
    #[serde(with = "wire::pubkey_hex")]
    pub pubkey: PublicKey,
    /// Free-form display label for the device, shown on the approve page
    /// next to the pubkey. Hostname is a good default.
    #[serde(default)]
    pub label: String,
}

/// `start` reply: what the user needs to approve the pairing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCodeStart {
    /// 9-char human-typable code (`ABCD-EFGH`), shown to the user to
    /// verify on the approve page.
    pub code: String,
    /// Full URL of the hub's approve page for this code.
    pub verification_url: String,
    pub expires_at: String,
    /// Suggested poll interval. The hub doesn't rate limit today, but
    /// daemons should still honour it.
    pub poll_interval_secs: u64,
}

/// **Hub route to mirror:** `POST /api/v0/auth/device-code/start`
/// (public).
pub struct DeviceCodeStartRequest {
    pub pubkey: PublicKey,
    pub label: String,
}

impl ApiRequest for DeviceCodeStartRequest {
    type Response = DeviceCodeStart;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.post(
            base.join("/api/v0/auth/device-code/start")
                .expect("static path"),
        )
        .json(&DeviceCodeStartBody {
            pubkey: self.pubkey,
            label: self.label,
        })
    }
}

/// `poll` body: the code, plus what enrolls the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCodePollBody {
    pub code: String,
    /// When omitted the poll is a status check only (`202` / `410`) and
    /// never enrolls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enroll: Option<Enrollment>,
}

/// What an enrolling poll carries. The two travel together: a
/// possession proof without a KEM key (or the reverse) enrolls nothing,
/// so the wire cannot express it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Enrollment {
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
    pub enroll: Option<Enrollment>,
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
            enroll: self.enroll,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zim_crypto::PrivateKey;

    use super::*;

    #[test]
    fn alices_enrolling_poll_reads_as_hex_and_text_on_the_wire() {
        let alice = PrivateKey::generate();
        let signature = alice.sign(b"ABCD-EFGH");

        // Alice's daemon polls to enroll.
        let body = DeviceCodePollBody {
            code: "ABCD-EFGH".into(),
            enroll: Some(Enrollment {
                signature,
                kem_key: alice.signed_kem_key(),
            }),
        };
        let wire = serde_json::to_value(&body).unwrap();

        // The JSON is readable: a hex signature, the KEM key's text form.
        assert_eq!(
            wire["enroll"]["signature"],
            json!(hex::encode(signature.to_bytes()))
        );
        assert_eq!(
            wire["enroll"]["kem_key"],
            json!(alice.signed_kem_key().to_string())
        );

        // ...and the hub reads back exactly what she sent.
        let back: DeviceCodePollBody = serde_json::from_value(wire).unwrap();
        let enroll = back.enroll.unwrap();
        assert_eq!(enroll.signature, signature);
        assert!(enroll.kem_key.verify(&alice.public()).is_ok());
    }

    #[test]
    fn a_status_check_carries_no_enrollment() {
        let body = DeviceCodePollBody {
            code: "ABCD-EFGH".into(),
            enroll: None,
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            json!({"code": "ABCD-EFGH"})
        );
        let back: DeviceCodePollBody = serde_json::from_value(json!({"code": "X"})).unwrap();
        assert!(back.enroll.is_none());
    }

    #[test]
    fn mallory_cannot_send_half_an_enrollment_or_a_malformed_one() {
        let mallory = PrivateKey::generate();
        let sig = hex::encode(mallory.sign(b"x").to_bytes());
        let kem = mallory.signed_kem_key().to_string();

        // A possession proof with no KEM key, and the reverse.
        let no_kem = json!({"code": "X", "enroll": {"signature": sig}});
        let no_sig = json!({"code": "X", "enroll": {"kem_key": kem}});
        assert!(serde_json::from_value::<DeviceCodePollBody>(no_kem).is_err());
        assert!(serde_json::from_value::<DeviceCodePollBody>(no_sig).is_err());

        // A signature that is not 64 bytes of hex.
        let short = json!({"code": "X", "enroll": {"signature": "abcd", "kem_key": kem}});
        assert!(serde_json::from_value::<DeviceCodePollBody>(short).is_err());

        // A start that commits to something that is not a key.
        let bad_key = json!({"pubkey": "nope", "label": ""});
        assert!(serde_json::from_value::<DeviceCodeStartBody>(bad_key).is_err());
    }
}
