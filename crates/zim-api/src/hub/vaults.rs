//! A vault as a front end lists it.
//!
//! There is no hub route behind this: a hub cannot tell whose a vault
//! is, so it serves no vault list. Each front end builds its own — the
//! desktop from its daemon, the browser from what it keeps for itself.

use serde::{Deserialize, Serialize};
use url::Url;

use zim_core::vault::VaultId;

/// One vault in a front end's list: its id, the local name for it, and
/// — in a list that spans several hubs — the hub it lives on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaultItem {
    pub vault_id: VaultId,
    pub name: String,
    /// The hub this vault was listed from. `None` for a single-hub list
    /// (the hub's own app, the daemon): the field is then left off the
    /// wire, so older payloads and peers see no change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub: Option<Url>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID_HEX: &str = "0a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728ff";

    #[test]
    fn a_listed_vault_keeps_its_hex_id_on_the_wire() {
        let wire = format!(r#"{{"vault_id":"{ID_HEX}","name":"notes"}}"#);

        let parsed: VaultItem = serde_json::from_str(&wire).unwrap();

        assert_eq!(parsed.vault_id.to_string(), ID_HEX);
        assert_eq!(parsed.name, "notes");
        assert_eq!(serde_json::to_string(&parsed).unwrap(), wire);
    }

    #[test]
    fn alice_s_vault_from_before_hubs_were_listed_still_decodes_without_one() {
        // A payload written before `hub` existed.
        let wire = format!(r#"{{"vault_id":"{ID_HEX}","name":"notes"}}"#);

        let parsed: VaultItem = serde_json::from_str(&wire).unwrap();

        assert_eq!(parsed.hub, None);
        // And `None` stays off the wire on the way back out.
        let out = serde_json::to_string(&parsed).unwrap();
        assert!(!out.contains("hub"), "None must not serialise: {out}");
    }

    #[test]
    fn bob_s_vault_listed_from_a_hub_carries_that_hub_on_the_wire() {
        let hub: Url = "https://hub.example/".parse().unwrap();
        let wire = format!(r#"{{"vault_id":"{ID_HEX}","name":"notes","hub":"{hub}"}}"#);

        let parsed: VaultItem = serde_json::from_str(&wire).unwrap();

        assert_eq!(parsed.hub, Some(hub));
        assert_eq!(serde_json::to_string(&parsed).unwrap(), wire);
    }

    #[test]
    fn a_malformed_vault_id_is_rejected() {
        let wire = r#"{"vault_id":"not-hex","name":"x"}"#;
        assert!(serde_json::from_str::<VaultItem>(wire).is_err());
    }
}
