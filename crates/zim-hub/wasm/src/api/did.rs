//! DID resolution — the SAME `HttpDidResolver` the daemons use
//! (`zim_api::hub::resolver`), not a hand-rolled fetch. The resolver goes
//! DID → URL itself (`did_web_url`), so we first spell the hub's base URL
//! as its `did:web` (port colon percent-encoded per the did:web spec).

use url::Url;
use zim_api::hub::resolver::HttpDidResolver;
use zim_crypto::PublicKey;
use zim_did::{Did, DidResolver};

/// The hub's `did:web:<host>[%3A<port>]` for `base`.
fn base_did(base: &Url) -> Result<String, String> {
    let host = base.host_str().ok_or("hub base URL has no host")?;
    Ok(match base.port() {
        Some(p) => format!("did:web:{host}%3A{p}"),
        None => format!("did:web:{host}"),
    })
}

/// A resolver for `base` — `allow_http` mirrors the page's own scheme so a
/// dev hub on `http://127.0.0.1:8080` resolves without TLS.
fn resolver_for(base: &Url) -> HttpDidResolver {
    HttpDidResolver::new().with_allow_http(base.scheme() == "http")
}

/// Resolve a user's did:web document to the full set of pubkeys enrolled to
/// them (web key + daemons) — used to seal a new vault to every device.
pub(crate) async fn resolve_user_keys(base: &Url, user_id: &str) -> Result<Vec<PublicKey>, String> {
    let did = Did::parse(&format!("{}:u:{user_id}", base_did(base)?)).map_err(|e| e.to_string())?;
    let doc = resolver_for(base)
        .resolve(&did)
        .await
        .map_err(|e| e.to_string())?;
    let total = doc.verification_method.len();
    let keys: Vec<PublicKey> = doc
        .verification_method
        .into_iter()
        .filter_map(|vm| vm.pubkey().ok())
        .collect();
    web_sys::console::log_1(
        &format!(
            "resolve_user_keys: did.json had {total} verification method(s), {} decoded ok",
            keys.len()
        )
        .into(),
    );
    Ok(keys)
}

/// Resolve the hub's own iroh pubkey from its did:web document. This is the
/// `via` host a browser-owned vault stamps on its owner share so a peer
/// advancing the vault dials the hub (which mirrors the head) rather than
/// trying — and failing — to dial the browser directly.
pub(crate) async fn resolve_hub_key(base: &Url) -> Result<PublicKey, String> {
    let did = Did::parse(&base_did(base)?).map_err(|e| e.to_string())?;
    zim_did::resolve_pubkey(&did, &resolver_for(base))
        .await
        .map_err(|e| e.to_string())
}
