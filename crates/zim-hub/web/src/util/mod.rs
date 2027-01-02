//! Hub-app helpers: the same-origin hub base and the web-key session.

/// sessionStorage key for the unlocked web-key seed of this hub (the
/// page's own origin), the one hub this app holds a key for.
pub const SS_KEY: &str = "zim:webkey";

/// Same-origin base for the hub API (cookies + JWT audience), and the
/// slot of this hub's web key in the SDK's keyring.
pub fn origin() -> String {
    web_sys::window()
        .and_then(|w| w.location().origin().ok())
        .unwrap_or_default()
}

/// Random hex suffix for a did fragment label (disambiguator, not secret).
pub fn rand_suffix() -> String {
    format!("{:08x}", (js_sys::Math::random() * 4_294_967_296.0) as u32)
}

/// sessionStorage key for the device keys whose "share your vaults"
/// offer was dismissed this session ("Not now").
const SHARE_DISMISSED_KEY: &str = "zim:share-dismissed";

/// Device keys (hex) the user said "Not now" to, this browser session.
pub fn share_dismissed() -> Vec<String> {
    use gloo_storage::{SessionStorage, Storage};
    SessionStorage::get(SHARE_DISMISSED_KEY).unwrap_or_default()
}

/// Stop the sign-in prompt offering vaults to `key_hex` this session.
/// The Devices page's "Share vaults" stays available.
pub fn dismiss_share(key_hex: &str) {
    use gloo_storage::{SessionStorage, Storage};
    let mut keys = share_dismissed();
    if !keys.iter().any(|k| k == key_hex) {
        keys.push(key_hex.to_string());
        SessionStorage::set(SHARE_DISMISSED_KEY, keys).ok();
    }
}

/// The `name` parameter of this page's query string.
pub fn query_param(name: &str) -> Option<String> {
    let search = web_sys::window()?.location().search().ok()?;
    search
        .trim_start_matches('?')
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == name)
        .and_then(|(_, v)| js_sys::decode_uri_component(v).ok())
        .map(String::from)
}
