//! Layout library — the page shells. A layout wraps a page's content with
//! chrome (nav, topbar); pages render only their content.

use yew::prelude::*;
use yew_router::prelude::*;

use crate::routes::Route;

/// The host app's own header-menu items (the hub's "Sign out"), shown
/// after the vault UI's. The host provides it as context around its
/// router; without one, the menus show only the vault UI's items.
#[derive(Clone, Default, PartialEq)]
pub struct HostMenu(pub Html);

/// The [`HostMenu`] items, if the host provided any.
#[function_component(HostMenuItems)]
pub fn host_menu_items() -> Html {
    use_context::<HostMenu>().unwrap_or_default().0
}

/// Centered, chrome-light shell for pre-app states (loading, a gate, a
/// connect screen).
#[derive(Properties, PartialEq)]
pub struct OnboardingShellProps {
    /// The host's account slot at the bar's right (who's signed in).
    #[prop_or_default]
    pub account: Html,
    pub children: Html,
}

#[function_component(OnboardingShell)]
pub fn onboarding_shell(props: &OnboardingShellProps) -> Html {
    html! {
        <div class="onb">
            <header class="onb__bar">
                <span class="onb__brand">{ "zim" }</span>
                { props.account.clone() }
            </header>
            <main class="onb__main"><div class="onb__inner">{ props.children.clone() }</div></main>
        </div>
    }
}

/// A header dropdown (pack's app-menu) as Yew state instead of a
/// native `<details>`: in an SPA the DOM survives navigation, so a
/// details element would stay open across route changes. Clicking the
/// backdrop or ANY item closes it (items still navigate — close piggy-
/// backs on the bubbled click).
#[derive(Properties, PartialEq)]
pub struct HeaderMenuProps {
    /// The trigger's content (the menu icon, crumb text, …).
    pub trigger: Html,
    /// Extra classes on the wrapper (e.g. `vault-switch`).
    #[prop_or_default]
    pub class: Classes,
    /// Trigger classes; defaults to the icon-button look.
    #[prop_or("app-menu__trigger".into())]
    pub trigger_class: Classes,
    pub children: Html,
}

#[function_component(HeaderMenu)]
pub fn header_menu(props: &HeaderMenuProps) -> Html {
    let open = use_state(|| false);
    let toggle = {
        let open = open.clone();
        Callback::from(move |_: MouseEvent| open.set(!*open))
    };
    let close = {
        let open = open.clone();
        Callback::from(move |_: MouseEvent| open.set(false))
    };
    html! {
        <div class={classes!("app-menu", props.class.clone(), (*open).then_some("app-menu--open"))}>
            <button type="button" class={props.trigger_class.clone()} onclick={toggle}>
                { props.trigger.clone() }
            </button>
            if *open {
                <div style="position:fixed;inset:0;z-index:59;" onclick={close.clone()}></div>
                <nav class="app-menu__list" onclick={close}>
                    { props.children.clone() }
                </nav>
            }
        </div>
    }
}

/// The header menu's hamburger icon. Inline SVG, not the U+2630 glyph:
/// iOS system fonts lack that codepoint and render a missing-glyph box.
pub fn menu_icon() -> Html {
    html! {
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor"
            stroke-width="1.5" stroke-linecap="round" role="img" aria-label="Menu">
            <path d="M2.5 4h11M2.5 8h11M2.5 12h11" />
        </svg>
    }
}

/// Pack's slim chrome for non-vault pages (Settings, Workspace, …):
/// the same fixed app-header the vault workspace renders, wrapping a
/// centered content column. One design language everywhere.
#[derive(Properties, PartialEq)]
pub struct PackChromeProps {
    /// Breadcrumb label for the header's left slot.
    pub crumb: String,
    pub children: Html,
}

#[function_component(PackChrome)]
pub fn pack_chrome(props: &PackChromeProps) -> Html {
    html! {
        <>
            <header class="app-header">
                <HeaderMenu trigger={menu_icon()}>
                    <Link<Route> to={Route::Vaults} classes="app-menu__item">{ "Open a vault" }</Link<Route>>
                    <Link<Route> to={Route::Settings} classes="app-menu__item">{ "Settings" }</Link<Route>>
                    <HostMenuItems />
                </HeaderMenu>
                <div class="app-header__slot app-header__slot--left">
                    <span class="app-header__crumb app-header__crumb--current">{ props.crumb.clone() }</span>
                </div>
                <div class="app-header__slot app-header__slot--right"></div>
            </header>
            <main class="pack-main">
                { props.children.clone() }
            </main>
        </>
    }
}
