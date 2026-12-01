//! Find the daemon holding `$ZIM_HOME`. The app never starts one: the
//! daemon belongs to the user's `zim` install (a service, or
//! `zim daemon run`), and the app is a shell over it.
//!
//! The logic is generic over [`DaemonHost`] so it tests without touching
//! a real lock file or socket; [`crate::daemon`] supplies the real host.
//!
//! - nobody holds the home → [`ConnectError::NotRunning`], at once;
//! - lock held, port not bound yet (booting) or not answering yet →
//!   wait, up to [`Patience::timeout`];
//! - lock held and `/_status/livez` answers → connected.

use std::time::Duration;

/// What the app needs to know about the daemon it talks to.
pub trait DaemonHost {
    /// The API port of the daemon currently holding the home.
    /// `None` = not running; `Some(None)` = running, port not bound yet.
    fn probe(&self) -> Option<Option<u16>>;
    /// Does `port` answer `/_status/livez`?
    async fn healthy(&self, port: u16) -> bool;
    /// The daemon's version, from `/_status/version`.
    async fn version(&self, port: u16) -> Option<String>;
}

/// A daemon that answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    pub port: u16,
    /// `None` when it didn't report one.
    pub version: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("no zim daemon is running")]
    NotRunning,
    #[error("the zim daemon did not answer within {0:?} (see the daemon log in $ZIM_HOME/state)")]
    Timeout(Duration),
}

/// How long to wait for a booting daemon, and how often to look.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    pub timeout: Duration,
    pub poll: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            poll: Duration::from_millis(150),
        }
    }
}

pub async fn connect<H: DaemonHost>(
    host: &H,
    patience: Patience,
) -> Result<Connected, ConnectError> {
    let wait = async {
        loop {
            match host.probe() {
                None => return Err(ConnectError::NotRunning),
                Some(Some(port)) if host.healthy(port).await => return Ok(port),
                Some(_) => tokio::time::sleep(patience.poll).await,
            }
        }
    };
    let port = tokio::time::timeout(patience.timeout, wait)
        .await
        .map_err(|_| ConnectError::Timeout(patience.timeout))??;
    Ok(Connected {
        port,
        version: host.version(port).await,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const FAST: Patience = Patience {
        timeout: Duration::from_millis(300),
        poll: Duration::from_millis(5),
    };

    /// A scripted daemon: what each probe sees, whether it answers, and
    /// the version it reports.
    struct Fake {
        probes: RefCell<Vec<Option<Option<u16>>>>,
        healthy: bool,
        version: Option<&'static str>,
    }

    impl Fake {
        fn new(probes: Vec<Option<Option<u16>>>, healthy: bool) -> Self {
            Self {
                probes: RefCell::new(probes),
                healthy,
                version: Some("0.4.2"),
            }
        }
    }

    impl DaemonHost for Fake {
        fn probe(&self) -> Option<Option<u16>> {
            let mut p = self.probes.borrow_mut();
            if p.len() > 1 {
                p.remove(0)
            } else {
                p[0]
            }
        }
        async fn healthy(&self, _port: u16) -> bool {
            self.healthy
        }
        async fn version(&self, _port: u16) -> Option<String> {
            self.version.map(str::to_string)
        }
    }

    #[tokio::test]
    async fn alice_opens_the_app_while_her_daemon_is_running() {
        // Alice's daemon holds her home on 17200 and is healthy.
        let host = Fake::new(vec![Some(Some(17200))], true);

        let conn = connect(&host, FAST).await.unwrap();

        assert_eq!(
            conn,
            Connected {
                port: 17200,
                version: Some("0.4.2".into())
            }
        );
    }

    #[tokio::test]
    async fn bob_is_told_at_once_when_no_daemon_is_running() {
        // Nobody holds the home — the app doesn't start one, or wait.
        let host = Fake::new(vec![None], true);

        let err = connect(&host, FAST).await.unwrap_err();

        assert!(matches!(err, ConnectError::NotRunning), "got {err:?}");
    }

    #[tokio::test]
    async fn carol_opens_the_app_while_her_daemon_is_still_booting() {
        // Her daemon holds the home but hasn't bound its port yet.
        let host = Fake::new(vec![Some(None), Some(None), Some(Some(17202))], true);

        let conn = connect(&host, FAST).await.unwrap();

        assert_eq!(conn.port, 17202);
    }

    #[tokio::test]
    async fn dave_gets_a_timeout_when_his_daemon_never_answers() {
        // A daemon holds the port but never answers livez.
        let host = Fake::new(vec![Some(Some(17203))], false);

        let err = connect(&host, FAST).await.unwrap_err();

        assert!(matches!(err, ConnectError::Timeout(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn erin_connects_to_a_daemon_that_wont_say_its_version() {
        // Connecting still works; the version check decides what next.
        let mut host = Fake::new(vec![Some(Some(17204))], true);
        host.version = None;

        let conn = connect(&host, FAST).await.unwrap();

        assert_eq!(conn.version, None);
    }
}
