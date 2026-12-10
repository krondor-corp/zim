//! `zim peers list` — show every key in the peer book.

use std::fmt;

use async_trait::async_trait;
use clap::Args;
use comfy_table::{Attribute, Cell};
use zim_did::{KeyReach, WebDid};

use crate::cli::op::Op;
use crate::cli::ui;
use crate::context::{ApiContext, ContextError};
use crate::daemon::api::client::ApiError;
use crate::daemon::api::v0::peers::list::{ListRequest, PeerInfo};

#[derive(Args, Debug, Clone)]
pub struct List;

#[derive(Debug, serde::Serialize)]
pub struct ListOutput(pub Vec<PeerInfo>);

#[derive(Debug, thiserror::Error)]
pub enum ListError {
    #[error(transparent)]
    Context(#[from] ContextError),
    #[error(transparent)]
    Api(#[from] ApiError),
}

#[async_trait]
impl Op for List {
    type Context = ApiContext;
    type Output = ListOutput;
    type Error = ListError;

    async fn build_context(&self) -> Result<ApiContext, Self::Error> {
        Ok(ApiContext::build(None)?)
    }

    async fn run(&self, ctx: ApiContext) -> Result<Self::Output, Self::Error> {
        let r = ctx.client.call(ListRequest::default()).await?;
        // The hub's own key stays in the book (it gates the hub's
        // pushes) but it isn't something to share with — don't list it.
        Ok(ListOutput(
            r.peers.into_iter().filter(|p| !is_hub(p)).collect(),
        ))
    }
}

/// A hub's key was resolved from a host-only `did:web:<host>`; an
/// account's from `did:web:<host>:u:<name>`.
fn is_hub(peer: &PeerInfo) -> bool {
    peer.account.as_ref().is_some_and(WebDid::is_host)
}

/// How a key is reached, for the table: `peer` (dialed) or `relay`.
fn reach_label(reach: &KeyReach) -> &'static str {
    match reach {
        KeyReach::Peer => "peer",
        KeyReach::Relay { .. } => "relay",
    }
}

impl fmt::Display for ListOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return writeln!(f, "{}", ui::dim("no peers — `zim peers add <nick> <did>`"));
        }
        let mut t = ui::make_table();
        t.set_header(vec![
            Cell::new("NICK").add_attribute(Attribute::Bold),
            Cell::new("KEY").add_attribute(Attribute::Bold),
            Cell::new("REACH").add_attribute(Attribute::Bold),
            Cell::new("RESOLVED FROM").add_attribute(Attribute::Bold),
        ]);
        for p in &self.0 {
            let account = p.account.as_ref().map(WebDid::as_str).unwrap_or("-");
            t.add_row(vec![
                Cell::new(&p.nick),
                Cell::new(&p.did),
                Cell::new(reach_label(&p.reach)),
                Cell::new(account),
            ]);
        }
        write!(f, "{t}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(account: Option<&str>) -> PeerInfo {
        PeerInfo {
            nick: "nick".into(),
            did: "did:key:z6MkiMxbZEgi5mgsMG24LT9sPaip9Ez699Nm83YqBNxAHuuV".into(),
            reach: KeyReach::Peer,
            account: account.map(|did| WebDid::parse(did).unwrap()),
            trusted: false,
        }
    }

    #[test]
    fn the_hub_is_hidden_but_alice_and_her_devices_are_listed() {
        assert!(is_hub(&key(Some("did:web:hub.example.com"))));
        assert!(is_hub(&key(Some("did:web:localhost%3A17190"))));

        assert!(!is_hub(&key(Some("did:web:hub.example.com:u:alice"))));
        assert!(!is_hub(&key(None)));
    }
}
