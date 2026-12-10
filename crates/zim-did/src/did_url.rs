//! A DID URL naming one entry inside a DID document: `<did>#<fragment>`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::did::{Did, DidError};

/// `did#fragment` — how a document names one of its own entries, e.g.
/// `did:web:hub.example.com#key-0`. Serialized as that one string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DidUrl {
    pub did: Did,
    pub fragment: String,
}

#[derive(Debug, thiserror::Error)]
pub enum DidUrlError {
    #[error("DID URL has no `#fragment`")]
    MissingFragment,
    #[error(transparent)]
    Did(#[from] DidError),
}

impl DidUrl {
    pub fn new(did: Did, fragment: impl Into<String>) -> Self {
        Self {
            did,
            fragment: fragment.into(),
        }
    }
}

impl fmt::Display for DidUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.did, self.fragment)
    }
}

impl FromStr for DidUrl {
    type Err = DidUrlError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (did, fragment) = s.split_once('#').ok_or(DidUrlError::MissingFragment)?;
        if fragment.is_empty() {
            return Err(DidUrlError::MissingFragment);
        }
        Ok(Self {
            did: Did::parse(did)?,
            fragment: fragment.to_string(),
        })
    }
}

impl Serialize for DidUrl {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for DidUrl {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bobs_first_key_is_named_by_his_did_and_a_fragment() {
        let url: DidUrl = "did:web:hub.example.com:u:bob#key-0".parse().unwrap();

        assert_eq!(url.did.as_str(), "did:web:hub.example.com:u:bob");
        assert_eq!(url.fragment, "key-0");
        assert_eq!(url.to_string(), "did:web:hub.example.com:u:bob#key-0");
        // In JSON it is that one string.
        assert_eq!(
            serde_json::to_string(&url).unwrap(),
            "\"did:web:hub.example.com:u:bob#key-0\""
        );
    }

    #[test]
    fn a_bare_fragment_or_a_bare_did_is_not_a_did_url() {
        assert!(matches!(
            "did:web:hub.example.com".parse::<DidUrl>(),
            Err(DidUrlError::MissingFragment)
        ));
        assert!(matches!(
            "did:web:hub.example.com#".parse::<DidUrl>(),
            Err(DidUrlError::MissingFragment)
        ));
        assert!(matches!(
            "#key-0".parse::<DidUrl>(),
            Err(DidUrlError::Did(_))
        ));
    }
}
