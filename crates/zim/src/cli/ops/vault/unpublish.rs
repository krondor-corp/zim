//! `zim vault unpublish <target>` — Stop serving the vault through your hub's gateway.

use std::fmt;

use async_trait::async_trait;
use clap::Args;
use url::Url;

use crate::cli::op::Op;
use crate::cli::ui;
use crate::context::{ApiContext, ContextError};
use crate::daemon::api::client::ApiError;
use crate::daemon::api::v0::vault::unpublish::UnpublishRequest;

#[derive(Args, Debug, Clone)]
pub struct Unpublish {
    /// Vault id or name.
    pub target: String,
}

#[derive(Debug, serde::Serialize)]
pub struct UnpublishOutput {
    pub url: Url,
}

#[derive(Debug, thiserror::Error)]
pub enum UnpublishError {
    #[error(transparent)]
    Context(#[from] ContextError),
    #[error(transparent)]
    Api(#[from] ApiError),
}

#[async_trait]
impl Op for Unpublish {
    type Context = ApiContext;
    type Output = UnpublishOutput;
    type Error = UnpublishError;

    async fn build_context(&self) -> Result<ApiContext, Self::Error> {
        Ok(ApiContext::build(None)?)
    }

    async fn run(&self, ctx: ApiContext) -> Result<Self::Output, Self::Error> {
        let vault_id = ctx.client.resolve_vault(&self.target).await?;
        let r = ctx.client.call(UnpublishRequest { vault_id }).await?;
        Ok(UnpublishOutput { url: r.url })
    }
}

impl fmt::Display for UnpublishOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", ui::failure("unpublished", self.url.as_str()))
    }
}
