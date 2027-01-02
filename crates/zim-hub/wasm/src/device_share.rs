//! Sharing the account's existing vaults with a newly enrolled device:
//! the decisions the web app's wizard makes before it seals anything.
//!
//! Pure functions over the hub's device roster (`GET /api/v0/devices`)
//! and the members of the vaults this browser opened, so they are tested
//! natively; the sealing itself is [`crate::WasmFs::share_with`].
//!
//! - The wizard seals only to a key in the roster: [`select`] picks one,
//!   and anything else — a crafted `?device=` link — is refused.
//! - It seals to the key agreement key the device signed, never to one
//!   the hub merely vouches for ([`member`]).
//! - It offers only daemons ([`offerable`]). The hub pushes a browser
//!   write to the account's daemons, which is how the new one hears of the
//!   vault; another browser key would need an invite in its inbox, which
//!   this does not send.
//! - It offers only vaults this browser holds ([`missing`]). The hub
//!   cannot see a vault's members, so the browser opens each vault in its
//!   index and reads the roster itself. A vault the web key is not a
//!   member of (`zim vault create --private`, a daemon that was never
//!   paired) never reaches it, so can't be re-sealed from here.

use zim_api::hub::{Device, DeviceKind, VaultItem};
use zim_core::fs::Member;
use zim_crypto::PublicKey;

/// The roster entry for the hex key `key_hex`. `None` both while a just
/// approved device is still finishing its sign-in and for a key that is
/// never going to be there; the wizard waits a while, then refuses.
pub fn select<'a>(roster: &'a [Device], key_hex: &str) -> Option<&'a Device> {
    let key = PublicKey::from_hex(key_hex.trim()).ok()?;
    roster.iter().find(|d| d.pubkey == key)
}

/// Whether the wizard offers vaults to `device`: a daemon, other than
/// this browser's own key.
pub fn offerable(device: &Device, web_key: &PublicKey) -> bool {
    device.kind == DeviceKind::Daemon && device.pubkey != *web_key
}

/// `device` as a vault member: its identity and the key agreement key
/// it signed. Refused when the signature doesn't check out.
pub fn member(device: &Device) -> Result<Member, String> {
    let kem_pk = device
        .kem_key
        .verify(&device.pubkey)
        .map_err(|_| "the device's key agreement key isn't signed by the device".to_string())?;
    Ok(Member {
        sign_id: device.pubkey,
        kem_pk: kem_pk.clone(),
    })
}

/// A vault this browser opened, with its members.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub vault: VaultItem,
    pub members: Vec<PublicKey>,
}

/// The vaults in `held` that `device` isn't a member of, in order.
pub fn missing<'a>(device: &PublicKey, held: &'a [Held]) -> Vec<&'a VaultItem> {
    held.iter()
        .filter(|h| !h.members.contains(device))
        .map(|h| &h.vault)
        .collect()
}

/// Every [`offerable`] roster device missing at least one vault in
/// `held`, with how many — what the sign-in prompt offers to fix.
pub fn devices_missing_vaults<'a>(
    roster: &'a [Device],
    web_key: &PublicKey,
    held: &[Held],
) -> Vec<(&'a Device, usize)> {
    roster
        .iter()
        .filter(|d| offerable(d, web_key))
        .map(|d| (d, missing(&d.pubkey, held).len()))
        .filter(|(_, n)| *n > 0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zim_core::vault::VaultId;
    use zim_crypto::{PrivateKey, Signed};
    use zim_did::KeyReach;

    fn device(key: &PrivateKey, kind: DeviceKind, label: &str) -> Device {
        Device {
            pubkey: key.public(),
            kem_key: key.signed_kem_key(),
            label: Some(label.to_string()),
            kind,
            reach: KeyReach::Peer,
            created_at: chrono::Utc::now(),
        }
    }

    fn held(seed: u8, name: &str, members: &[PublicKey]) -> Held {
        Held {
            vault: VaultItem {
                vault_id: format!("{seed:02x}").repeat(32).parse::<VaultId>().unwrap(),
                name: name.to_string(),
                hub: None,
            },
            members: members.to_vec(),
        }
    }

    #[test]
    fn alices_laptop_is_offered_the_vaults_it_is_not_a_member_of() {
        let (browser, laptop) = (PrivateKey::generate(), PrivateKey::generate());
        let held = [
            // Made in the browser before the laptop enrolled.
            held(1, "notes", &[browser.public()]),
            // Made after: genesis sealed to the laptop already.
            held(2, "photos", &[browser.public(), laptop.public()]),
        ];

        let names: Vec<&str> = missing(&laptop.public(), &held)
            .iter()
            .map(|v| v.name.as_str())
            .collect();

        assert_eq!(names, ["notes"]);
    }

    #[test]
    fn the_sign_in_prompt_names_each_daemon_still_missing_vaults() {
        let (browser, laptop, phone, tablet) = (
            PrivateKey::generate(),
            PrivateKey::generate(),
            PrivateKey::generate(),
            PrivateKey::generate(),
        );
        let roster = [
            device(&browser, DeviceKind::Web, "web key"),
            device(&laptop, DeviceKind::Daemon, "laptop"),
            device(&phone, DeviceKind::Daemon, "phone"),
            device(&tablet, DeviceKind::Web, "tablet browser"),
        ];
        let held = [
            held(1, "notes", &[browser.public(), phone.public()]),
            held(2, "photos", &[browser.public(), phone.public()]),
        ];

        let prompt = devices_missing_vaults(&roster, &browser.public(), &held);

        // The laptop lacks both; the phone has them; a browser key is
        // never offered vaults, this one least of all.
        assert_eq!(prompt.len(), 1);
        assert_eq!(prompt[0].0.pubkey, laptop.public());
        assert_eq!(prompt[0].1, 2);
    }

    #[test]
    fn a_link_naming_a_key_outside_alices_roster_selects_nothing() {
        let (browser, laptop, mallory) = (
            PrivateKey::generate(),
            PrivateKey::generate(),
            PrivateKey::generate(),
        );
        let roster = [
            device(&browser, DeviceKind::Web, "web key"),
            device(&laptop, DeviceKind::Daemon, "laptop"),
        ];

        assert_eq!(
            select(&roster, &laptop.public().to_hex()).map(|d| d.pubkey),
            Some(laptop.public())
        );
        assert!(select(&roster, &mallory.public().to_hex()).is_none());
        assert!(select(&roster, "not-a-key").is_none());
    }

    #[test]
    fn the_laptop_is_sealed_to_the_key_it_signed_and_never_to_a_swapped_one() {
        let (laptop, mallory) = (PrivateKey::generate(), PrivateKey::generate());
        let honest = device(&laptop, DeviceKind::Daemon, "laptop");

        let m = member(&honest).expect("signed by the laptop");
        assert_eq!(m.sign_id, laptop.public());
        assert_eq!(&m.kem_pk, honest.kem_key.verify(&laptop.public()).unwrap());

        // A hub that swaps in Mallory's key agreement key under the
        // laptop's name is caught: the laptop never signed it.
        let mut swapped = honest;
        swapped.kem_key = Signed::sign(mallory.kem().public(), &mallory);
        assert!(member(&swapped).is_err());
    }
}
