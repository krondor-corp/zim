//! `GET /.well-known/did.json` — the hub's `did:web` document.
//!
//! Per the did:web resolution convention, the document for
//! `did:web:<host>` lives at `https://<host>/.well-known/did.json`.
//! Resolving the hub's DID is then a single unauthenticated GET; any
//! peer can derive the hub's current iroh pubkey (the network identity
//! it dials on) without out-of-band coordination.
//!
//! The payload is `zim_did::DidDocument` — deliberately minimal, not a
//! W3C DID Core conformance claim (see that type's docs). The doc is
//! unsigned by construction: `did:web` trust *is* host trust, so key
//! rotation means a fresh hub identity and a new `did:web`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Json;
use axum::Router;
use zim_crypto::PrivateKey;
// Emit the same document type the daemons/SDK parse — one definition.
use zim_did::{Did, DidDocument, KeyReach};

use crate::state::AppState;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/did.json", get(did_doc))
        .with_state(state)
}

async fn did_doc(State(state): State<AppState>) -> Response {
    match Did::parse(&state.did) {
        Ok(did) => Json(hub_document(did, state.peer.secret())).into_response(),
        Err(e) => {
            tracing::error!("hub did `{}`: {e}", state.did);
            (StatusCode::INTERNAL_SERVER_ERROR, "invalid hub identity").into_response()
        }
    }
}

/// The hub's own document: its iroh identity, dialed directly, and its
/// X-Wing key. The
/// hub is never a vault member; the KEM key is what a publisher seals
/// the out-of-band detached share to when publishing a vault through
/// the gateway.
fn hub_document(did: Did, secret: &PrivateKey) -> DidDocument {
    DidDocument::new(
        did,
        [(secret.public(), secret.signed_kem_key(), KeyReach::Peer)],
    )
    .expect("the hub signs its own KEM key")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hubs_own_document_carries_the_kem_key_publish_grants_seal_to() {
        let hub = PrivateKey::generate();

        let did = Did::parse("did:web:hub.example.com").unwrap();
        let doc = hub_document(did.clone(), &hub);

        // Alice's daemon reads the hub's node key and KEM key off it.
        let json = serde_json::to_string(&doc).unwrap();
        let read: DidDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(read.id(), &did);
        assert_eq!(read.first_key().sign_id(), hub.public());
        assert_eq!(*read.first_key().kem_pk(), hub.kem().public());
        assert!(json.contains("\"keyAgreement\""));
    }
}
