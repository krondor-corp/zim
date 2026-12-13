//! The sign-in prompt: once the web key is unlocked, check whether any of
//! the account's devices is missing a vault this browser holds, and if so
//! offer the device-share wizard in a dismissable notice. Covers a wizard
//! that was skipped or interrupted, and a device approved from a tab that
//! was then closed. Only offers — nothing is shared from here.
//!
//! "Not now" (here or in the wizard) is remembered per device for the
//! browser session; the Devices page's "Share vaults" stays available.

use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::*;
use zim_wasm::device_share;

use crate::api::{fetch_devices, Device};
use crate::backend::held_vaults;
use crate::pages::device_share::{open, web_key};
use crate::routes::HubRoute;
use crate::util::{dismiss_share, share_dismissed};

#[function_component(SharePrompt)]
pub fn share_prompt() -> Html {
    // The first device still missing vaults, and how many.
    let offer = use_state(|| None::<(Device, usize)>);
    let navigator = use_navigator();
    let route = use_route::<HubRoute>();

    {
        let offer = offer.clone();
        use_effect_with((), move |_| {
            spawn_local(async move {
                if let Ok(found) = first_missing().await {
                    offer.set(found);
                }
            });
            || ()
        });
    }

    // The wizard itself is open: don't offer it on top of itself.
    if route == Some(HubRoute::DeviceShare) {
        return html! {};
    }
    let Some((device, n)) = (*offer).clone() else {
        return html! {};
    };

    let label = device
        .label
        .clone()
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| format!("device {}", &device.pubkey.to_hex()[..8]));
    let on_open = {
        let offer = offer.clone();
        let key = device.pubkey;
        Callback::from(move |_: MouseEvent| {
            offer.set(None);
            if let Some(n) = &navigator {
                open(n, &key);
            }
        })
    };
    let on_dismiss = {
        let offer = offer.clone();
        let key = device.pubkey.to_hex();
        Callback::from(move |_: MouseEvent| {
            dismiss_share(&key);
            offer.set(None);
        })
    };

    html! {
        <div class="notice" role="status">
            <span>
                { format!("{label} is missing {n} of your vault{}.", if n == 1 { "" } else { "s" }) }
            </span>
            <button type="button" class="btn" onclick={on_open}>{ "Share vaults" }</button>
            <button type="button" class="notice__close" aria-label="Not now" onclick={on_dismiss}>
                { "\u{00D7}" }
            </button>
        </div>
    }
}

/// The first rostered device, not dismissed this session, that lacks a
/// vault this browser holds.
async fn first_missing() -> Result<Option<(Device, usize)>, String> {
    let web_key = web_key()?;
    let roster = fetch_devices().await?;
    let dismissed = share_dismissed();
    // Reading members means opening every vault: skip it when there is
    // no other device to offer anything to.
    if !roster
        .iter()
        .any(|d| d.pubkey != web_key && !dismissed.contains(&d.pubkey.to_hex()))
    {
        return Ok(None);
    }
    let held = held_vaults().await?;
    Ok(
        device_share::devices_missing_vaults(&roster, &web_key, &held)
            .into_iter()
            .find(|(d, _)| !dismissed.contains(&d.pubkey.to_hex()))
            .map(|(d, n)| (d.clone(), n)),
    )
}
