//! Desktop entry: what runs instead of the hub's sign-in + web-key gate
//! when the SPA is inside the Tauri shell. The app is "signed in" as the
//! local device — its daemon identity — so there's no account to load.
//!
//! Boot asks the shell to connect to the user's running daemon — the
//! app never starts one — and to check its version: an incompatible
//! daemon is a [`Stage::Failed`], a merely different one a dismissable
//! notice. With no hub linked it offers to pair; skipping is remembered
//! and vaults work locally.

use wasm_bindgen_futures::spawn_local;
use web_sys::HtmlInputElement;
use yew::prelude::*;
use yew_router::prelude::*;
use zim_api::desktop::{cmd, BootInfo, CommandError, LoginInfo, LoginStart, PairInfo};
use zim_api::Url;

use crate::api::Me;
use crate::backend::ipc::{call, call0};
use crate::layouts::OnboardingShell;
use crate::routes::{switch, Route};

#[derive(Clone, PartialEq)]
enum Stage {
    Booting,
    Failed(CommandError),
    /// No hub linked (and not skipped before): offer hub login.
    Offer,
    Pairing(Box<PairInfo>),
    Ready,
}

const HUB_SKIPPED_KEY: &str = "zim.desktop.hub_skipped";

fn storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|w| w.local_storage().ok().flatten())
}

fn hub_skipped() -> bool {
    storage()
        .and_then(|s| s.get_item(HUB_SKIPPED_KEY).ok().flatten())
        .is_some()
}

/// Forget a skipped hub offer and boot again, so the offer shows.
pub(crate) fn offer_hub_again() {
    if let Some(s) = storage() {
        let _ = s.remove_item(HUB_SKIPPED_KEY);
    }
    if let Some(w) = web_sys::window() {
        let _ = w.location().reload();
    }
}

fn remember_hub_skipped() {
    if let Some(s) = storage() {
        let _ = s.set_item(HUB_SKIPPED_KEY, "1");
    }
}

/// The identity the pages see: the local device, no hub account. The
/// fields are the hub's account shape; none apply here.
fn local_me() -> Me {
    Me {
        user_id: "local".into(),
        host: "localhost".into(),
        email: String::new(),
        did: String::new(),
        has_web_key: true,
    }
}

#[function_component(DesktopApp)]
pub fn desktop_app() -> Html {
    let stage = use_state(|| Stage::Booting);
    let attempt = use_state(|| 0u32);
    // What's typed in the hub field; parsed into a `Url` on connect.
    let hub_text = use_state(String::new);
    let error = use_state(|| None::<CommandError>);
    let bad_url = use_state(String::new);
    // Set when the daemon is a different (but usable) version.
    let version_note = use_state(|| None::<String>);
    // A login start is in flight: a second click would replace it.
    let starting = use_mut_ref(|| false);

    {
        let stage = stage.clone();
        let hub_text = hub_text.clone();
        let version_note = version_note.clone();
        use_effect_with(*attempt, move |_| {
            stage.set(Stage::Booting);
            spawn_local(async move {
                match call0::<BootInfo>(cmd::BOOT).await {
                    Ok(b) => {
                        crate::backend::node::set_boot(b.clone());
                        if let Ok(url) = call0::<Url>(cmd::DEFAULT_HUB).await {
                            hub_text.set(url.to_string());
                        }
                        version_note.set(b.version_differs().then(|| {
                            format!(
                                "This app is zim {}; your daemon is {}. Update the app to match.",
                                b.app_version, b.daemon_version
                            )
                        }));
                        stage.set(if !b.hub_linked && !hub_skipped() {
                            Stage::Offer
                        } else {
                            Stage::Ready
                        });
                    }
                    Err(e) => stage.set(Stage::Failed(e)),
                }
            });
            || ()
        });
    }

    let retry = {
        let attempt = attempt.clone();
        Callback::from(move |_: MouseEvent| attempt.set(*attempt + 1))
    };
    let skip = {
        let stage = stage.clone();
        Callback::from(move |_: MouseEvent| {
            remember_hub_skipped();
            stage.set(Stage::Ready)
        })
    };
    let dismiss_note = {
        let version_note = version_note.clone();
        Callback::from(move |_: MouseEvent| version_note.set(None))
    };
    let on_url = {
        let hub_text = hub_text.clone();
        Callback::from(move |e: InputEvent| {
            let input: HtmlInputElement = e.target_unchecked_into();
            hub_text.set(input.value());
        })
    };
    let connect = {
        let stage = stage.clone();
        let hub_text = hub_text.clone();
        let error = error.clone();
        let bad_url = bad_url.clone();
        let starting = starting.clone();
        Callback::from(move |_: MouseEvent| {
            if *starting.borrow() {
                return;
            }
            let hub_url = match Url::parse(hub_text.trim()) {
                Ok(u) => u,
                Err(e) => {
                    bad_url.set(format!("Not a valid hub URL: {e}"));
                    return;
                }
            };
            bad_url.set(String::new());
            error.set(None);
            *starting.borrow_mut() = true;
            let stage = stage.clone();
            let error = error.clone();
            let starting = starting.clone();
            spawn_local(async move {
                let started =
                    call::<_, PairInfo>(cmd::HUB_LOGIN_START, &LoginStart { hub_url }).await;
                *starting.borrow_mut() = false;
                match started {
                    Ok(pair) => {
                        stage.set(Stage::Pairing(Box::new(pair)));
                        // Blocks until the user approves on the hub.
                        match call0::<LoginInfo>(cmd::HUB_LOGIN_COMPLETE).await {
                            Ok(_) => {
                                crate::backend::node::mark_hub_linked();
                                stage.set(Stage::Ready)
                            }
                            Err(e) => {
                                error.set(Some(e));
                                stage.set(Stage::Offer);
                            }
                        }
                    }
                    Err(e) => error.set(Some(e)),
                }
            });
        })
    };

    let err_html = match (&*error, bad_url.is_empty()) {
        (Some(e), _) => html! { <div class="error">{ e.to_string() }</div> },
        (None, false) => html! { <div class="error">{ (*bad_url).clone() }</div> },
        (None, true) => Html::default(),
    };

    match &*stage {
        Stage::Ready => {
            let me = local_me();
            html! {
                <>
                    <BrowserRouter>
                        <Switch<Route> render={move |route| switch(route, &me)} />
                    </BrowserRouter>
                    if let Some(note) = &*version_note {
                        <div class="notice" role="status">
                            <span>{ note.clone() }</span>
                            <button type="button" class="notice__close" aria-label="Dismiss"
                                onclick={dismiss_note}>{ "\u{00D7}" }</button>
                        </div>
                    }
                </>
            }
        }
        Stage::Failed(e) => html! {
            <OnboardingShell>
                <div class="error">{ e.to_string() }</div>
                <button type="button" class="btn" onclick={retry}>{ "Try again" }</button>
            </OnboardingShell>
        },
        Stage::Offer => html! {
            <OnboardingShell>
                <h2>{ "Welcome to zim" }</h2>
                <p class="muted">
                    { "Your vaults live on this device. Pair with a hub to mirror them to your other devices \u{2014} or skip and do it later with " }
                    <code>{ "zim hub login" }</code>{ "." }
                </p>
                <label class="muted">{ "Hub" }</label>
                <input type="text" value={(*hub_text).clone()} oninput={on_url} />
                { err_html }
                <div style="display:flex;gap:0.5rem;margin-top:1rem;">
                    <button type="button" class="btn" onclick={connect}>{ "Connect to hub" }</button>
                    <button type="button" class="btn" onclick={skip}>{ "Skip for now" }</button>
                </div>
            </OnboardingShell>
        },
        Stage::Pairing(p) => html! {
            <OnboardingShell>
                <h2>{ "Approve this device" }</h2>
                <p class="muted">{ format!("Your browser should have opened {}. If not, open:", p.hub_url) }</p>
                <p><code style="word-break:break-all;">{ p.verification_url.to_string() }</code></p>
                <p class="muted">{ "and confirm the code" }</p>
                <p><code style="font-size:1.6rem;letter-spacing:0.15em;">{ p.code.clone() }</code></p>
                <p class="muted">{ "Waiting for approval\u{2026}" }</p>
            </OnboardingShell>
        },
        Stage::Booting => html! {
            <OnboardingShell><p class="muted">{ "Connecting to the zim daemon\u{2026}" }</p></OnboardingShell>
        },
    }
}
