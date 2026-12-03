//! A vault as a front end lists it.
//!
//! There is no hub route behind this: a hub cannot tell whose a vault
//! is, so it serves no vault list. Each front end builds its own — the
//! desktop from its daemon, the browser from what it keeps for itself.

use serde::{Deserialize, Serialize};

use zim_core::vault::VaultId;

/// One vault in a front end's list: its id and the local name for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaultItem {
    pub vault_id: VaultId,
    pub name: String,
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
    fn a_malformed_vault_id_is_rejected() {
        let wire = r#"{"vault_id":"not-hex","name":"x"}"#;
        assert!(serde_json::from_str::<VaultItem>(wire).is_err());
    }
}
