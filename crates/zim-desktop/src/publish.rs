//! Publishing a vault through the paired hub's public gateway: whether
//! it is, publish, unpublish. Each returns where the hub serves it.

use tauri::State;
use url::Url;
use zim::daemon::api::v0::vault::publication::PublicationRequest;
use zim::daemon::api::v0::vault::publish::PublishRequest;
use zim::daemon::api::v0::vault::unpublish::UnpublishRequest;
use zim_desktop_ipc::VaultRef;

use crate::error::{from_api, CmdResult};
use crate::state::AppState;

/// The gateway link while the vault is published, else `None`.
#[tauri::command]
pub async fn vault_publication(
    state: State<'_, AppState>,
    args: VaultRef,
) -> CmdResult<Option<Url>> {
    let s = state.session().await?;
    let r = s
        .client
        .call(PublicationRequest {
            vault_id: args.vault,
        })
        .await
        .map_err(from_api)?;
    Ok(r.url)
}

#[tauri::command]
pub async fn vault_publish(state: State<'_, AppState>, args: VaultRef) -> CmdResult<Url> {
    let s = state.session().await?;
    let r = s
        .client
        .call(PublishRequest {
            vault_id: args.vault,
        })
        .await
        .map_err(from_api)?;
    Ok(r.url)
}

#[tauri::command]
pub async fn vault_unpublish(state: State<'_, AppState>, args: VaultRef) -> CmdResult<()> {
    let s = state.session().await?;
    s.client
        .call(UnpublishRequest {
            vault_id: args.vault,
        })
        .await
        .map_err(from_api)?;
    Ok(())
}
