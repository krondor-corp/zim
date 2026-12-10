//! How a key is reached.

use serde::{Deserialize, Serialize};
use zim_crypto::PublicKey;

/// Where to deliver to a key: its address.
///
/// A key either runs its own endpoint, or it has none and a hub holds
/// what is meant for it. Everything that delivers — a vault's sync
/// list, an invite, a push — branches on this and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "wire::Reach", try_from = "wire::Reach")]
pub enum KeyReach {
    /// Dialed directly: the key is its own endpoint.
    Peer,
    /// Reached through a hub: push to `peer`, the hub's own key.
    Relay { peer: PublicKey },
}

impl KeyReach {
    /// The hub to push to, for a key that is not dialed.
    pub fn relay(&self) -> Option<PublicKey> {
        match self {
            Self::Peer => None,
            Self::Relay { peer } => Some(*peer),
        }
    }
}

/// `{"type":"peer"}` or `{"type":"relay","peer":"<hex>"}`.
mod wire {
    use super::*;

    #[derive(Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
    pub(super) enum Reach {
        Peer,
        Relay { peer: String },
    }

    impl From<KeyReach> for Reach {
        fn from(reach: KeyReach) -> Self {
            match reach {
                KeyReach::Peer => Self::Peer,
                KeyReach::Relay { peer } => Self::Relay {
                    peer: peer.to_hex(),
                },
            }
        }
    }

    impl TryFrom<Reach> for KeyReach {
        type Error = String;

        fn try_from(reach: Reach) -> Result<Self, Self::Error> {
            match reach {
                Reach::Peer => Ok(Self::Peer),
                Reach::Relay { peer } => PublicKey::from_hex(&peer)
                    .map(|peer| Self::Relay { peer })
                    .map_err(|e| format!("relay peer `{peer}`: {e}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zim_crypto::PrivateKey;

    use super::*;

    #[test]
    fn a_reach_says_dial_me_or_push_to_my_hub() {
        let hub = PrivateKey::generate().public();

        // Bob's laptop is dialed; his browser key is reached via the hub.
        let laptop = KeyReach::Peer;
        let browser = KeyReach::Relay { peer: hub };
        assert_eq!(laptop.relay(), None);
        assert_eq!(browser.relay(), Some(hub));

        assert_eq!(
            serde_json::to_value(laptop).unwrap(),
            json!({"type": "peer"})
        );
        let wire = json!({"type": "relay", "peer": hub.to_hex()});
        assert_eq!(serde_json::to_value(browser).unwrap(), wire);
        assert_eq!(serde_json::from_value::<KeyReach>(wire).unwrap(), browser);
    }

    #[test]
    fn a_reach_that_is_not_one_of_the_two_is_refused() {
        // A relay has to name its hub, and nothing else is a reach.
        for bad in [
            json!({"type": "relay"}),
            json!({"type": "relay", "peer": "nope"}),
            json!({"type": "web"}),
            json!({}),
        ] {
            assert!(serde_json::from_value::<KeyReach>(bad).is_err());
        }
    }
}
