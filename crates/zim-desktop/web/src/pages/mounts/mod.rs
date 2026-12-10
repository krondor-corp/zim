//! The Mounts settings tab: the daemon's FUSE mounts, each a vault shown
//! as a folder. Add one (vault + folder + flags), start or stop it,
//! change its flags, remove it.

use std::path::PathBuf;

use yew::platform::spawn_local;
use yew::prelude::*;
use zim_desktop_ipc::{cmd, AddMount, CommandError, Mount, MountRef, SetMount};

use crate::ipc::{call, call0};

mod add;
mod row;

use add::AddForm;
use row::mount_row;

/// What the list shows: still loading, the mounts, or why there are none.
#[derive(Clone, PartialEq)]
enum Listing {
    Loading,
    Ready(Vec<Mount>),
    Unavailable,
    Failed(String),
}

async fn load() -> Listing {
    match call0::<Vec<Mount>>(cmd::MOUNT_LIST).await {
        Ok(m) => Listing::Ready(m),
        Err(CommandError::MountsUnavailable) => Listing::Unavailable,
        Err(e) => Listing::Failed(e.to_string()),
    }
}

#[function_component(Mounts)]
pub fn mounts() -> Html {
    let listing = use_state(|| Listing::Loading);
    let error = use_state(|| None::<String>);
    let reload = {
        let listing = listing.clone();
        Callback::from(move |_: ()| {
            let listing = listing.clone();
            spawn_local(async move { listing.set(load().await) });
        })
    };
    {
        let reload = reload.clone();
        use_effect_with((), move |_| {
            reload.emit(());
            || ()
        });
    }
    // Run one mount command, then refresh the list or show its error.
    let act = {
        let reload = reload.clone();
        let error = error.clone();
        Callback::from(move |op: MountOp| {
            let reload = reload.clone();
            let error = error.clone();
            spawn_local(async move {
                match op.run().await {
                    Ok(()) => {
                        error.set(None);
                        reload.emit(());
                    }
                    Err(e) => error.set(Some(e.to_string())),
                }
            });
        })
    };

    let body = match &*listing {
        Listing::Loading => html! { <p class="muted">{ "Loading\u{2026}" }</p> },
        Listing::Unavailable => html! {
            <p class="muted">{ CommandError::MountsUnavailable.to_string() }</p>
        },
        Listing::Failed(e) => html! { <div class="error">{ e.clone() }</div> },
        Listing::Ready(m) if m.is_empty() => html! {
            <p class="muted">{ "No mounts yet." }</p>
        },
        Listing::Ready(m) => html! {
            <div>{ for m.iter().map(|m| mount_row(m, &act)) }</div>
        },
    };
    html! {
        <>
            <span class="page-eyebrow">{ "settings" }</span>
            <h1>{ "Mounts" }</h1>
            <p class="page-lead">{ "A mounted vault is a folder on this computer: files you change there are saved to the vault." }</p>
            if let Some(e) = &*error {
                <div class="error">{ e.clone() }</div>
            }
            <section class="settings-card">
                <div class="settings-card__body">{ body }</div>
            </section>
            if matches!(*listing, Listing::Ready(_)) {
                <AddForm on_add={act} />
            }
        </>
    }
}

/// One mount command from the page.
pub(super) enum MountOp {
    Add(AddMount),
    Set(SetMount),
    Start(PathBuf),
    Stop(PathBuf),
    Remove(PathBuf),
}

impl MountOp {
    async fn run(self) -> Result<(), CommandError> {
        let at = |mountpoint| MountRef { mountpoint };
        match self {
            Self::Add(a) => call::<_, Mount>(cmd::MOUNT_ADD, &a).await.map(drop),
            Self::Set(s) => call::<_, Mount>(cmd::MOUNT_SET, &s).await.map(drop),
            Self::Start(p) => call::<_, Mount>(cmd::MOUNT_START, &at(p)).await.map(drop),
            Self::Stop(p) => call(cmd::MOUNT_STOP, &at(p)).await,
            Self::Remove(p) => call(cmd::MOUNT_REMOVE, &at(p)).await,
        }
    }
}
