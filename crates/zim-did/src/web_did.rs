//! A [`Did`] that is guaranteed to be a `did:web`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::did::{Did, DidError, DidMethod};

/// A `did:web`: an identity whose keys are listed in a document its
/// host serves. Holding one means the method has been checked, so code
/// that resolves, stores or pins by it has no "but what if it is a
/// `did:key`" branch.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "Did", into = "Did")]
pub struct WebDid(Did);

#[derive(Debug, thiserror::Error)]
pub enum WebDidError {
    #[error(transparent)]
    Did(#[from] DidError),
    #[error("{0} is not a did:web")]
    NotWeb(String),
}

impl WebDid {
    pub fn parse(s: &str) -> Result<Self, WebDidError> {
        Self::try_from(Did::parse(s)?)
    }

    pub fn as_did(&self) -> &Did {
        &self.0
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Whether this names a host itself (`did:web:<host>`) rather than
    /// an account on it (`did:web:<host>:<path…>`).
    pub fn is_host(&self) -> bool {
        !self.0.identifier().contains(':')
    }
}

impl TryFrom<Did> for WebDid {
    type Error = WebDidError;

    fn try_from(did: Did) -> Result<Self, Self::Error> {
        match did.method() {
            DidMethod::Web => Ok(Self(did)),
            _ => Err(WebDidError::NotWeb(did.to_string())),
        }
    }
}

impl From<WebDid> for Did {
    fn from(did: WebDid) -> Self {
        did.0
    }
}

impl fmt::Display for WebDid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for WebDid {
    type Err = WebDidError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[cfg(test)]
mod tests {
    use zim_crypto::PrivateKey;

    use super::*;

    #[test]
    fn bobs_account_and_his_hub_are_both_web_dids() {
        let bob = WebDid::parse("did:web:hub.example.com:u:bob").unwrap();
        let hub = WebDid::parse("did:web:hub.example.com").unwrap();
        assert!(!bob.is_host());
        assert!(hub.is_host());

        // A port is percent-encoded, so it does not read as a path.
        assert!(WebDid::parse("did:web:127.0.0.1%3A8080").unwrap().is_host());

        // It round-trips as the plain DID string.
        let json = serde_json::to_string(&bob).unwrap();
        assert_eq!(json, "\"did:web:hub.example.com:u:bob\"");
        assert_eq!(serde_json::from_str::<WebDid>(&json).unwrap(), bob);
    }

    #[test]
    fn a_device_key_is_not_a_web_did() {
        let carol = Did::from_key(&PrivateKey::generate().public());
        assert!(matches!(
            WebDid::try_from(carol.clone()),
            Err(WebDidError::NotWeb(_))
        ));
        assert!(serde_json::from_str::<WebDid>(&format!("\"{carol}\"")).is_err());
    }
}
