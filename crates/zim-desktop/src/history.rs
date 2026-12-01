//! Read-only vault commands for the history and details views: the
//! version chain and who holds shares. Reading a past version is
//! `vault_ls` / `vault_cat` with `at`.

use tauri::State;
use zim::daemon::api::v0::vault::log::LogRequest;
use zim::daemon::api::v0::vault::shares::SharesRequest;
use zim_core::fs::ShareInfo;
use zim_crypto::PublicKey;
use zim_desktop_ipc::{CommandError, LogPage, VaultRef, Version};
use zim_did::Did;

use crate::error::{from_api, CmdResult};
use crate::state::AppState;

#[tauri::command]
pub async fn vault_log(state: State<'_, AppState>, args: LogPage) -> CmdResult<Vec<Version>> {
    let s = state.session().await?;
    let r = s
        .client
        .call(LogRequest {
            vault_id: args.vault,
            from: args.from,
            limit: Some(args.limit),
        })
        .await
        .map_err(from_api)?;
    Ok(r.entries
        .into_iter()
        .map(|e| Version {
            height: e.height,
            link: e.link,
            // An author that doesn't parse is as unknown as a missing one.
            author: e.author.and_then(|a| PublicKey::from_hex(&a).ok()),
        })
        .collect())
}

#[tauri::command]
pub async fn vault_shares(state: State<'_, AppState>, args: VaultRef) -> CmdResult<Vec<ShareInfo>> {
    let s = state.session().await?;
    let r = s
        .client
        .call(SharesRequest {
            vault_id: args.vault,
        })
        .await
        .map_err(from_api)?;
    r.shares
        .into_iter()
        .map(|sh| {
            let identity = did(&sh.peer)?;
            Ok(ShareInfo {
                key: share_key(&sh.key, &identity)?,
                identity,
                via: sh.via.as_deref().map(did).transpose()?,
            })
        })
        .collect()
}

/// The key a share is sealed to. A daemon from before the `key` field
/// sends none; a `did:key` holder's key is its identity, so use that.
fn share_key(hex: &str, identity: &Did) -> CmdResult<PublicKey> {
    if hex.is_empty() {
        return identity
            .pubkey()
            .ok_or_else(|| garbled(format!("no key for share held by {identity}")));
    }
    PublicKey::from_hex(hex).map_err(|e| garbled(format!("share key {hex:?}: {e}")))
}

pub(crate) fn did(s: &str) -> CmdResult<Did> {
    Did::parse(s).map_err(|e| garbled(format!("DID {s:?}: {e}")))
}

fn garbled(m: String) -> CommandError {
    CommandError::Garbled(m)
}
