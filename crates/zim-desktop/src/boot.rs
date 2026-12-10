//! Launch sequence: find the running daemon, check its version, ask
//! who it is. Nothing is initialized or started here — that's the
//! user's `zim` install's job.

use std::path::Path;

use url::Url;
use zim::context::paths;
use zim::daemon::api::client::ApiClient;
use zim::daemon::health::identity::IdentityRequest;
use zim::version::BuildInfo;
use zim_crypto::PublicKey;
use zim_desktop_ipc::{BootInfo, CommandError};

use crate::compat;
use crate::connect::{connect, ConnectError, Patience};
use crate::daemon::LocalDaemon;
use crate::error::{from_api, CmdResult};
use crate::state::{AppState, Session};

/// Idempotent: safe to call again after a reload of the web view.
pub async fn boot(state: &AppState) -> CmdResult<BootInfo> {
    let boot = |e: &dyn std::fmt::Display| CommandError::Boot(e.to_string());
    let home = paths::home_dir(None).map_err(|e| boot(&e))?;

    let conn = connect(&LocalDaemon { home: home.clone() }, Patience::default())
        .await
        .map_err(|e| match e {
            ConnectError::NotRunning => CommandError::NotRunning { home: home.clone() },
            other => boot(&other),
        })?;

    // The zim crate this app was built from is the version it speaks.
    let app_version = BuildInfo::new().version;
    if let Err(why) = compat::check(&app_version, conn.version.as_deref()) {
        return Err(CommandError::Incompatible {
            app: app_version,
            daemon: conn.version.unwrap_or_else(|| "unknown".into()),
            why,
        });
    }

    let endpoint = Url::parse(&format!("http://127.0.0.1:{}", conn.port)).map_err(|e| boot(&e))?;
    let client = ApiClient::new(&endpoint).map_err(|e| boot(&e))?;
    let identity = client.call(IdentityRequest {}).await.map_err(from_api)?;
    let peer_id = PublicKey::from_hex(&identity.node_id).map_err(|e| boot(&e))?;
    let kem_key = identity.kem_key.parse().map_err(|e| boot(&e))?;

    state
        .set_session(Session {
            home: home.clone(),
            client,
        })
        .await;

    Ok(BootInfo {
        hub_linked: hub_linked(&home),
        home,
        peer_id,
        kem_key,
        port: conn.port,
        app_version,
        daemon_version: conn.version.unwrap_or_default(),
    })
}

fn hub_linked(home: &Path) -> bool {
    paths::hub_session_file(home).exists()
}
