//! The desktop app's web side: [`zim_web`]'s vault UI over the user's
//! own zim daemon, reached through the Tauri shell (`crates/zim-desktop`).
//!
//! The app is the local device — its daemon identity — so there's no hub
//! sign-in or web-key gate. [`pages::connect`] asks the shell to connect
//! to the daemon (it never starts one) and check its version, offers to
//! pair with a hub, then mounts the vault UI over [`backend::DesktopBackend`].
//!
//! Structure: `ipc/` (Tauri `invoke`, typed by `zim-desktop-ipc`) ·
//! `backend/` (the desktop `Backend`) · `node/` (what boot learned about
//! the daemon) · `pages/` (connect, node settings).

mod backend;
mod ipc;
mod node;
mod pages;

use pages::connect::Connect;

fn main() {
    console_error_panic_hook::set_once();
    yew::Renderer::<Connect>::new().render();
}
