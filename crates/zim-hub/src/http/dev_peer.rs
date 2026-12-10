//! `/_dev/peer/*` — direct address exchange for the hub's embedded
//! peer, in `dev-login` builds only.
//!
//! A deployed hub and its daemons find each other through pkarr. A
//! hermetic test run has no network to ask, so the e2e harness hands
//! each side the other's sockets: `GET addr` reads the hub's, `POST
//! introduce` gives it a daemon's. The same exchange the daemon offers
//! on its loopback API (`/api/v0/peers/addr`, `/introduce`), with the
//! same JSON.
//!
//! Unauthenticated, which is why it is not in release builds: anyone
//! who could reach it could point the hub's dials for a node id at
//! sockets of their choosing.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use zim_peer::iroh::{EndpointAddr, EndpointId, TransportAddr};

use crate::state::AppState;

/// A peer's node id (hex) and the sockets it can be dialed on.
#[derive(Debug, Serialize, Deserialize)]
struct PeerAddr {
    node_id: String,
    direct_addresses: Vec<String>,
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/peer/addr", get(addr))
        .route("/peer/introduce", post(introduce))
        .with_state(state)
}

async fn addr(State(state): State<AppState>) -> Json<PeerAddr> {
    let addr = state.peer.node_addr();
    Json(PeerAddr {
        node_id: addr.id.to_string(),
        direct_addresses: addr.ip_addrs().map(|a| a.to_string()).collect(),
    })
}

async fn introduce(
    State(state): State<AppState>,
    Json(peer): Json<PeerAddr>,
) -> Result<StatusCode, (StatusCode, String)> {
    let bad = |what: &str| (StatusCode::BAD_REQUEST, format!("bad {what}"));
    let node_id: EndpointId = peer.node_id.parse().map_err(|_| bad("node id"))?;
    let sockets: Vec<std::net::SocketAddr> = peer
        .direct_addresses
        .iter()
        .map(|a| a.parse())
        .collect::<Result<_, _>>()
        .map_err(|_| bad("address"))?;
    let addr = EndpointAddr::from_parts(node_id, sockets.into_iter().map(TransportAddr::Ip));
    state
        .peer
        .introduce(addr)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}
