//! `/devices/share?device=<key hex>` — share the account's existing
//! vaults with a newly enrolled device.
//!
//! A new device only gets vaults created after it enrolls (genesis seals
//! to the roster); the hub can't mint shares, but this browser's web key
//! holds every vault sealed to the roster and can. Nothing is granted
//! until the user confirms. Three steps:
//!
//! 1. **Waiting** — the device joins the roster on its next signed poll,
//!    a few seconds after Approve; poll for it, up to the login code's
//!    lifetime. The `device` parameter only *selects* a roster entry: a
//!    key that never shows up is refused, never sealed to.
//! 2. **Review** — the device as the approval page showed it, and the
//!    vaults it's missing (all ticked). "Share N vaults" or "Not now".
//! 3. **Progress** — one vault at a time: shared, already had it, or
//!    failed with a retry.
//!
//! The decisions are [`zim_wasm::device_share`]'s; the sealing is
//! [`crate::backend::share_vault`].

mod progress;
mod view;
mod wait;

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::*;
use zim_core::vault::VaultId;
use zim_crypto::PublicKey;
use zim_web::routes::Route;

use crate::api::Device;
use crate::routes::HubRoute;
use crate::util::{dismiss_share, origin};
use zim_api::hub::VaultItem;

use progress::{share_all, share_one, Action, Progress};
use view::{device_card, progress_card, review};
use wait::wait_for_device;

#[derive(Properties, PartialEq)]
pub struct Props {
    /// The `device` query parameter: the key to look for in the roster.
    pub device: String,
}

#[derive(Clone, PartialEq)]
enum Phase {
    Loading,
    Waiting,
    Refused(String),
    Failed(String),
    Review {
        device: Device,
        offer: Vec<VaultItem>,
    },
    Sharing {
        device: Device,
    },
}

#[function_component(DeviceShare)]
pub fn device_share(props: &Props) -> Html {
    let phase = use_state(|| Phase::Loading);
    let checked = use_state(HashSet::<VaultId>::new);
    let progress = use_reducer(Progress::default);
    let navigator = use_navigator();

    {
        let phase = phase.clone();
        let checked = checked.clone();
        use_effect_with(props.device.clone(), move |key| {
            let alive = Rc::new(Cell::new(true));
            spawn_local(wait_for_device(key.clone(), phase, checked, alive.clone()));
            move || alive.set(false)
        });
    }

    let body = match &*phase {
        Phase::Loading => html! { <p class="muted">{ "Checking your vaults\u{2026}" }</p> },
        Phase::Waiting => html! {
            <section class="settings-card">
                <div class="settings-card__body">
                    <p>{ "Waiting for the device to finish signing in\u{2026}" }</p>
                    <p class="muted">
                        { "It joins your account a few seconds after you approve it. Keep " }
                        <code>{ "zim hub login" }</code>{ " running until it says it's done." }
                    </p>
                </div>
            </section>
        },
        Phase::Refused(msg) | Phase::Failed(msg) => {
            html! { <div class="error">{ msg.clone() }</div> }
        }
        Phase::Review { device, offer } => {
            let toggle = {
                let checked = checked.clone();
                Callback::from(move |id: VaultId| {
                    let mut next = (*checked).clone();
                    if !next.remove(&id) {
                        next.insert(id);
                    }
                    checked.set(next);
                })
            };
            let selected: Vec<VaultItem> = offer
                .iter()
                .filter(|v| checked.contains(&v.vault_id))
                .cloned()
                .collect();
            let on_share = {
                let phase = phase.clone();
                let progress = progress.clone();
                let device = device.clone();
                let selected = selected.clone();
                Callback::from(move |_: MouseEvent| {
                    phase.set(Phase::Sharing {
                        device: device.clone(),
                    });
                    progress.dispatch(Action::Start(selected.clone()));
                    spawn_local(share_all(
                        device.clone(),
                        selected.clone(),
                        progress.clone(),
                    ));
                })
            };
            let on_not_now = {
                let key = device.pubkey.to_hex();
                let navigator = navigator.clone();
                Callback::from(move |_: MouseEvent| {
                    dismiss_share(&key);
                    if let Some(n) = &navigator {
                        n.push(&Route::Vaults);
                    }
                })
            };
            html! {
                <>
                    { device_card(device) }
                    { review(offer, &checked, toggle, selected.len(), on_share, on_not_now) }
                </>
            }
        }
        Phase::Sharing { device } => {
            let retry = {
                let progress = progress.clone();
                let device = device.clone();
                // `progress` here is this render's state, so the row is current.
                Callback::from(move |i: usize| {
                    if let Some((vault, _)) = progress.rows.get(i) {
                        spawn_local(share_one(
                            device.clone(),
                            i,
                            vault.vault_id,
                            progress.clone(),
                        ));
                    }
                })
            };
            html! {
                <>
                    { device_card(device) }
                    { progress_card(&progress, retry) }
                </>
            }
        }
    };

    html! {
        <>
            <span class="page-eyebrow">{ "devices" }</span>
            <h1>{ "Share vaults with a device" }</h1>
            <p class="page-lead">
                { "A new device only gets vaults created after it signs in. Share the ones you \
                   already have with it here \u{2014} nothing is shared until you confirm." }
            </p>
            { body }
        </>
    }
}

/// Open this page for `device`, from anywhere in the app.
pub fn open(navigator: &Navigator, device: &PublicKey) {
    let _ = navigator.push_with_query(&HubRoute::DeviceShare, &[("device", device.to_hex())]);
}

/// This browser's unlocked web key for this hub.
pub fn web_key() -> Result<PublicKey, String> {
    let hex = zim_wasm::public_key_hex(&origin()).map_err(|_| "web key is locked".to_string())?;
    PublicKey::from_hex(&hex).map_err(|e| e.to_string())
}
