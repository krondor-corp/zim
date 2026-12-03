//! Read-only vault commands for the history and details views: the
//! version chain and who holds the vault. Reading a past version is
//! `vault_ls` / `vault_cat` with `at`.

use tauri::State;
use zim::daemon::api::v0::vault::log::LogRequest;
use zim::daemon::api::v0::vault::shares::SharesRequest;
use zim_crypto::PublicKey;
use zim_desktop_ipc::{CommandError, Holders, LogPage, VaultRef, Version};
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
pub async fn vault_shares(state: State<'_, AppState>, args: VaultRef) -> CmdResult<Holders> {
    let s = state.session().await?;
    let r = s
        .client
        .call(SharesRequest {
            vault_id: args.vault,
        })
        .await
        .map_err(from_api)?;
    let members: CmdResult<_> = r.shares.iter().map(|sh| key(&sh.key)).collect();
    // Sync peers come as `did:key` URLs.
    let sync: CmdResult<_> = r
        .sync
        .iter()
        .map(|peer| {
            did(peer)?
                .pubkey()
                .ok_or_else(|| garbled(format!("sync peer {peer:?} is not a did:key")))
        })
        .collect();
    Ok(Holders {
        members: members?,
        sync: sync?,
    })
}

fn key(hex: &str) -> CmdResult<PublicKey> {
    PublicKey::from_hex(hex).map_err(|e| garbled(format!("member key {hex:?}: {e}")))
}

pub(crate) fn did(s: &str) -> CmdResult<Did> {
    Did::parse(s).map_err(|e| garbled(format!("DID {s:?}: {e}")))
}

fn garbled(m: String) -> CommandError {
    CommandError::Garbled(m)
}
