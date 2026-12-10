//! zim desktop: a Tauri shell around the hub SPA, backed by the local
//! daemon's HTTP API (the same one the CLI talks to). The app never
//! starts or bundles a daemon — it connects to the user's own.
//!
//! - [`connect`] — find the running daemon (pure, tested)
//! - [`daemon`] — the real daemon host: lock probe, status endpoints
//! - [`compat`] — which daemon versions the app works with
//! - [`boot`] — connect + version check, returns what the UI needs
//! - [`login`] — hub device-code login commands
//! - [`vault`] — vault commands proxying the daemon's typed client
//! - [`history`] — the version chain and shareholders (read-only)
//! - [`publish`] — publishing a vault through the hub's gateway
//! - [`peers`] — the daemon's contacts
//! - [`mounts`] — the daemon's FUSE mounts, and the folder picker

mod boot;
mod compat;
mod connect;
mod daemon;
mod error;
mod history;
mod login;
mod mounts;
mod peers;
mod publish;
mod state;
mod vault;

use tauri::State;
use zim_desktop_ipc::BootInfo;

use crate::error::CmdResult;
use crate::state::AppState;

#[tauri::command]
async fn boot(state: State<'_, AppState>) -> CmdResult<BootInfo> {
    boot::boot(&state).await
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            boot,
            login::default_hub,
            login::hub_login_start,
            login::hub_login_complete,
            vault::vault_list,
            vault::vault_create,
            vault::vault_head,
            vault::vault_ls,
            vault::vault_cat,
            vault::vault_add,
            vault::vault_mkdir,
            vault::vault_rm,
            vault::vault_mv,
            history::vault_log,
            history::vault_shares,
            publish::vault_publication,
            publish::vault_publish,
            publish::vault_unpublish,
            peers::peers_list,
            mounts::mount_list,
            mounts::mount_add,
            mounts::mount_set,
            mounts::mount_start,
            mounts::mount_stop,
            mounts::mount_remove,
            mounts::pick_folder,
        ])
        .run(tauri::generate_context!())
        .expect("error while running the zim desktop app");
}
