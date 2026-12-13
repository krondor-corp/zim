//! Mounts: list, add, change, start, stop and remove the daemon's FUSE
//! mounts, and the folder picker that chooses where one goes.

use std::path::PathBuf;

use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use zim::daemon::api::client::ApiError;
use zim::daemon::api::v0::mounts::{
    AddRequest, ListRequest, MountInfo, RemoveRequest, SetRequest, StartRequest, StopRequest,
};
use zim_desktop_ipc::{AddMount, CommandError, Mount, MountRef, SetMount};

use crate::error::{from_api, CmdResult};
use crate::state::AppState;

/// A daemon built without `fuse` answers every mount route with 501.
fn from_mount_api(e: ApiError) -> CommandError {
    match e {
        ApiError::HttpStatus(status, _) if status.as_u16() == 501 => {
            CommandError::MountsUnavailable
        }
        other => from_api(other),
    }
}

fn mount(m: MountInfo) -> Mount {
    Mount {
        vault: m.vault_id,
        name: m.name,
        mountpoint: PathBuf::from(m.mountpoint),
        read_only: m.read_only,
        auto_mount: m.auto_mount,
        mounted: m.mounted,
    }
}

/// The daemon takes mountpoints as strings; one that isn't UTF-8 can't
/// cross.
fn path_arg(p: PathBuf) -> CmdResult<String> {
    p.into_os_string()
        .into_string()
        .map_err(|p| CommandError::BadRequest(format!("mountpoint is not UTF-8: {p:?}")))
}

#[tauri::command]
pub async fn mount_list(state: State<'_, AppState>) -> CmdResult<Vec<Mount>> {
    let s = state.session().await?;
    let r = s
        .client
        .call(ListRequest {})
        .await
        .map_err(from_mount_api)?;
    Ok(r.mounts.into_iter().map(mount).collect())
}

#[tauri::command]
pub async fn mount_add(state: State<'_, AppState>, args: AddMount) -> CmdResult<Mount> {
    let s = state.session().await?;
    let r = s
        .client
        .call(AddRequest {
            vault_id: args.vault,
            mountpoint: path_arg(args.mountpoint)?,
            auto_mount: args.auto_mount,
            read_only: args.read_only,
        })
        .await
        .map_err(from_mount_api)?;
    Ok(mount(r.mount))
}

#[tauri::command]
pub async fn mount_set(state: State<'_, AppState>, args: SetMount) -> CmdResult<Mount> {
    let s = state.session().await?;
    let r = s
        .client
        .call(SetRequest {
            mountpoint: path_arg(args.mountpoint)?,
            auto_mount: Some(args.auto_mount),
            read_only: Some(args.read_only),
        })
        .await
        .map_err(from_mount_api)?;
    Ok(mount(r.mount))
}

#[tauri::command]
pub async fn mount_start(state: State<'_, AppState>, args: MountRef) -> CmdResult<Mount> {
    let s = state.session().await?;
    let r = s
        .client
        .call(StartRequest {
            mountpoint: path_arg(args.mountpoint)?,
        })
        .await
        .map_err(from_mount_api)?;
    Ok(mount(r.mount))
}

#[tauri::command]
pub async fn mount_stop(state: State<'_, AppState>, args: MountRef) -> CmdResult<()> {
    let s = state.session().await?;
    s.client
        .call(StopRequest {
            mountpoint: path_arg(args.mountpoint)?,
        })
        .await
        .map_err(from_mount_api)?;
    Ok(())
}

#[tauri::command]
pub async fn mount_remove(state: State<'_, AppState>, args: MountRef) -> CmdResult<()> {
    let s = state.session().await?;
    s.client
        .call(RemoveRequest {
            mountpoint: path_arg(args.mountpoint)?,
        })
        .await
        .map_err(from_mount_api)?;
    Ok(())
}

/// The system folder picker; `None` when the user cancels.
#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> CmdResult<Option<PathBuf>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |picked| {
        let _ = tx.send(picked);
    });
    let picked = rx
        .await
        .map_err(|_| CommandError::Ipc("the folder picker closed without answering".into()))?;
    picked
        .map(|p| {
            p.into_path()
                .map_err(|e| CommandError::BadRequest(format!("not a local folder: {e}")))
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alice_is_told_her_daemon_cannot_mount_when_it_was_built_without_fuse() {
        // Alice's daemon was built without the `fuse` feature: every
        // mount route answers 501.
        let refused = ApiError::HttpStatus(
            501u16.try_into().unwrap(),
            "filesystem mounting is not available on this daemon".into(),
        );

        assert_eq!(from_mount_api(refused), CommandError::MountsUnavailable);
    }

    #[test]
    fn any_other_refusal_keeps_the_daemons_reason() {
        // Bob points a mount at a folder that is already mounted.
        let refused = ApiError::HttpStatus(409u16.try_into().unwrap(), "already mounted".into());

        assert_eq!(
            from_mount_api(refused),
            CommandError::Daemon {
                status: 409,
                message: "already mounted".into()
            }
        );
    }
}
