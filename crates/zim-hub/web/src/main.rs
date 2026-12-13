//! The hub's web app: [`zim_web`]'s vault UI over the hub.
//!
//! A Rust/WASM SPA that consumes `zim-hub-wasm` as an SDK (`HubClient` /
//! `WasmFs` / crypto called directly as Rust) behind `zim_web`'s
//! `Backend` seam ([`backend::HubBackend`]). The hub owns sign-in (its
//! server-rendered `/auth/*` pages), the session cookie, and the JSON API —
//! it only serves this app to signed-in, approved users. The app owns key
//! custody (the web-key gate) and the vault UI.
//!
//! Structure: `api/` (typed hub client) · `backend/` (the hub's
//! `Backend`) · `layouts/` (account, sign-out) · `pages/` (gate, settings, devices, the device-share wizard, admin) · `routes/`
//! (admin, else the vault UI) · `util/` (helpers). `main.rs` only loads
//! the user, runs the web-key gate, and mounts the router (and the
//! sign-in prompt to share vaults with devices missing them).

mod api;
mod backend;
mod layouts;
mod pages;
mod routes;
mod util;

use std::rc::Rc;

use api::Me;
use backend::HubBackend;
use layouts::{Account, SignOutItem};
use pages::gate::KeyGate;
use pages::share_prompt::SharePrompt;
use routes::{switch, HubRoute};
use zim_web::backend::BackendContext;
use zim_web::layouts::{HostMenu, OnboardingShell};

use wasm_bindgen_futures::spawn_local;
use yew::prelude::*;
use yew_router::prelude::*;

#[function_component(HubApp)]
fn hub_app() -> Html {
    // `None` = loading; `Some(None)` = unauthenticated; `Some(Some)` = user.
    let me = use_state(|| None::<Option<Me>>);
    let ready = use_state(|| false);
    // The vault UI's backend, built once per signed-in user.
    let backend = use_memo(me.as_ref().and_then(|m| m.clone()), |me: &Option<Me>| {
        me.as_ref()
            .map(|me| BackendContext(Rc::new(HubBackend::new(me))))
    });

    {
        let me = me.clone();
        use_effect_with((), move |_| {
            let me = me.clone();
            spawn_local(async move {
                me.set(Some(api::fetch_me().await.unwrap_or(None)));
            });
            || ()
        });
    }

    let user = match &*me {
        None => {
            return html! {
                <OnboardingShell><p class="muted">{ "Loading\u{2026}" }</p></OnboardingShell>
            };
        }
        Some(None) => {
            // The hub only serves this app with a session, so this is one
            // that expired mid-use: sign in again, then come back here.
            if let Some(w) = web_sys::window() {
                let loc = w.location();
                let here = format!(
                    "{}{}",
                    loc.pathname().unwrap_or_default(),
                    loc.search().unwrap_or_default()
                );
                let next = String::from(js_sys::encode_uri_component(&here));
                let _ = loc.set_href(&format!("/auth/login?next={next}"));
            }
            return html! {};
        }
        Some(Some(user)) => user.clone(),
    };

    // Blocking web-key gate before the app.
    if !*ready {
        let on_ready = {
            let ready = ready.clone();
            Callback::from(move |_| ready.set(true))
        };
        return html! {
            <OnboardingShell account={html! { <Account email={user.email.clone()} /> }}>
                <KeyGate me={user} {on_ready} />
            </OnboardingShell>
        };
    }

    let Some(backend) = (*backend).clone() else {
        return html! {};
    };
    html! {
        <ContextProvider<HostMenu> context={HostMenu(html! { <SignOutItem /> })}>
            <BrowserRouter>
                <Switch<HubRoute> render={move |route| switch(route, &user, &backend)} />
                <SharePrompt />
            </BrowserRouter>
        </ContextProvider<HostMenu>>
    }
}

fn main() {
    console_error_panic_hook::set_once();
    yew::Renderer::<HubApp>::new().render();
}
