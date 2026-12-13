//! `zim vault <target> shares add <peer>` — grant a peer access.

use std::fmt;

use async_trait::async_trait;
use clap::Args;

use crate::cli::op::Op;
use crate::cli::ui;
use crate::context::{ApiContext, ContextError};
use crate::daemon::api::client::ApiError;
use crate::daemon::api::v0::vault::share::ShareRequest;

#[derive(Args, Debug, Clone)]
pub struct Add {
    /// Vault id or name.
    pub target: String,
    /// A paired peer's nick (from `zim peers list`), or an account's
    /// `did:web:…`. A daemon has to be paired first (`zim peers add`):
    /// a bare `did:key` that is not one of your peers is refused.
    pub peer: String,
}

#[derive(Debug, serde::Serialize)]
pub struct AddOutput {
    pub peer: String,
    pub height: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum AddError {
    #[error(transparent)]
    Context(#[from] ContextError),
    #[error(transparent)]
    Api(#[from] ApiError),
}

#[async_trait]
impl Op for Add {
    type Context = ApiContext;
    type Output = AddOutput;
    type Error = AddError;

    async fn build_context(&self) -> Result<ApiContext, Self::Error> {
        Ok(ApiContext::build(None)?)
    }

    async fn run(&self, ctx: ApiContext) -> Result<Self::Output, Self::Error> {
        let vault_id = ctx.client.resolve_vault(&self.target).await?;
        let peer = ctx.client.resolve_peer(&self.peer).await?;
        let r = ctx.client.call(ShareRequest { vault_id, peer }).await?;
        Ok(AddOutput {
            peer: r.peer,
            height: r.height,
        })
    }
}

impl fmt::Display for AddOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} → height {}",
            ui::success("shared", &self.peer),
            ui::num(self.height.to_string())
        )
    }
}
