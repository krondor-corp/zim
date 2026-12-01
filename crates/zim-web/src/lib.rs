//! zim's web UI: the vault workspace (tree, editor, history, palette)
//! as a Yew library, independent of where vaults come from. A host app
//! mounts [`App`] with its [`Backend`](backend::Backend) and its settings
//! page — `zim-hub/web` does, over the hub.
//!
//! Structure: `backend/` (the storage seam) · `util/` (helpers) ·
//! `components/` (presentational lib) · `layouts/` (page shells) ·
//! `pages/` (route targets) · `routes.rs` (URL → page). The platform-free
//! modules (`fuzzy`, `long_press`, `markdown`, `nav`, `rename`,
//! `save_queue`) have native unit tests (`cargo test --lib`).

pub mod backend;
pub mod components;
pub mod fuzzy;
pub mod layouts;
pub mod long_press;
pub mod markdown;
pub mod nav;
pub mod pages;
pub mod rename;
pub mod routes;
pub mod save_queue;
pub mod util;

use yew::prelude::*;
use yew_router::prelude::*;

use backend::BackendContext;
use routes::{switch, Route};

#[derive(Properties, PartialEq)]
pub struct AppProps {
    /// Where vaults come from.
    pub backend: BackendContext,
    /// The host's settings page, shown at [`Route::Settings`].
    pub settings: Html,
}

/// The vault UI, under the host's router.
#[function_component(App)]
pub fn app(props: &AppProps) -> Html {
    let settings = props.settings.clone();
    html! {
        <ContextProvider<BackendContext> context={props.backend.clone()}>
            <Switch<Route> render={move |route| switch(route, settings.clone())} />
        </ContextProvider<BackendContext>>
    }
}
