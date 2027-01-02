//! `GET /api/v0/devices/enroll-challenge` — a possession-proof
//! challenge for [`SelfEnrollRequest`](super::SelfEnrollRequest).

use chrono::{DateTime, Utc};
use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};

use crate::hub::wire;
use crate::ApiRequest;

/// A single-use challenge bound to the signed-in user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrollChallenge {
    /// 64-char lowercase hex. The enrolling key signs
    /// `bytes_of(challenge) || bytes_of(pubkey)` and echoes this string
    /// back in [`SelfEnrollBody`](super::SelfEnrollBody).
    pub challenge: String,
    #[serde(with = "wire::timestamp")]
    pub expires_at: DateTime<Utc>,
}

/// **Hub route to mirror:** `GET /api/v0/devices/enroll-challenge`
/// (RequireBootstrap).
pub struct EnrollChallengeRequest;

impl ApiRequest for EnrollChallengeRequest {
    type Response = EnrollChallenge;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.get(
            base.join("/api/v0/devices/enroll-challenge")
                .expect("static path"),
        )
    }
}
