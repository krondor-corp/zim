//! URL routes → pages. Each page is wrapped in its layout here; pages
//! themselves render only their content.

use yew::prelude::*;
use yew_router::prelude::*;
use zim_core::vault::VaultId;

use crate::layouts::PackChrome;
use crate::pages;

#[derive(Clone, Routable, PartialEq)]
pub enum Route {
    #[at("/")]
    Workspace,
    /// The vault picker ("Open a vault").
    #[at("/vaults")]
    Vaults,
    #[at("/v/:id")]
    Vault { id: VaultId },
    /// The host app's settings page.
    #[at("/settings")]
    Settings,
    #[not_found]
    #[at("/404")]
    NotFound,
}

/// Render the page for `route`. The settings page is the host app's
/// (`settings`); every other page is this crate's.
pub fn switch(route: Route, settings: Html) -> Html {
    match route {
        Route::Workspace => html! {
            <PackChrome crumb="vaults">
                <pages::workspace::Workspace />
            </PackChrome>
        },
        Route::Vaults => html! {
            <PackChrome crumb="vaults">
                <pages::vaults::Vaults />
            </PackChrome>
        },
        // The vault workspace is pack's editor-layout: its own fixed
        // header + tree + document chrome, no AppShell sidebar.
        Route::Vault { id } => html! {
            <pages::vault::VaultTree vault_id={id} />
        },
        Route::Settings => html! {
            <PackChrome crumb="settings">
                { settings }
            </PackChrome>
        },
        Route::NotFound => html! { <pages::not_found::NotFound /> },
    }
}
