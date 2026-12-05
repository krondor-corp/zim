//! The account's device roster, as the genesis roster of a new vault.
//!
//! Same resolution `zim hub peers sync` does — `GET /api/v0/devices` on
//! the paired hub — but sealed straight into a new vault instead of
//! folded into the address book. Every device becomes a member. When
//! any of them is a web key, which has no endpoint of its own, the hub
//! joins the vault's sync list so the vault is there for it to read.

use zim_api::hub::{Device, DeviceKind, HubClient};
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
    let devices = client.devices().await.map_err(|e| hub(&e))?;

    // Only resolve the hub's own key when a web device needs it.
    let hub_key = if devices.iter().any(is_web) {
        let key = client
            .hub_key(state.resolver().as_ref())
            .await
            .map_err(|e| hub(&e))?;
        Some(key)
    } else {
        None
    };
    account_roster(&devices, hub_key)
}

fn is_web(d: &Device) -> bool {
    d.kind == DeviceKind::Web
}

/// Map the hub's device rows to a roster, checking each device's key
/// agreement key against the device's own identity. The hub passes
/// those keys on; it does not get to vouch for them.
fn account_roster(
    devices: &[Device],
    hub_key: Option<PublicKey>,
) -> Result<AccountRoster, RosterError> {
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
    Ok(AccountRoster {
        members,
        sync: hub_key.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use zim_crypto::PrivateKey;

    use super::*;

    fn device(key: &PrivateKey, kind: DeviceKind) -> Device {
        Device {
            pubkey: key.public(),
            kem_key: key.signed_kem_key(),
            did: None,
            label: None,
            kind,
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
            device(&laptop, DeviceKind::Daemon),
            device(&desktop, DeviceKind::Daemon),
            device(&browser, DeviceKind::Web),
        ];

        let roster = account_roster(&devices, Some(hub)).unwrap();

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
        let mut swapped = device(&laptop, DeviceKind::Daemon);
        swapped.kem_key = mallory.signed_kem_key();

        let result = account_roster(&[swapped], None);
        assert!(matches!(result, Err(RosterError::UnsignedKemKey(_))));
    }
}
