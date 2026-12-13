//! Sharing the account's existing vaults with a newly enrolled device:
//! the decisions the web app's wizard makes before it seals anything.
//!
//! Pure functions over the hub's roster (`GET /api/v0/devices`) and vault
//! list (`GET /api/v0/vaults`), so they are tested natively; the sealing
//! itself is [`crate::WasmFs::share_with`].
//!
//! - The wizard seals only to a key in the roster: [`select`] picks one,
//!   and anything else — a crafted `?device=` link — is refused.
//! - It offers only vaults this browser holds ([`missing`]): a vault the
//!   web key has no share in (`zim vault create --private`, a daemon that
//!   was never paired) can't be opened here, so can't be re-sealed.
//! - A browser is reached through the hub, a daemon directly ([`via`]).

use zim_api::hub::{Device, DeviceKind, VaultItem};
use zim_crypto::PublicKey;
use zim_did::Did;

/// The roster entry for the hex key `key_hex`. `None` both while a just
/// approved device is still finishing its sign-in and for a key that is
/// never going to be there; the wizard waits a while, then refuses.
pub fn select<'a>(roster: &'a [Device], key_hex: &str) -> Option<&'a Device> {
    let key = PublicKey::from_hex(key_hex.trim()).ok()?;
    roster.iter().find(|d| d.pubkey == key)
}

/// The vaults `web_key` (this browser) holds and `device` doesn't, in
/// list order. Per the hub's list, which is a hint: sealing re-checks
/// the manifest it verifies.
pub fn missing<'a>(
    device: &PublicKey,
    web_key: &PublicKey,
    vaults: &'a [VaultItem],
) -> Vec<&'a VaultItem> {
    vaults
        .iter()
        .filter(|v| v.devices.contains(web_key) && !v.devices.contains(device))
        .collect()
}

/// Every other roster device missing at least one vault this browser
/// holds, with how many — what the sign-in prompt offers to fix.
pub fn devices_missing_vaults<'a>(
    roster: &'a [Device],
    web_key: &PublicKey,
    vaults: &[VaultItem],
) -> Vec<(&'a Device, usize)> {
    roster
        .iter()
        .filter(|d| d.pubkey != *web_key)
        .map(|d| (d, missing(&d.pubkey, web_key, vaults).len()))
        .filter(|(_, n)| *n > 0)
        .collect()
}

/// How a share for a `kind` device is reached: a browser key has no
/// endpoint of its own, so through the hub; a daemon is dialed directly.
pub fn via(kind: DeviceKind, hub: &PublicKey) -> Option<Did> {
    match kind {
        DeviceKind::Web => Some(Did::from_key(hub)),
        DeviceKind::Daemon => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zim_core::vault::VaultId;
    use zim_crypto::PrivateKey;

    fn key() -> PublicKey {
        PrivateKey::generate().public()
    }

    fn device(pubkey: PublicKey, kind: DeviceKind, label: &str) -> Device {
        Device {
            pubkey,
            did: None,
            label: Some(label.to_string()),
            kind,
            created_at: None,
        }
    }

    fn vault(seed: u8, name: &str, devices: &[PublicKey]) -> VaultItem {
        VaultItem {
            vault_id: format!("{seed:02x}").repeat(32).parse::<VaultId>().unwrap(),
            name: name.to_string(),
            devices: devices.to_vec(),
        }
    }

    #[test]
    fn alices_laptop_is_offered_the_vaults_her_browser_holds_and_it_lacks() {
        let (browser, laptop, phone) = (key(), key(), key());
        let vaults = [
            // Made in the browser before the laptop enrolled.
            vault(1, "notes", &[browser]),
            // Made after: genesis sealed to the laptop already.
            vault(2, "photos", &[browser, laptop]),
            // `--private` on the phone: the browser can't re-seal it.
            vault(3, "diary", &[phone]),
        ];

        let names: Vec<&str> = missing(&laptop, &browser, &vaults)
            .iter()
            .map(|v| v.name.as_str())
            .collect();

        assert_eq!(names, ["notes"]);
    }

    #[test]
    fn the_sign_in_prompt_names_each_device_still_missing_vaults() {
        let (browser, laptop, phone) = (key(), key(), key());
        let roster = [
            device(browser, DeviceKind::Web, "web key"),
            device(laptop, DeviceKind::Daemon, "laptop"),
            device(phone, DeviceKind::Daemon, "phone"),
        ];
        let vaults = [
            vault(1, "notes", &[browser, phone]),
            vault(2, "photos", &[browser, phone]),
        ];

        let prompt = devices_missing_vaults(&roster, &browser, &vaults);

        // The laptop lacks both; the phone has them; the browser itself is
        // never offered to itself.
        assert_eq!(prompt.len(), 1);
        assert_eq!(prompt[0].0.pubkey, laptop);
        assert_eq!(prompt[0].1, 2);
    }

    #[test]
    fn a_link_naming_a_key_outside_alices_roster_selects_nothing() {
        let (browser, laptop, mallory) = (key(), key(), key());
        let roster = [
            device(browser, DeviceKind::Web, "web key"),
            device(laptop, DeviceKind::Daemon, "laptop"),
        ];

        assert_eq!(
            select(&roster, &laptop.to_hex()).map(|d| d.pubkey),
            Some(laptop)
        );
        assert!(select(&roster, &mallory.to_hex()).is_none());
        assert!(select(&roster, "not-a-key").is_none());
    }

    #[test]
    fn a_browser_is_reached_through_the_hub_and_a_daemon_directly() {
        let hub = key();
        assert_eq!(via(DeviceKind::Web, &hub), Some(Did::from_key(&hub)));
        assert_eq!(via(DeviceKind::Daemon, &hub), None);
    }
}
