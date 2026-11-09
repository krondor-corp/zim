//! The daemon's contacts, for the node settings page.

use tauri::State;
use zim::daemon::api::v0::peers::list::ListRequest;
use zim_api::desktop::Peer;

use crate::error::{from_api, CmdResult};
use crate::history::did;
use crate::state::AppState;

#[tauri::command]
pub async fn peers_list(state: State<'_, AppState>) -> CmdResult<Vec<Peer>> {
    let s = state.session().await?;
    let r = s.client.call(ListRequest {}).await.map_err(from_api)?;
    r.peers
        .into_iter()
        .map(|p| {
            Ok(Peer {
                did: did(&p.did)?,
                nick: p.nick,
                trusted: p.trusted,
            })
        })
        .collect()
}
