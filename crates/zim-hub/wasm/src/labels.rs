//! The vaults this browser knows, and what it calls them.
//!
//! A manifest carries no name and the hub serves no vault list (it
//! cannot tell whose a vault is), so the browser keeps its own: a JSON
//! map of vault id to label in `localStorage`, one map per web key. A
//! vault enters it when this browser creates it or first opens it by id.
//!
//! Stage 4 replaces this with an encrypted per-account index on the hub,
//! so the list follows the account instead of the browser profile.

use std::collections::BTreeMap;
use std::str::FromStr;

use zim_core::vault::VaultId;
use zim_crypto::PublicKey;

type Labels = BTreeMap<String, String>;

fn storage() -> Result<web_sys::Storage, String> {
    web_sys::window()
        .ok_or("no window")?
        .local_storage()
        .map_err(|_| "localStorage is blocked".to_string())?
        .ok_or_else(|| "no localStorage".to_string())
}

fn slot(key: &PublicKey) -> String {
    format!("zim.vaults.{}", key.to_hex())
}

fn load(key: &PublicKey) -> Result<Labels, String> {
    let raw = storage()?
        .get_item(&slot(key))
        .map_err(|_| "read localStorage".to_string())?;
    Ok(raw
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

/// Every vault this browser knows for `key`, with its label.
pub(crate) fn list(key: &PublicKey) -> Result<Vec<(VaultId, String)>, String> {
    Ok(load(key)?
        .into_iter()
        .filter_map(|(id, label)| Some((VaultId::from_str(&id).ok()?, label)))
        .collect())
}

pub(crate) fn get(key: &PublicKey, id: VaultId) -> Result<Option<String>, String> {
    Ok(load(key)?.remove(&id.to_string()))
}

pub(crate) fn set(key: &PublicKey, id: VaultId, label: String) -> Result<(), String> {
    let mut labels = load(key)?;
    labels.insert(id.to_string(), label);
    let raw = serde_json::to_string(&labels).map_err(|e| e.to_string())?;
    storage()?
        .set_item(&slot(key), &raw)
        .map_err(|_| "write localStorage".to_string())
}
