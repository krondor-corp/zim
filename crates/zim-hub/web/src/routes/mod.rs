//! The hub app's own routes, ahead of the vault UI's: everything
//! [`HubRoute::Admin`] doesn't match is [`zim_web::App`]'s.

use yew::prelude::*;
use yew_router::prelude::*;
use zim_api::hub::Me;
use zim_web::backend::BackendContext;
use zim_web::layouts::PackChrome;
use zim_web::App;

use crate::pages;

#[derive(Clone, Routable, PartialEq)]
pub enum HubRoute {
    #[at("/admin")]
    Admin,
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
        HubRoute::App => html! {
            <App backend={backend.clone()}
                settings={html! { <pages::settings::Settings me={me.clone()} /> }} />
        },
    }
}
