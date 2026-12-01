//! The real [`DaemonHost`]: probe `$ZIM_HOME/daemon.lock`, ask the
//! daemon's status endpoints.

use std::path::PathBuf;
use std::time::Duration;

use url::Url;
use zim::context::daemon_lock;
use zim::daemon::api::client::{ApiClient, ApiRequest};
use zim::daemon::health::liveness::LivezRequest;
use zim::daemon::health::version::VersionRequest;

use crate::connect::DaemonHost;

const STATUS_TIMEOUT: Duration = Duration::from_millis(750);

pub struct LocalDaemon {
    pub home: PathBuf,
}

impl LocalDaemon {
    async fn status<R: ApiRequest>(&self, port: u16, req: R) -> Option<R::Response> {
        let base = Url::parse(&format!("http://127.0.0.1:{port}")).ok()?;
        let client = ApiClient::new(&base).ok()?;
        tokio::time::timeout(STATUS_TIMEOUT, client.call(req))
            .await
            .ok()?
            .ok()
    }
}

impl DaemonHost for LocalDaemon {
    fn probe(&self) -> Option<Option<u16>> {
        daemon_lock::probe(&self.home).map(|running| running.api_port)
    }

    async fn healthy(&self, port: u16) -> bool {
        self.status(port, LivezRequest {}).await.is_some()
    }

    async fn version(&self, port: u16) -> Option<String> {
        self.status(port, VersionRequest {})
            .await
            .map(|info| info.version)
    }
}
