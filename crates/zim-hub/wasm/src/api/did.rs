//! DID resolution — the SAME `HttpDidResolver` the daemons use
//! (`zim_api::hub::resolver`), not a hand-rolled fetch. The resolver goes
//! DID → URL itself (`did_web_url`), so we first spell the hub's base URL
//! as its `did:web` (port colon percent-encoded per the did:web spec).

use url::Url;
use zim_api::hub::resolver::HttpDidResolver;
use zim_core::fs::Member;
use zim_crypto::{KemPublicKey, PublicKey};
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

/// Resolve a user's did:web document to every device enrolled to them
/// (web key + daemons), each with the key agreement key it signed: the
/// members a new vault is sealed to. A device listed without one is an
/// error, not a skip: a vault that silently leaves a device out looks
/// shared and isn't.
pub(crate) async fn resolve_user_members(base: &Url, user_id: &str) -> Result<Vec<Member>, String> {
    let did = Did::parse(&format!("{}:u:{user_id}", base_did(base)?)).map_err(|e| e.to_string())?;
    let doc = resolver_for(base)
        .resolve(&did)
        .await
        .map_err(|e| e.to_string())?;
    doc.verification_method
        .iter()
        .filter_map(|vm| vm.pubkey().ok())
        .map(|sign_id| {
            let kem_pk = doc.kem_key_for(&sign_id).ok_or_else(|| {
                format!(
                    "device {} has no key agreement key it signed",
                    sign_id.to_hex()
                )
            })?;
            Ok(Member { sign_id, kem_pk })
        })
        .collect()
}

/// The hub's own keys, from its did:web document.
pub(crate) struct Hub {
    /// Its iroh node id: what a vault lists in `sync` so daemons push
    /// there for the browser to read.
    pub node: PublicKey,
    /// Its key agreement key, checked against `node`: what a publish
    /// grant is sealed to.
    pub kem_pk: KemPublicKey,
}

pub(crate) async fn resolve_hub(base: &Url) -> Result<Hub, String> {
    let did = Did::parse(&base_did(base)?).map_err(|e| e.to_string())?;
    let doc = resolver_for(base)
        .resolve(&did)
        .await
        .map_err(|e| e.to_string())?;
    let node = zim_did::pick_pubkey(&doc).map_err(|e| e.to_string())?;
    let kem_pk = doc
        .kem_key_for(&node)
        .ok_or_else(|| format!("{did} publishes no key agreement key it signed"))?;
    Ok(Hub { node, kem_pk })
}
