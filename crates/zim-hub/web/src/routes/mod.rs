//! The hub app's own routes, ahead of the vault UI's: everything
//! [`HubRoute::Admin`] and [`HubRoute::DeviceShare`] don't match is
//! [`zim_web::App`]'s.

use yew::prelude::*;
use yew_router::prelude::*;
use zim_api::hub::Me;
use zim_web::backend::BackendContext;
use zim_web::layouts::PackChrome;
use zim_web::App;

use crate::pages;
use crate::util::query_param;

#[derive(Clone, Routable, PartialEq)]
pub enum HubRoute {
    #[at("/admin")]
    Admin,
    /// Share existing vaults with a device: `?device=<key hex>`.
    #[at("/devices/share")]
    DeviceShare,
    /// Every other path: the vault UI routes it.
    #[not_found]
    #[at("/404")]
    App,
}

/// Render the page for `route`. `me` is threaded in from the
/// authenticated app so pages don't each re-fetch it.
pub fn switch(route: HubRoute, me: &Me, backend: &BackendContext) -> Html {
    match route {
        HubRoute::Admin => html! {
            <PackChrome crumb="admin">
                <pages::admin::Admin />
            </PackChrome>
        },
        HubRoute::DeviceShare => html! {
            <PackChrome crumb="devices">
                <pages::device_share::DeviceShare device={query_param("device").unwrap_or_default()} />
            </PackChrome>
        },
        HubRoute::App => html! {
            <App backend={backend.clone()}
                settings={html! { <pages::settings::Settings me={me.clone()} /> }} />
        },
    }
}
