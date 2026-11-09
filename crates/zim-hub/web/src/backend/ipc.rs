//! Tauri IPC from the SPA: `invoke` a shell command with typed arguments
//! and decode its typed result or [`CommandError`].
//!
//! The contract is [`zim_api::desktop`]: arguments, results and errors
//! are the same Rust types the shell compiles, serialized by serde — no
//! hand-matched JSON on this side. Mode is detected at runtime
//! ([`is_desktop`]): Tauri injects `window.__TAURI_INTERNALS__` before any
//! page script runs, so one Trunk build serves both the hub (browser) and
//! the shell, with no cargo feature to keep in sync.
//!
//! File bytes cross as `Uint8Array` / `ArrayBuffer` (Tauri's raw IPC
//! payloads), never JSON number arrays.

use js_sys::{Function, Reflect, Uint8Array};
use serde::de::DeserializeOwned;
use serde::Serialize;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use zim_api::desktop::{cmd, CommandError, VaultPath};

pub(crate) type Result<T> = std::result::Result<T, CommandError>;

/// Are we running inside the Tauri shell?
pub fn is_desktop() -> bool {
    internals().is_some()
}

fn internals() -> Option<JsValue> {
    let win = web_sys::window()?;
    Reflect::get(&win, &"__TAURI_INTERNALS__".into())
        .ok()
        .filter(|v| !v.is_undefined() && !v.is_null())
}

/// `invoke(cmd, args, options)` → the resolved JS value. A rejection
/// carries the shell's serialized [`CommandError`].
pub(crate) async fn invoke_raw(cmd: &str, args: JsValue, options: JsValue) -> Result<JsValue> {
    let ipc = |m: &str| CommandError::Ipc(m.to_string());
    let internals = internals().ok_or_else(|| ipc("not running inside the desktop app"))?;
    let invoke: Function = Reflect::get(&internals, &"invoke".into())
        .map_err(|_| ipc("tauri invoke missing"))?
        .dyn_into()
        .map_err(|_| ipc("tauri invoke is not a function"))?;
    let promise = invoke
        .call3(&internals, &cmd.into(), &args, &options)
        .map_err(|_| ipc("invoke failed"))?;
    JsFuture::from(js_sys::Promise::from(promise))
        .await
        .map_err(|e| from_js(&e))
}

/// Decode a rejection: the shell's typed error, else its text.
fn from_js(e: &JsValue) -> CommandError {
    let json = js_sys::JSON::stringify(e).ok().and_then(|s| s.as_string());
    json.and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_else(|| {
            CommandError::Ipc(
                e.as_string()
                    .unwrap_or_else(|| "command failed".to_string()),
            )
        })
}

/// A serde value as a JS value.
fn to_js<T: Serialize>(value: &T) -> Result<JsValue> {
    let json = serde_json::to_string(value).map_err(|e| CommandError::Ipc(e.to_string()))?;
    js_sys::JSON::parse(&json).map_err(|_| CommandError::Ipc("unencodable arguments".into()))
}

pub(crate) fn from_value<T: DeserializeOwned>(v: &JsValue) -> Result<T> {
    let json = js_sys::JSON::stringify(v)
        .ok()
        .and_then(|s| s.as_string())
        .ok_or_else(|| CommandError::Ipc("unreadable reply".into()))?;
    serde_json::from_str(&json).map_err(|e| CommandError::Ipc(e.to_string()))
}

/// Invoke a command with one typed argument, decode its typed result.
pub(crate) async fn call<A: Serialize, T: DeserializeOwned>(cmd: &str, args: &A) -> Result<T> {
    let out = invoke_raw(cmd, to_js(&Args { args })?, JsValue::UNDEFINED).await?;
    from_value(&out)
}

/// Invoke a command that takes no argument.
pub(crate) async fn call0<T: DeserializeOwned>(cmd: &str) -> Result<T> {
    from_value(&invoke_raw(cmd, JsValue::UNDEFINED, JsValue::UNDEFINED).await?)
}

/// `vault_cat`: the bytes arrive raw, as an ArrayBuffer
/// (`tauri::ipc::Response`).
pub(crate) async fn cat_raw(args: &VaultPath) -> Result<Vec<u8>> {
    let out = invoke_raw(cmd::VAULT_CAT, to_js(&Args { args })?, JsValue::UNDEFINED).await?;
    Ok(Uint8Array::new(&out).to_vec())
}

/// Every command takes its argument as `args`.
#[derive(Serialize)]
struct Args<A> {
    args: A,
}
