//! SPA-level utilities — no UI, no backend. Plain helpers shared across
//! pages and components.

use wasm_bindgen::JsValue;

/// Resolve after `ms` milliseconds (a `setTimeout` promise).
pub async fn sleep(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// Best-effort message out of a `JsError`/`JsValue`.
pub fn jserr(e: JsValue) -> String {
    js_sys::Error::from(e)
        .message()
        .as_string()
        .unwrap_or_else(|| "error".to_string())
}
