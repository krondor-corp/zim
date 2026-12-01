//! The hub app's chrome around `zim_web`'s layouts: the signed-in
//! account and signing out (a hub session).

use yew::prelude::*;

/// "Sign out" as a header-menu item. Logout is POST-only (a GET link
/// would make it CSRF-trivial), so this is a one-button form. The click
/// doesn't bubble: the menu's close-on-click would re-render and could
/// drop the form before the browser submits it.
#[function_component(SignOutItem)]
pub fn sign_out_item() -> Html {
    let keep_open = Callback::from(|e: MouseEvent| e.stop_propagation());
    html! {
        <form method="post" action="/auth/logout" style="margin:0;">
            <button type="submit" class="app-menu__item" onclick={keep_open}>{ "Sign out" }</button>
        </form>
    }
}

#[derive(Properties, PartialEq)]
pub struct AccountProps {
    pub email: String,
}

/// The onboarding bar's account slot: who's signed in, and sign out.
#[function_component(Account)]
pub fn account(props: &AccountProps) -> Html {
    html! {
        <span class="onb__who">
            <span class="dim">{ props.email.clone() }</span>
            <form method="post" action="/auth/logout" style="margin:0;">
                <button type="submit" class="onb__signout">{ "Sign out" }</button>
            </form>
        </span>
    }
}
