//! Desktop settings: this node instead of a hub account. Same shell as
//! the hub app's settings page — grouped nav, one
//! centred column — over what the local daemon reports: its identity and
//! versions, whether it's linked to a hub, its peers and its mounts.

use yew::platform::spawn_local;
use yew::prelude::*;
use yew_router::prelude::*;
use zim_desktop_ipc::Peer;
use zim_did::Did;

use zim_web::components::field;
use zim_web::components::icon::{icon, Icon};
use zim_web::routes::Route;

use crate::node::{boot_info, peers};
use crate::pages::connect::offer_hub_again;
use crate::pages::mounts::Mounts;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Node,
    Peers,
    Mounts,
}

#[function_component(NodeSettings)]
pub fn node_settings() -> Html {
    let tab = use_state(|| Tab::Node);
    let link = |target: Tab, glyph: &str, label: &str| -> Html {
        let onclick = {
            let tab = tab.clone();
            Callback::from(move |e: MouseEvent| {
                e.prevent_default();
                tab.set(target);
            })
        };
        html! {
            <a href="#" {onclick}
                class={classes!("settings-link", (*tab == target).then_some("settings-link--active"))}>
                <span class="settings-link__icon">{ glyph }</span>
                <span>{ label }</span>
            </a>
        }
    };
    let content = match *tab {
        Tab::Node => html! { <Node /> },
        Tab::Peers => html! { <Peers /> },
        Tab::Mounts => html! { <Mounts /> },
    };
    html! {
        <div class="settings-shell">
            <aside class="settings-nav">
                <Link<Route> to={Route::Workspace} classes="settings-nav__back">
                    <span class="settings-link__icon">{ icon(Icon::Back, None) }</span>
                    <span>{ "Back to app" }</span>
                </Link<Route>>
                <div class="settings-group">{ "This device" }</div>
                { link(Tab::Node, "\u{1F5A5}\u{FE0F}", "Node") }
                { link(Tab::Peers, "\u{1F465}", "Peers") }
                { link(Tab::Mounts, "\u{1F4C1}", "Mounts") }
            </aside>
            <main class="settings-main">
                <div class="settings-main__inner">{ content }</div>
            </main>
        </div>
    }
}

#[function_component(Node)]
fn node() -> Html {
    let Some(b) = boot_info() else {
        return html! { <p class="muted">{ "Not connected to the zim daemon." }</p> };
    };
    let did = Did::from_key(&b.peer_id).to_string();
    let home = b.home.display().to_string();
    let link_hub = Callback::from(|_: MouseEvent| offer_hub_again());
    html! {
        <>
            <span class="page-eyebrow">{ "settings" }</span>
            <h1>{ "Node" }</h1>
            <p class="page-lead">{ "The zim daemon this app is a window onto \u{2014} the same device the CLI uses." }</p>

            <section class="settings-card">
                <div class="settings-card__head">
                    <h2>{ "Identity" }</h2>
                    <p>{ "This device's key. Peers and vault shares name it." }</p>
                </div>
                <div class="settings-card__body">
                    { field("DID", &did, true) }
                    { field("Peer ID", &b.peer_id.to_hex(), true) }
                    { field("Data directory", &home, true) }
                </div>
            </section>

            <section class="settings-card">
                <div class="settings-card__head">
                    <h2>{ "Daemon" }</h2>
                    <p>{ "The app needs a daemon at its own version, or newer within the same major." }</p>
                </div>
                <div class="settings-card__body">
                    { field("Daemon version", &b.daemon_version, false) }
                    { field("App version", &b.app_version, false) }
                    { field("API port", &b.port.to_string(), false) }
                </div>
            </section>

            <section class="settings-card">
                <div class="settings-card__head">
                    <h2>{ "Hub" }</h2>
                    <p>
                        { if b.hub_linked {
                            "Linked: this device mirrors to a hub and is enrolled in your account."
                        } else {
                            "Not linked. A hub keeps a ciphertext mirror and lets your browser and phone reach your vaults."
                        } }
                    </p>
                </div>
                if !b.hub_linked {
                    <div class="settings-card__foot">
                        <button type="button" class="btn" onclick={link_hub}>{ "Link to a hub\u{2026}" }</button>
                    </div>
                }
            </section>
        </>
    }
}

#[function_component(Peers)]
fn peers_tab() -> Html {
    let list = use_state(|| None::<Result<Vec<Peer>, String>>);
    {
        let list = list.clone();
        use_effect_with((), move |_| {
            spawn_local(async move { list.set(Some(peers().await)) });
            || ()
        });
    }
    let body = match &*list {
        None => html! { <p class="muted">{ "Loading\u{2026}" }</p> },
        Some(Err(e)) => html! { <div class="error">{ e.clone() }</div> },
        Some(Ok(p)) if p.is_empty() => html! {
            <p class="muted">{ "No peers yet. Add one with " }<code>{ "zim peers add <nick> <did>" }</code>{ "." }</p>
        },
        Some(Ok(p)) => html! {
            <div style="display:flex;flex-direction:column;gap:0.4rem;">
                { for p.iter().map(peer_row) }
            </div>
        },
    };
    html! {
        <>
            <span class="page-eyebrow">{ "settings" }</span>
            <h1>{ "Peers" }</h1>
            <p class="page-lead">{ "Devices this node knows by name. Trusted peers are shared into the vaults it creates." }</p>
            <section class="settings-card">
                <div class="settings-card__body">{ body }</div>
            </section>
        </>
    }
}

fn peer_row(p: &Peer) -> Html {
    html! {
        <div style="display:flex;align-items:center;gap:0.5rem;padding:0.5rem 0.6rem;border:1px solid hsl(var(--border));border-radius:var(--radius);">
            <strong>{ p.nick.clone() }</strong>
            <code style="font-size:0.72rem;word-break:break-all;flex:1;">{ p.did.to_string() }</code>
            if p.trusted {
                <span class="device-row__badge device-row__badge--master">{ "trusted" }</span>
            }
        </div>
    }
}
