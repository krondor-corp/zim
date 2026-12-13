//! The wizard's cards: the device, the review checklist, the progress.

use std::collections::HashSet;

use yew::prelude::*;
use yew_router::prelude::*;
use zim_core::vault::VaultId;
use zim_web::routes::Route;

use super::progress::{Progress, Status};
use crate::api::Device;
use zim_api::hub::VaultItem;

/// The device as the approval page showed it, so the user can match it.
pub(super) fn device_card(d: &Device) -> Html {
    let label = d
        .label
        .clone()
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| "Unnamed device".to_string());
    html! {
        <section class="settings-card">
            <div class="settings-card__body">
                <div class="field">
                    <label>{ "Device" }</label>
                    <input type="text" value={label} readonly=true />
                </div>
                <div class="field">
                    <label>{ "Kind" }</label>
                    <input type="text" value={d.kind.as_str()} readonly=true />
                </div>
                <div class="field">
                    <label>{ "Public key" }</label>
                    <input type="text" class="mono" value={d.pubkey.to_hex()} readonly=true />
                </div>
            </div>
        </section>
    }
}

pub(super) fn review(
    offer: &[VaultItem],
    checked: &HashSet<VaultId>,
    toggle: Callback<VaultId>,
    n: usize,
    on_share: Callback<MouseEvent>,
    on_not_now: Callback<MouseEvent>,
) -> Html {
    if offer.is_empty() {
        return html! {
            <section class="settings-card">
                <div class="settings-card__body">
                    <p>{ "This device already has every vault this browser holds." }</p>
                    { limits() }
                </div>
                <div class="settings-card__foot">
                    <Link<Route> to={Route::Vaults} classes="btn">{ "Done" }</Link<Route>>
                </div>
            </section>
        };
    }
    html! {
        <section class="settings-card">
            <div class="settings-card__head">
                <h2>{ "Vaults this device is missing" }</h2>
                <p>{ "It gets full access to each one you share, like any share." }</p>
            </div>
            <div class="settings-card__body share-list">
                { for offer.iter().map(|v| {
                    let id = v.vault_id;
                    let toggle = toggle.clone();
                    html! {
                        <label class="share-row">
                            <input type="checkbox" checked={checked.contains(&id)}
                                onchange={Callback::from(move |_: Event| toggle.emit(id))} />
                            <span class="share-row__name">{ v.name.clone() }</span>
                        </label>
                    }
                }) }
                { limits() }
            </div>
            <div class="settings-card__foot">
                <button type="button" class="btn" onclick={on_not_now}>{ "Not now" }</button>
                <button type="button" class="btn btn-primary" disabled={n == 0} onclick={on_share}>
                    { format!("Share {n} vault{}", if n == 1 { "" } else { "s" }) }
                </button>
            </div>
        </section>
    }
}

fn limits() -> Html {
    html! {
        <p class="muted share-note">
            { "Only vaults this browser holds are listed. A vault made with " }
            <code>{ "zim vault create --private" }</code>
            { ", or on a daemon that isn't signed in to this hub, still needs " }
            <code>{ "zim vault shares add <vault> <did>" }</code>
            { " from a device that has it." }
        </p>
    }
}

pub(super) fn progress_card(progress: &Progress, retry: Callback<usize>) -> Html {
    let done = progress
        .rows
        .iter()
        .all(|(_, s)| !matches!(s, Status::Queued | Status::Sharing));
    let shared = progress
        .rows
        .iter()
        .filter(|(_, s)| matches!(s, Status::Shared | Status::Already))
        .count();
    let failed = progress
        .rows
        .iter()
        .filter(|(_, s)| matches!(s, Status::Failed(_)))
        .count();
    html! {
        <section class="settings-card">
            <div class="settings-card__head">
                <h2>{ if done { "Done" } else { "Sharing\u{2026}" } }</h2>
            </div>
            <div class="settings-card__body share-list">
                { for progress.rows.iter().enumerate().map(|(i, (v, s))| {
                    let retry = retry.clone();
                    html! {
                        <div class="share-row">
                            <span class="share-row__name">{ v.name.clone() }</span>
                            <span class="share-row__status">{ status_text(s) }</span>
                            if matches!(s, Status::Failed(_)) {
                                <button type="button" class="btn share-row__retry"
                                    onclick={Callback::from(move |_: MouseEvent| retry.emit(i))}>
                                    { "Retry" }
                                </button>
                            }
                        </div>
                    }
                }) }
                if done {
                    <p class="share-note">
                        { format!(
                            "Shared {shared} of {} vault{}{}. ",
                            progress.rows.len(),
                            if progress.rows.len() == 1 { "" } else { "s" },
                            if failed > 0 { format!(", {failed} failed") } else { String::new() },
                        ) }
                        { "The device pulls them on its own while it's online. If it was offline, \
                           it gets each vault the next time that vault changes." }
                    </p>
                }
            </div>
            if done {
                <div class="settings-card__foot">
                    <Link<Route> to={Route::Vaults} classes="btn btn-primary">{ "Done" }</Link<Route>>
                </div>
            }
        </section>
    }
}

fn status_text(s: &Status) -> String {
    match s {
        Status::Queued => "waiting".into(),
        Status::Sharing => "sharing\u{2026}".into(),
        Status::Shared => "shared".into(),
        Status::Already => "already shared".into(),
        Status::Failed(e) => format!("failed: {e}"),
    }
}
