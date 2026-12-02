//! `zim vault publish <target>` — Publish the vault through your hub's public gateway: anyone with the link can read it.

use std::fmt;

use async_trait::async_trait;
use clap::Args;
use url::Url;

use crate::cli::op::Op;
use crate::cli::ui;
use crate::context::{ApiContext, ContextError};
use crate::daemon::api::client::ApiError;
use crate::daemon::api::v0::vault::publish::PublishRequest;

#[derive(Args, Debug, Clone)]
pub struct Publish {
    /// Vault id or name.
    pub target: String,
}

#[derive(Debug, serde::Serialize)]
pub struct PublishOutput {
    pub url: Url,
}

#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    #[error(transparent)]
    Context(#[from] ContextError),
    #[error(transparent)]
    Api(#[from] ApiError),
}

#[async_trait]
impl Op for Publish {
    type Context = ApiContext;
    type Output = PublishOutput;
    type Error = PublishError;

    async fn build_context(&self) -> Result<ApiContext, Self::Error> {
        Ok(ApiContext::build(None)?)
    }

    async fn run(&self, ctx: ApiContext) -> Result<Self::Output, Self::Error> {
        let vault_id = ctx.client.resolve_vault(&self.target).await?;
        let r = ctx.client.call(PublishRequest { vault_id }).await?;
        Ok(PublishOutput { url: r.url })
    }
}

impl fmt::Display for PublishOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", ui::success("published", self.url.as_str()))
    }
}
