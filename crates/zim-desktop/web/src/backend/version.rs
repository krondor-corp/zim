//! A vault as it was, read from the daemon: `ls` / `cat` with `at`. The
//! daemon holds the keys, so any version it holds the manifest for reads.

use async_trait::async_trait;
use zim_core::fs::EntryKind;
use zim_core::vault::VaultId;
use zim_desktop_ipc::{cmd, CommandError, Listed};
use zim_web::backend::{ReadError, Version};

use super::at;
use crate::ipc::{call, cat_raw};

pub(super) struct DesktopVersion {
    pub vault: VaultId,
    pub height: u64,
}

#[async_trait(?Send)]
impl Version for DesktopVersion {
    async fn ls(&self, path: &str) -> Result<Vec<(String, EntryKind)>, String> {
        let run = async {
            let listed: Vec<Listed> =
                call(cmd::VAULT_LS, &at(self.vault, path, Some(self.height))?).await?;
            Ok(listed.into_iter().map(|l| (l.name, l.kind)).collect())
        };
        run.await.map_err(|e: CommandError| e.to_string())
    }

    async fn cat(&self, path: &str) -> Result<Vec<u8>, ReadError> {
        self.read(path, Some(self.height))
            .await
            .map_err(|e| ReadError::Failed(e.to_string()))
    }

    /// The daemon has no revision compare; equal bytes mean the same
    /// thing here — a restore would write a no-op version.
    async fn is_unchanged(&self, path: &str) -> Result<bool, String> {
        let Some(then) = found(self.read(path, Some(self.height)).await)? else {
            return Ok(false);
        };
        let now = found(self.read(path, None).await)?;
        Ok(now.is_some_and(|now| now == then))
    }
}

impl DesktopVersion {
    /// `path`'s bytes at `height` (`None`: the head).
    async fn read(&self, path: &str, height: Option<u64>) -> Result<Vec<u8>, CommandError> {
        cat_raw(&at(self.vault, path, height)?).await
    }
}

/// A daemon 404 (no such file there) is an answer, not a failure.
fn found(r: Result<Vec<u8>, CommandError>) -> Result<Option<Vec<u8>>, String> {
    match r {
        Ok(bytes) => Ok(Some(bytes)),
        Err(CommandError::Daemon { status: 404, .. }) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
