//! `POST /api/v0/auth/device-code/start` — the daemon asks for a code
//! and commits to its key.

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_crypto::PublicKey;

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

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zim_crypto::PrivateKey;

    use super::*;

    #[test]
    fn alice_commits_to_her_key_and_mallory_cannot_commit_to_a_non_key() {
        let alice = PrivateKey::generate().public();

        // Alice's daemon starts a pairing: her key reads as hex.
        let body = DeviceCodeStartBody {
            pubkey: alice,
            label: "laptop".into(),
        };
        let wire = serde_json::to_value(&body).unwrap();
        assert_eq!(wire, json!({"pubkey": alice.to_hex(), "label": "laptop"}));
        let back: DeviceCodeStartBody = serde_json::from_value(wire).unwrap();
        assert_eq!(back.pubkey, alice);

        // Mallory's start commits to something that is not a key.
        let bad_key = json!({"pubkey": "nope", "label": ""});
        assert!(serde_json::from_value::<DeviceCodeStartBody>(bad_key).is_err());
    }
}
