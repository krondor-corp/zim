//! Can this app work with the running daemon's version?
//!
//! The app and the daemon are installed separately (the app never ships
//! or starts a daemon), so they drift. The rule:
//!
//! - the daemon is older than the app → refuse: the app may call
//!   endpoints the daemon doesn't have;
//! - the daemon is a major version ahead → refuse: its API may have
//!   broken;
//! - anything else that differs (the daemon is ahead within the same
//!   major) → allowed; the UI warns that the app is behind.

use zim::version::parse_semver;
use zim_api::desktop::Incompatibility;

/// `Ok` when the app can talk to a daemon at `daemon`. `None` = the
/// daemon didn't say.
pub fn check(app: &str, daemon: Option<&str>) -> Result<(), Incompatibility> {
    let daemon = daemon.ok_or(Incompatibility::Unreadable)?;
    if app == daemon {
        return Ok(());
    }
    let (Some(a), Some(d)) = (parse_semver(app), parse_semver(daemon)) else {
        return Err(Incompatibility::Unreadable);
    };
    if d.0 > a.0 {
        Err(Incompatibility::DaemonMajorAhead)
    } else if a > d {
        Err(Incompatibility::DaemonBehind)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alice_runs_the_app_and_daemon_from_the_same_release() {
        assert_eq!(check("0.4.2", Some("0.4.2")), Ok(()));
    }

    #[test]
    fn bob_updated_zim_but_not_the_app_and_still_gets_in() {
        // Newer daemon, same major: allowed (the UI warns he's behind).
        assert_eq!(check("0.4.2", Some("0.4.5")), Ok(()));
        assert_eq!(check("0.4.2", Some("0.7.0")), Ok(()));
    }

    #[test]
    fn carol_updated_the_app_but_her_daemon_is_older() {
        // The app may call what the daemon lacks — even a patch behind.
        assert_eq!(
            check("0.4.2", Some("0.4.1")),
            Err(Incompatibility::DaemonBehind)
        );
        assert_eq!(
            check("1.0.0", Some("0.9.9")),
            Err(Incompatibility::DaemonBehind)
        );
    }

    #[test]
    fn dave_is_refused_when_his_daemon_is_a_major_version_ahead() {
        assert_eq!(
            check("1.4.0", Some("2.0.0")),
            Err(Incompatibility::DaemonMajorAhead)
        );
    }

    #[test]
    fn erin_is_refused_when_the_daemon_wont_say_its_version() {
        assert_eq!(check("0.4.2", None), Err(Incompatibility::Unreadable));
        assert_eq!(
            check("0.4.2", Some("nightly")),
            Err(Incompatibility::Unreadable)
        );
    }
}
