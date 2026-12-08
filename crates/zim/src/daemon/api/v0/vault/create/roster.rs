//! The account's device roster, as genesis shares.
//!
//! Same resolution `zim hub peers sync` does — `GET /api/v0/devices` on
//! the paired hub — but sealed straight into a new vault instead of
//! folded into the address book. Each roster row says how its key is
//! reached: dialed directly, or *via* the hub that holds it.

use zim_api::hub::{Device, HubClient};
use zim_crypto::PublicKey;
use zim_did::Did;

use crate::context::hub_session::HubSessionReadError;
use crate::context::HubSession;
use crate::ServiceState;

/// One genesis share: the device key and, for a relayed key, the hub
/// it's reached through.
pub type DeviceShare = (PublicKey, Option<Did>);

#[derive(Debug, thiserror::Error)]
pub enum RosterError {
    #[error(transparent)]
    Session(#[from] HubSessionReadError),
    /// The hub couldn't be asked. Surfaced, not swallowed: silently
    /// falling back to owner-only is exactly the bug this replaces.
    #[error("share with your devices: {0} (use --private to keep the vault on this device only)")]
    Hub(String),
}

/// Every device on the account this daemon is paired with, or nothing
/// when it isn't paired.
pub async fn account_devices(state: &ServiceState) -> Result<Vec<DeviceShare>, RosterError> {
    let Some(session) = HubSession::load(state.home())? else {
        return Ok(Vec::new());
    };
    let hub = |e: &dyn std::fmt::Display| RosterError::Hub(e.to_string());
    let client =
        HubClient::new(&session.hub_url, state.peer().secret().clone()).map_err(|e| hub(&e))?;
    let devices = client.roster().await.map_err(|e| hub(&e))?.devices;
    Ok(device_shares(&devices))
}

/// Map roster rows to genesis shares. A relayed key is reached via the
/// hub the roster names for it.
fn device_shares(devices: &[Device]) -> Vec<DeviceShare> {
    devices
        .iter()
        .map(|d| (d.pubkey, d.reach.relay().map(|hub| Did::from_key(&hub))))
        .collect()
}

#[cfg(test)]
mod tests {
    use zim_api::hub::DeviceKind;
    use zim_crypto::PrivateKey;
    use zim_did::KeyReach;

    use super::*;

    fn device(key: &PublicKey, kind: DeviceKind, reach: KeyReach) -> Device {
        Device {
            pubkey: *key,
            // Routing is what these stories are about; the KEM key is
            // not consulted here, so any well-formed one will do.
            kem_key: PrivateKey::generate().signed_kem_key(),
            did: None,
            label: None,
            kind,
            reach,
            created_at: None,
        }
    }

    #[test]
    fn alices_daemons_are_dialed_directly_and_her_browser_through_the_hub() {
        let laptop = PrivateKey::generate().public();
        let desktop = PrivateKey::generate().public();
        let browser = PrivateKey::generate().public();
        let hub = PrivateKey::generate().public();

        // Alice's account roster: two daemons and a browser key.
        let roster = [
            device(&laptop, DeviceKind::Daemon, KeyReach::Peer),
            device(&desktop, DeviceKind::Daemon, KeyReach::Peer),
            device(&browser, DeviceKind::Web, KeyReach::Relay { peer: hub }),
        ];

        let shares = device_shares(&roster);

        assert_eq!(
            shares,
            vec![
                (laptop, None),
                (desktop, None),
                (browser, Some(Did::from_key(&hub))),
            ]
        );
    }
}
