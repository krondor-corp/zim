//! Step 1: wait for the approved device to show up in the roster, then
//! work out what to offer it.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use yew::prelude::*;
use zim_core::vault::VaultId;
use zim_crypto::PublicKey;
use zim_wasm::device_share;
use zim_web::util::sleep;

use super::{web_key, Phase};
use crate::api::{fetch_devices, Device};
use crate::backend::held_vaults;
use zim_api::hub::VaultItem;

/// How often to look for the device in the roster while it signs in.
const POLL_MS: i32 = 2_000;
/// Give up waiting after a login code's lifetime (the hub's grant TTL).
const WAIT_MS: f64 = 10.0 * 60.0 * 1000.0;

/// Poll the roster for `key` until it's enrolled, then offer what it's
/// missing. Stops when the page goes away (`alive` cleared).
pub(super) async fn wait_for_device(
    key: String,
    phase: UseStateHandle<Phase>,
    checked: UseStateHandle<HashSet<VaultId>>,
    alive: Rc<Cell<bool>>,
) {
    if PublicKey::from_hex(key.trim()).is_err() {
        phase.set(Phase::Refused(
            "This link doesn't name a device key. Open it from the device approval page, \
             or pick a device on the Devices page."
                .into(),
        ));
        return;
    }
    let started = js_sys::Date::now();
    while alive.get() {
        let roster = match fetch_devices().await {
            Ok(r) => r,
            Err(e) => return phase.set(Phase::Failed(e)),
        };
        if let Some(device) = device_share::select(&roster, &key) {
            let offerable = web_key().is_ok_and(|me| device_share::offerable(device, &me));
            if !offerable {
                return phase.set(Phase::Refused(
                    "Only a signed-in zim daemon can be given vaults here. A browser finds \
                     your vaults on its own once it unlocks your web key."
                        .into(),
                ));
            }
            // Reading members opens every vault; that takes a moment.
            phase.set(Phase::Loading);
            let offer = match offer_for(device).await {
                Ok(o) => o,
                Err(e) => return phase.set(Phase::Failed(e)),
            };
            checked.set(offer.iter().map(|v| v.vault_id).collect());
            return phase.set(Phase::Review {
                device: device.clone(),
                offer,
            });
        }
        if js_sys::Date::now() - started > WAIT_MS {
            return phase.set(Phase::Refused(
                "This key isn't one of your account's devices, so nothing was shared with it. \
                 If you just approved it, check that its sign-in finished, then open this page \
                 again from the Devices page."
                    .into(),
            ));
        }
        phase.set(Phase::Waiting);
        sleep(POLL_MS).await;
    }
}

/// The vaults this browser holds that `device` doesn't.
async fn offer_for(device: &Device) -> Result<Vec<VaultItem>, String> {
    let held = held_vaults().await?;
    Ok(device_share::missing(&device.pubkey, &held)
        .into_iter()
        .cloned()
        .collect())
}
