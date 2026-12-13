//! The form that adds a mount: a vault, a folder from the system picker,
//! and its two flags.

use std::path::PathBuf;

use web_sys::{HtmlInputElement, HtmlSelectElement};
use yew::platform::spawn_local;
use yew::prelude::*;
use zim_api::hub::VaultItem;
use zim_core::vault::VaultId;
use zim_desktop_ipc::{cmd, AddMount};

use super::MountOp;
use crate::ipc::call0;

#[derive(Properties, PartialEq)]
pub(super) struct AddProps {
    pub on_add: Callback<MountOp>,
}

/// Pick a vault and a folder; mount it there.
#[function_component(AddForm)]
pub(super) fn add_form(props: &AddProps) -> Html {
    let vaults = use_state(Vec::<VaultItem>::new);
    let vault = use_state(|| None::<VaultId>);
    let folder = use_state(|| None::<PathBuf>);
    let read_only = use_state(|| false);
    let auto_mount = use_state(|| true);
    {
        let (vaults, vault) = (vaults.clone(), vault.clone());
        use_effect_with((), move |_| {
            spawn_local(async move {
                if let Ok(v) = call0::<Vec<VaultItem>>(cmd::VAULT_LIST).await {
                    vault.set(v.first().map(|v| v.vault_id));
                    vaults.set(v);
                }
            });
            || ()
        });
    }
    let choose_vault = {
        let vault = vault.clone();
        Callback::from(move |e: Event| {
            let id = e.target_unchecked_into::<HtmlSelectElement>().value();
            vault.set(id.parse().ok());
        })
    };
    let choose_folder = {
        let folder = folder.clone();
        Callback::from(move |_: MouseEvent| {
            let folder = folder.clone();
            spawn_local(async move {
                if let Ok(Some(p)) = call0::<Option<PathBuf>>(cmd::PICK_FOLDER).await {
                    folder.set(Some(p));
                }
            });
        })
    };
    let toggle = |flag: &UseStateHandle<bool>| {
        let flag = flag.clone();
        Callback::from(move |e: Event| {
            flag.set(e.target_unchecked_into::<HtmlInputElement>().checked())
        })
    };
    let ready = vault.zip((*folder).clone());
    let add = {
        let (on_add, ready, folder) = (props.on_add.clone(), ready.clone(), folder.clone());
        let (read_only, auto_mount) = (*read_only, *auto_mount);
        Callback::from(move |_: MouseEvent| {
            if let Some((vault, mountpoint)) = ready.clone() {
                on_add.emit(MountOp::Add(AddMount {
                    vault,
                    mountpoint,
                    read_only,
                    auto_mount,
                }));
                folder.set(None);
            }
        })
    };
    if vaults.is_empty() {
        return html! {};
    }
    html! {
        <section class="settings-card">
            <div class="settings-card__head">
                <h2>{ "Mount a vault" }</h2>
                <p>{ "Choose a folder. While mounted, it shows the vault\u{2019}s files." }</p>
            </div>
            <div class="settings-card__body">
                <div class="field">
                    <label>{ "Vault" }</label>
                    <select onchange={choose_vault}>
                        { for vaults.iter().map(|v| html! {
                            <option value={v.vault_id.to_string()} selected={Some(v.vault_id) == *vault}>
                                { v.name.clone() }
                            </option>
                        }) }
                    </select>
                </div>
                <div class="field">
                    <label>{ "Folder" }</label>
                    <div class="field-copy">
                        <input type="text" readonly=true class="mono"
                            value={folder.as_ref().map(|p| p.display().to_string()).unwrap_or_default()}
                            placeholder="No folder chosen" />
                        <button type="button" class="btn field-copy__btn" onclick={choose_folder}>{ "Choose\u{2026}" }</button>
                    </div>
                </div>
                <label style="display:block;">
                    <input type="checkbox" checked={*read_only} onchange={toggle(&read_only)} />
                    { " Read-only" }
                </label>
                <label style="display:block;">
                    <input type="checkbox" checked={*auto_mount} onchange={toggle(&auto_mount)} />
                    { " Mount when the daemon starts" }
                </label>
            </div>
            <div class="settings-card__foot">
                <button type="button" class="btn btn-primary" disabled={ready.is_none()} onclick={add}>{ "Mount" }</button>
            </div>
        </section>
    }
}
