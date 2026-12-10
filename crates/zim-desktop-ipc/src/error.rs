//! The one error every desktop command can fail with, and why a daemon
//! version is refused.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Why a command failed. The SPA shows it ([`Display`](std::fmt::Display))
/// and can match on the variant.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum CommandError {
    /// The IPC call itself failed — no desktop shell, or it didn't answer.
    #[error("the desktop shell didn't answer: {0}")]
    Ipc(String),
    /// A vault command ran before `boot` connected to the daemon.
    #[error("the zim daemon isn't connected yet")]
    NotConnected,
    /// Connecting to the daemon failed.
    #[error("{0}")]
    Boot(String),
    /// Nothing holds `$ZIM_HOME`: the app doesn't start a daemon itself.
    #[error(
        "no zim daemon is running for {}. Start it with `zim daemon service install` \
         (or `zim daemon run`), then try again",
        home.display()
    )]
    NotRunning { home: PathBuf },
    /// The running daemon's version is one this app can't work with.
    #[error("this app (zim {app}) can't work with the running zim daemon ({daemon}): {why}")]
    Incompatible {
        app: String,
        daemon: String,
        why: Incompatibility,
    },
    /// The daemon answered with an error status.
    #[error("the zim daemon refused ({status}): {message}")]
    Daemon { status: u16, message: String },
    /// The daemon answered with something this app can't read (a key or
    /// DID that doesn't parse).
    #[error("the zim daemon sent something this app can't read: {0}")]
    Garbled(String),
    /// The daemon was built without filesystem mounting (no `fuse`
    /// feature).
    #[error("this zim daemon can't mount vaults: it was built without filesystem support")]
    MountsUnavailable,
    /// The daemon couldn't be reached at all.
    #[error("could not reach the zim daemon: {0}")]
    Unreachable(String),
    /// `hub_login_complete` without a `hub_login_start`.
    #[error("no hub login in progress")]
    NoLoginInProgress,
    /// The device-code login failed (hub unreachable, denied, expired).
    #[error("hub login failed: {0}")]
    Login(String),
    /// An argument the shell couldn't use.
    #[error("bad request: {0}")]
    BadRequest(String),
}

/// Why a daemon version is refused. Anything else that differs is
/// allowed, with a warning ([`BootInfo::version_differs`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Incompatibility {
    /// The app is newer than the daemon and may call what it lacks.
    #[error("the daemon is older than this app. Update zim (`zim update`) and restart the daemon")]
    DaemonBehind,
    /// The daemon is a major version ahead; its API may have broken.
    #[error("the daemon is a major version ahead. Update the desktop app")]
    DaemonMajorAhead,
    /// One of the versions isn't `x.y.z`.
    #[error("its version couldn't be read")]
    Unreadable,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_keep_their_variant_across_the_ipc_boundary() {
        let sent = CommandError::Daemon {
            status: 404,
            message: "no such vault".into(),
        };

        let wire = serde_json::to_string(&sent).unwrap();
        let got: CommandError = serde_json::from_str(&wire).unwrap();

        assert_eq!(got, sent);
    }
    #[test]
    fn carol_sees_why_her_daemon_was_refused_after_the_ipc_hop() {
        // Carol's app is 0.4.0; her daemon is still 0.3.2.
        let sent = CommandError::Incompatible {
            app: "0.4.0".into(),
            daemon: "0.3.2".into(),
            why: Incompatibility::DaemonBehind,
        };

        let got: CommandError =
            serde_json::from_str(&serde_json::to_string(&sent).unwrap()).unwrap();

        assert_eq!(got, sent);
        // The message tells her what to do about it.
        assert!(got.to_string().contains("zim update"), "{got}");
    }
}
