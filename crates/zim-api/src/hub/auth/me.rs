//! `GET /api/v0/me` — who's signed in.

use serde::{Deserialize, Serialize};

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use zim_did::Did;

use crate::ApiRequest;

/// The signed-in user, as `GET /api/v0/me` reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Me {
    pub user_id: String,
    pub host: String,
    pub email: String,
    /// The account's `did:web:<host>:u:<user_id>` — the identity the
    /// web/browser key *is* (reached via the hub, not by dialing the
    /// browser). Resolves to `/u/<user_id>/did.json`.
    pub did: Did,
    /// Whether this account has a browser/web key enrolled. The SPA's
    /// web-key gate uses this to choose *create* (onboard) vs *unlock*,
    /// and to ignore a stale tab-cached seed after a hub reset.
    #[serde(default)]
    pub has_web_key: bool,
}

/// **Hub route to mirror:** `GET /api/v0/me` (RequireUser,
/// pre-onboarding — a keyless user can still fetch it to mint their
/// web key).
pub struct MeRequest;

impl ApiRequest for MeRequest {
    type Response = Me;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.get(base.join("/api/v0/me").expect("static path"))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn alices_account_did_is_a_did_and_a_plain_string_on_the_wire() {
        let wire = json!({
            "user_id": "u1", "host": "hub.example.com", "email": "alice@example.com",
            "did": "did:web:hub.example.com:u:u1", "has_web_key": true,
        });

        let me: Me = serde_json::from_value(wire.clone()).unwrap();

        assert_eq!(me.did.to_string(), "did:web:hub.example.com:u:u1");
        assert_eq!(serde_json::to_value(&me).unwrap(), wire);
    }

    #[test]
    fn a_reply_whose_did_is_not_a_did_is_rejected() {
        let wire = json!({
            "user_id": "u1", "host": "h", "email": "e", "did": "nope", "has_web_key": false,
        });
        assert!(serde_json::from_value::<Me>(wire).is_err());
    }
}
