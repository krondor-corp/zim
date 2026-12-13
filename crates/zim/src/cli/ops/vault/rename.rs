//! `zim vault rename <target> <name>` — change this device's name for a vault.

use std::fmt;

use async_trait::async_trait;
use clap::Args;
use zim_core::vault::VaultId;

use crate::cli::op::Op;
use crate::cli::ui;
use crate::context::{ApiContext, ContextError};
use crate::daemon::api::client::ApiError;
use crate::daemon::api::v0::vault::rename::RenameRequest;

#[derive(Args, Debug, Clone)]
pub struct Rename {
    /// Vault id or current name.
    pub target: String,
    /// The new name. Local to this device: other devices and the people
    /// you share with keep their own.
    pub name: String,
}

#[derive(Debug, serde::Serialize)]
pub struct RenameOutput {
    pub vault_id: VaultId,
    pub previous: String,
    pub name: String,
}

#[derive(Debug, thiserror::Error)]
pub enum RenameError {
    #[error(transparent)]
    Context(#[from] ContextError),
    #[error(transparent)]
    Api(#[from] ApiError),
}

#[async_trait]
impl Op for Rename {
    type Context = ApiContext;
    type Output = RenameOutput;
    type Error = RenameError;

    async fn build_context(&self) -> Result<ApiContext, Self::Error> {
        Ok(ApiContext::build(None)?)
    }

    async fn run(&self, ctx: ApiContext) -> Result<Self::Output, Self::Error> {
        let vault_id = ctx.client.resolve_vault(&self.target).await?;
        let r = ctx
            .client
            .call(RenameRequest {
                vault_id,
                name: self.name.clone(),
            })
            .await?;
        Ok(RenameOutput {
            vault_id: r.vault_id,
            previous: r.previous,
            name: r.name,
        })
    }
}

impl fmt::Display for RenameOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {}",
            ui::success("renamed", &self.name),
            ui::dim(format!("(was {}, {})", self.previous, self.vault_id)),
        )
    }
}
