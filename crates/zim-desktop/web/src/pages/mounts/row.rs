//! One mount in the list: its state, its flags, start/stop and remove.

use std::path::PathBuf;

use yew::prelude::*;
use zim_desktop_ipc::{Mount, SetMount};

use super::MountOp;

pub(super) fn mount_row(m: &Mount, act: &Callback<MountOp>) -> Html {
    let path = m.mountpoint.clone();
    let on = |op: fn(PathBuf) -> MountOp| {
        let (act, path) = (act.clone(), path.clone());
        Callback::from(move |_: MouseEvent| act.emit(op(path.clone())))
    };
    let flag = |read_only: bool, auto_mount: bool| {
        let (act, path) = (act.clone(), path.clone());
        Callback::from(move |_: Event| {
            act.emit(MountOp::Set(SetMount {
                mountpoint: path.clone(),
                read_only,
                auto_mount,
            }))
        })
    };
    let name = m.name.clone().unwrap_or_else(|| m.vault.to_string());
    html! {
        <div class="device-row">
            <span class="device-row__icon">{ "\u{1F4C1}" }</span>
            <div class="device-row__main">
                <div class="device-row__title">
                    <span class="device-row__label">{ name }</span>
                    if m.mounted {
                        <span class="device-row__badge device-row__badge--master">{ "mounted" }</span>
                    } else {
                        <span class="device-row__badge">{ "stopped" }</span>
                    }
                </div>
                <div class="device-row__key"><code>{ m.mountpoint.display().to_string() }</code></div>
                <div class="device-row__meta" style="display:flex;gap:1rem;">
                    <label>
                        <input type="checkbox" checked={m.read_only}
                            onchange={flag(!m.read_only, m.auto_mount)} />
                        { " Read-only" }
                    </label>
                    <label>
                        <input type="checkbox" checked={m.auto_mount}
                            onchange={flag(m.read_only, !m.auto_mount)} />
                        { " Mount when the daemon starts" }
                    </label>
                </div>
            </div>
            if m.mounted {
                <button type="button" class="btn device-row__remove" onclick={on(MountOp::Stop)}>{ "Stop" }</button>
            } else {
                <button type="button" class="btn device-row__remove" onclick={on(MountOp::Start)}>{ "Start" }</button>
            }
            <button type="button" class="btn btn-danger device-row__remove" onclick={on(MountOp::Remove)}>{ "Remove" }</button>
        </div>
    }
}
