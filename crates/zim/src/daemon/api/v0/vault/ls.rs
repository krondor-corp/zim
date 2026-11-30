use std::path::Path;

use axum::extract::State;
use axum::response::IntoResponse;
use axum::Json;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::fs::AbsPath;

use crate::daemon::api::client::ApiRequest;
use crate::daemon::api::v0::vault::extractor::VaultHandle;
use crate::daemon::state::{vault_lookup_response, ServiceState};
use zim_peer::VaultLookupError;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LsRequest {
    #[serde(skip)]
    pub vault_id: zim_core::vault::VaultId,
    pub path: String,
    /// Read the vault as it was at this height. Defaults to the head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LsResponse {
    pub path: String,
    pub items: Vec<PathInfo>,
}

/// One listed entry: a name and a kind, never the [`Entry`] itself
/// (it carries key material).
///
/// [`Entry`]: zim_core::fs::Entry
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathInfo {
    pub name: String,
    pub kind: EntryKind,
}

pub use zim_core::fs::EntryKind;

pub async fn handler(
    handle: VaultHandle,
    State(state): State<ServiceState>,
    Json(req): Json<LsRequest>,
) -> Result<impl IntoResponse, LsError> {
    let vault = handle.at(&state, req.at).await?;
    let abs = AbsPath::new(&req.path).ok_or_else(|| LsError::BadPath(req.path.clone()))?;
    let entries = vault
        .fs()
        .ls(&abs)
        .await
        .map_err(|e| LsError::Load(e.to_string()))?;

    let items = entries
        .into_iter()
        .map(|(p, entry)| PathInfo {
            name: path_name(&p),
            kind: entry.kind(),
        })
        .collect();

    Ok((
        http::StatusCode::OK,
        Json(LsResponse {
            path: req.path,
            items,
        }),
    )
        .into_response())
}

fn path_name(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| p.display().to_string())
}

#[derive(Debug, thiserror::Error)]
pub enum LsError {
    #[error(transparent)]
    Vault(#[from] VaultLookupError),
    #[error("invalid abs path: {0}")]
    BadPath(String),
    #[error("load: {0}")]
    Load(String),
}

impl IntoResponse for LsError {
    fn into_response(self) -> axum::response::Response {
        match self {
            LsError::Vault(e) => vault_lookup_response(e),
            LsError::BadPath(_) => {
                (http::StatusCode::BAD_REQUEST, self.to_string()).into_response()
            }
            LsError::Load(_) => {
                (http::StatusCode::INTERNAL_SERVER_ERROR, self.to_string()).into_response()
            }
        }
    }
}

impl ApiRequest for LsRequest {
    type Response = LsResponse;
    fn build_request(self, base_url: &Url, client: &Client) -> RequestBuilder {
        let url = base_url
            .join(&format!("/api/v0/vaults/{}/ls", self.vault_id))
            .unwrap();
        client.post(url).json(&self)
    }
}
