//! The account's device roster, as the genesis roster of a new vault.
//!
//! Same resolution `zim hub peers sync` does — `GET /api/v0/devices` on
//! the paired hub — but sealed straight into a new vault instead of
//! folded into the address book. Every device becomes a member. When
//! any of them is reached through a hub, having no endpoint of its own,
//! that hub joins the vault's sync list so the vault is there for it to
//! read.

use zim_api::hub::{Device, HubClient};
use zim_core::fs::Member;
use zim_crypto::PublicKey;

use crate::context::hub_session::HubSessionReadError;
use crate::context::HubSession;
use crate::ServiceState;

/// Who a new vault starts with besides its creator.
#[derive(Debug, Default, PartialEq)]
pub struct AccountRoster {
    pub members: Vec<Member>,
    pub sync: Vec<PublicKey>,
}

#[derive(Debug, thiserror::Error)]
pub enum RosterError {
    #[error(transparent)]
    Session(#[from] HubSessionReadError),
    /// The hub couldn't be asked. Surfaced, not swallowed: silently
    /// falling back to owner-only is exactly the bug this replaces.
    #[error("share with your devices: {0} (use --private to keep the vault on this device only)")]
    Hub(String),
    /// The hub listed a device with a key agreement key that device did
    /// not sign. Sealing to it would hand the vault to whoever swapped
    /// the key.
    #[error(
        "device {0} is listed with a key agreement key it did not sign \
         (use --private to keep the vault on this device only)"
    )]
    UnsignedKemKey(String),
}

/// Every device on the account this daemon is paired with, or nothing
/// when it isn't paired.
pub async fn account_devices(state: &ServiceState) -> Result<AccountRoster, RosterError> {
    let Some(session) = HubSession::load(state.home())? else {
        return Ok(AccountRoster::default());
    };
    let hub = |e: &dyn std::fmt::Display| RosterError::Hub(e.to_string());
    let client =
        HubClient::new(&session.hub_url, state.peer().secret().clone()).map_err(|e| hub(&e))?;
    let devices = client.roster().await.map_err(|e| hub(&e))?.devices;
    account_roster(&devices)
}

/// Map the hub's device rows to a roster, checking each device's key
/// agreement key against the device's own identity. The hub passes
/// those keys on; it does not get to vouch for them.
///
/// A relayed key has no endpoint of its own: the hub the roster names
/// for it joins the sync list, so the vault is there for it to read.
fn account_roster(devices: &[Device]) -> Result<AccountRoster, RosterError> {
    let members = devices
        .iter()
        .map(|d| {
            let kem_pk = d
                .kem_key
                .verify(&d.pubkey)
                .map_err(|_| RosterError::UnsignedKemKey(d.pubkey.to_hex()))?;
            Ok(Member {
                sign_id: d.pubkey,
                kem_pk: kem_pk.clone(),
            })
        })
        .collect::<Result<_, RosterError>>()?;
    let mut sync = Vec::new();
    for hub in devices.iter().filter_map(|d| d.reach.relay()) {
        if !sync.contains(&hub) {
            sync.push(hub);
        }
    }
    Ok(AccountRoster { members, sync })
}

#[cfg(test)]
mod tests {
    use zim_api::hub::DeviceKind;
    use zim_crypto::PrivateKey;
    use zim_did::KeyReach;

    use super::*;

    fn device(key: &PrivateKey, reach: KeyReach) -> Device {
        let kind = match reach {
            KeyReach::Peer => DeviceKind::Daemon,
            KeyReach::Relay { .. } => DeviceKind::Web,
        };
        Device {
            pubkey: key.public(),
            kem_key: key.signed_kem_key(),
            did: None,
            label: None,
            kind,
            reach,
            created_at: None,
        }
    }

    #[test]
    fn alices_devices_become_members_and_her_hub_a_sync_peer() {
        let laptop = PrivateKey::generate();
        let desktop = PrivateKey::generate();
        let browser = PrivateKey::generate();
        let hub = PrivateKey::generate().public();

        // Alice's account roster: two daemons and a browser key.
        let devices = [
            device(&laptop, KeyReach::Peer),
            device(&desktop, KeyReach::Peer),
            device(&browser, KeyReach::Relay { peer: hub }),
        ];

        let roster = account_roster(&devices).unwrap();

        let ids: Vec<_> = roster.members.iter().map(|m| m.sign_id).collect();
        assert_eq!(
            ids,
            vec![laptop.public(), desktop.public(), browser.public()]
        );
        assert_eq!(roster.members[2].kem_pk, browser.kem().public());
        // The hub holds the vault for the browser; it is no member.
        assert_eq!(roster.sync, vec![hub]);
    }

    #[test]
    fn a_hub_that_swaps_a_devices_kem_key_stops_the_create() {
        let laptop = PrivateKey::generate();
        let mallory = PrivateKey::generate();

        // The hub lists Alice's laptop, but with a key Mallory signed.
        let mut swapped = device(&laptop, KeyReach::Peer);
        swapped.kem_key = mallory.signed_kem_key();

        let result = account_roster(&[swapped]);
        assert!(matches!(result, Err(RosterError::UnsignedKemKey(_))));
    }
}
