//! The browser's web keys, one per hub.
//!
//! An app can talk to several hubs at once, each with its own web key.
//! The keys live here, in WASM linear memory, keyed by the hub's origin
//! (`scheme://host[:port]`): any base URL on a hub — with a path, a
//! trailing slash, or none — names the same slot. JS never sees a key.
//!
//! Every use of a key names its hub. A hub with no key loaded is
//! *locked*, and anything that would sign for it errors.

use std::cell::RefCell;
use std::collections::HashMap;

use url::Url;
use zim_crypto::PrivateKey;

thread_local! {
    static KEYRING: RefCell<HashMap<String, PrivateKey>> = RefCell::new(HashMap::new());
}

/// The keyring slot for `base`: its origin, `scheme://host[:port]`.
pub(crate) fn origin(base: &str) -> Result<String, String> {
    let url: Url = base
        .parse()
        .map_err(|e| format!("invalid hub url `{base}`: {e}"))?;
    origin_of(&url)
}

fn origin_of(url: &Url) -> Result<String, String> {
    let origin = url.origin();
    if !origin.is_tuple() {
        return Err(format!("hub url `{url}` has no origin"));
    }
    Ok(origin.ascii_serialization())
}

/// Hold `key` as the web key for the hub at `base`, replacing any
/// key it had.
pub(crate) fn load(base: &str, key: PrivateKey) -> Result<(), String> {
    let origin = origin(base)?;
    KEYRING.with(|ring| ring.borrow_mut().insert(origin, key));
    Ok(())
}

/// Drop the web key for the hub at `base`: that hub is locked again.
pub(crate) fn clear(base: &str) -> Result<(), String> {
    let origin = origin(base)?;
    KEYRING.with(|ring| ring.borrow_mut().remove(&origin));
    Ok(())
}

/// Run `f` with the web key for the hub at `base`; errors with
/// "hub <origin> is locked" when it has none.
pub(crate) fn with_key<T>(base: &str, f: impl FnOnce(&PrivateKey) -> T) -> Result<T, String> {
    with_key_at(&origin(base)?, f)
}

fn with_key_at<T>(origin: &str, f: impl FnOnce(&PrivateKey) -> T) -> Result<T, String> {
    KEYRING.with(|ring| {
        ring.borrow()
            .get(origin)
            .map(f)
            .ok_or_else(|| format!("hub {origin} is locked"))
    })
}

/// A JWT for the hub at `base` (the audience), signed by that hub's
/// web key, issued at `now` (Unix seconds). Its caller, the transport,
/// is wasm32-only; the tests drive it natively.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn mint_jwt_at(base: &Url, now: i64) -> Result<String, String> {
    with_key_at(&origin_of(base)?, |key| {
        zim_api::hub::jwt::mint_at_time(key, base.as_str(), now)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zim_api::hub::jwt;

    fn now() -> i64 {
        chrono::Utc::now().timestamp()
    }

    #[test]
    fn alice_signs_for_each_hub_with_that_hubs_own_key() {
        // Alice's app is unlocked on two hubs, with a web key for each.
        let (key_a, key_b) = (PrivateKey::generate(), PrivateKey::generate());
        load("https://a.example", key_a.clone()).unwrap();
        load("https://b.example", key_b.clone()).unwrap();

        // Each JWT is signed by its own hub's key…
        let a: Url = "https://a.example".parse().unwrap();
        let b: Url = "https://b.example".parse().unwrap();
        let to_a = mint_jwt_at(&a, now()).unwrap();
        let to_b = mint_jwt_at(&b, now()).unwrap();

        // …with that hub as the audience.
        let signer_a = jwt::verify(&to_a, "https://a.example").unwrap().pubkey;
        let signer_b = jwt::verify(&to_b, "https://b.example").unwrap().pubkey;
        assert_eq!(signer_a, key_a.public());
        assert_eq!(signer_b, key_b.public());

        // Neither hub would take the other's token.
        assert!(jwt::verify(&to_a, "https://b.example").is_err());
        assert!(jwt::verify(&to_b, "https://a.example").is_err());
    }

    #[test]
    fn a_hub_bob_never_unlocked_is_locked() {
        // Bob unlocked one hub, not the other.
        load("https://home.example", PrivateKey::generate()).unwrap();

        let elsewhere: Url = "https://elsewhere.example".parse().unwrap();
        let err = mint_jwt_at(&elsewhere, now()).unwrap_err();

        assert_eq!(err, "hub https://elsewhere.example is locked");
    }

    #[test]
    fn carol_locks_one_hub_and_the_other_stays_open() {
        load("https://work.example", PrivateKey::generate()).unwrap();
        load("https://play.example", PrivateKey::generate()).unwrap();

        clear("https://work.example").unwrap();

        let work: Url = "https://work.example".parse().unwrap();
        let play: Url = "https://play.example".parse().unwrap();
        assert!(mint_jwt_at(&work, now()).unwrap_err().contains("locked"));
        assert!(mint_jwt_at(&play, now()).is_ok());
    }

    #[test]
    fn any_url_on_daves_hub_finds_the_same_key() {
        let key = PrivateKey::generate();
        load("http://hub.example:8080/some/page", key.clone()).unwrap();

        // Trailing slash, no path, a path: all one origin.
        for base in [
            "http://hub.example:8080",
            "http://hub.example:8080/",
            "http://HUB.example:8080/api",
        ] {
            let signer = with_key(base, |k| k.public()).unwrap();
            assert_eq!(signer, key.public(), "{base}");
        }

        // Another port is another hub.
        assert!(with_key("http://hub.example:9090", |_| ()).is_err());
    }
}
