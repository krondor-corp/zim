//! The vault Details panel: manifest metadata, members and sync peers, flagging
//! which keys are the signed-in user's own enrolled devices, and whether
//! the vault is published through the hub's public gateway.

use yew::prelude::*;

use zim_core::vault::VaultInfo;
use zim_crypto::PublicKey;
use zim_did::Did;

use zim_api::hub::{Device, DeviceKind};
use zim_api::Url;

use crate::backend::VaultBackend;
use crate::components::copy_button;

pub(crate) fn details_panel(meta: &VaultInfo, devices: &[Device], web_did: &str) -> Html {
    html! {
        <div class="card vault-details" style="padding:1rem;">
            <div style="display:grid;grid-template-columns:auto 1fr;gap:0.35rem 1rem;align-items:baseline;">
                <span class="muted">{ "name" }</span>
                <span>{ meta.name.clone() }</span>
                <span class="muted">{ "height" }</span>
                <span>{ meta.height }</span>
                <span class="muted">{ "vault id" }</span>
                <code style="word-break:break-all;font-size:0.72rem;">{ meta.id.to_string() }</code>
                <span class="muted">{ "manifest" }</span>
                <code style="word-break:break-all;font-size:0.72rem;">{ meta.manifest.to_string() }</code>
            </div>
            <h3 style="font-size:0.9rem;margin:1rem 0 0.5rem;">
                { format!("Members ({})", meta.members.len()) }
            </h3>
            <div style="display:flex;flex-direction:column;gap:0.4rem;">
                { for meta.members.iter().map(|m| member_row(m, devices, web_did, &meta.author)) }
            </div>
            if !meta.sync.is_empty() {
                <h3 style="font-size:0.9rem;margin:1rem 0 0.5rem;">
                    { format!("Synced to ({})", meta.sync.len()) }
                </h3>
                <p class="muted" style="margin:0 0 0.5rem;font-size:0.8rem;">
                    { "These hold the encrypted vault and pass it on. They cannot read it." }
                </p>
                <div style="display:flex;flex-direction:column;gap:0.4rem;">
                    { for meta.sync.iter().map(sync_row) }
                </div>
            }
        </div>
    }
}

const ROW: &str = "display:flex;align-items:center;gap:0.5rem;padding:0.5rem 0.6rem;border:1px solid hsl(var(--border));border-radius:var(--radius);";

fn member_row(key: &PublicKey, devices: &[Device], web_did: &str, author: &PublicKey) -> Html {
    let mine = device_for(devices, key);
    let is_author = key == author;
    // The web key's proper identity is the account `did:web`, not the
    // `did:key` the roster lists. Only swap when we can confirm this
    // member *is* our web key (its pubkey matches the web device).
    let is_web_key = mine.is_some_and(|d| d.kind == DeviceKind::Web);
    let did = if is_web_key && !web_did.is_empty() {
        web_did.to_string()
    } else {
        Did::from_key(key).to_string()
    };
    html! {
        <div style={ROW}>
            <code style="font-size:0.72rem;word-break:break-all;">{ did }</code>
            <span style="flex:1;"></span>
            if is_author {
                <span class="device-row__badge">{ "author" }</span>
            }
            if let Some(d) = mine {
                <span class="device-row__badge device-row__badge--master">{ own_label(d) }</span>
            } else {
                <span class="device-row__badge">{ "external" }</span>
            }
        </div>
    }
}

fn sync_row(key: &PublicKey) -> Html {
    html! {
        <div style={ROW}>
            <code style="font-size:0.72rem;word-break:break-all;">{ Did::from_key(key).to_string() }</code>
        </div>
    }
}

/// The account device holding `key`, if it's one of ours.
pub(crate) fn device_for<'a>(devices: &'a [Device], key: &PublicKey) -> Option<&'a Device> {
    devices.iter().find(|d| d.pubkey == *key)
}

pub(crate) fn own_label(d: &Device) -> String {
    match &d.label {
        Some(l) if !l.is_empty() => l.clone(),
        _ if d.kind == DeviceKind::Web => "your web key".to_string(),
        _ => "your daemon".to_string(),
    }
}

/// Where publishing stands, as the Publish section shows it.
#[derive(Clone, PartialEq)]
enum Publication {
    Loading,
    Unpublished,
    Published(Url),
    /// A publish or unpublish is in flight.
    Working,
    Failed(String),
}

#[derive(Properties, PartialEq)]
pub(crate) struct PublishingProps {
    pub backend: VaultBackend,
}

/// The Publish section: publish the open vault through the hub's public
/// gateway, show the link while it is, and unpublish. Key it by vault so
/// switching vaults starts over.
#[function_component(Publishing)]
pub(crate) fn publishing(props: &PublishingProps) -> Html {
    let state = use_state(|| Publication::Loading);
    {
        let backend = props.backend.clone();
        let state = state.clone();
        use_effect_with((), move |_| {
            yew::platform::spawn_local(async move {
                state.set(match backend.publication().await {
                    Ok(Some(url)) => Publication::Published(url),
                    Ok(None) => Publication::Unpublished,
                    Err(e) => Publication::Failed(e),
                });
            });
            || ()
        });
    }

    let publish = {
        let backend = props.backend.clone();
        let state = state.clone();
        Callback::from(move |_: MouseEvent| {
            let backend = backend.clone();
            let state = state.clone();
            state.set(Publication::Working);
            yew::platform::spawn_local(async move {
                state.set(match backend.publish().await {
                    Ok(url) => Publication::Published(url),
                    Err(e) => Publication::Failed(e),
                });
            });
        })
    };
    let unpublish = {
        let backend = props.backend.clone();
        let state = state.clone();
        Callback::from(move |_: MouseEvent| {
            let backend = backend.clone();
            let state = state.clone();
            state.set(Publication::Working);
            yew::platform::spawn_local(async move {
                state.set(match backend.unpublish().await {
                    Ok(()) => Publication::Unpublished,
                    Err(e) => Publication::Failed(e),
                });
            });
        })
    };

    let body = match &*state {
        Publication::Loading => html! { <span class="muted">{ "Loading\u{2026}" }</span> },
        Publication::Working => html! { <span class="muted">{ "Working\u{2026}" }</span> },
        Publication::Unpublished => html! {
            <>
                <p class="muted" style="margin:0 0 0.6rem;font-size:0.85rem;">
                    { "Anyone with the link can read every file in this vault, and it stays current as the vault changes." }
                </p>
                <button type="button" class="dialog__btn dialog__btn--primary" onclick={publish}>{ "Publish" }</button>
            </>
        },
        Publication::Published(url) => html! {
            <>
                <div style="display:flex;align-items:center;gap:0.5rem;margin-bottom:0.6rem;">
                    <a href={url.to_string()} target="_blank" rel="noopener noreferrer"
                        style="font-size:0.8rem;word-break:break-all;flex:1;">{ url.to_string() }</a>
                    { copy_button(url.as_str()) }
                </div>
                <button type="button" class="dialog__btn" onclick={unpublish}>{ "Unpublish" }</button>
            </>
        },
        Publication::Failed(e) => html! {
            <>
                <p style="margin:0 0 0.6rem;font-size:0.85rem;color:hsl(var(--destructive));word-break:break-word;">{ e.clone() }</p>
                <button type="button" class="dialog__btn" onclick={publish}>{ "Publish" }</button>
            </>
        },
    };
    html! {
        <div class="card vault-details" style="padding:1rem;">
            <h3 style="font-size:0.9rem;margin:0 0 0.5rem;">{ "Publish" }</h3>
            { body }
        </div>
    }
}
