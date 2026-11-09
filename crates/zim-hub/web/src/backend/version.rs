//! Version history behind the same seam as the live vault: list the
//! chain ([`history`]) and read a vault as it was ([`Version`]).
//!
//! - hub: the SDK's [`WasmVersion`], decrypting with this browser's
//!   share in each manifest (versions from before its grant are sealed);
//! - desktop: the daemon's `/log`, and `ls` / `cat` with `at`. The daemon
//!   holds the keys, so a listed version is readable unless the daemon
//!   doesn't hold its manifest.
//!
//! There is no write here: restoring is a read from a [`Version`] plus a
//! normal write on the live [`VaultBackend`](super::VaultBackend).

use zim_api::desktop::{cmd, CommandError, LogPage, VaultPath, Version as LoggedVersion};
use zim_core::fs::AbsPath;
use zim_core::vault::VaultId;
use zim_wasm::{Access, DirEntry, VersionSummary, WasmVersion, BLOB_PENDING};

use super::desktop::sort_entries;
use super::ipc::{call, cat_raw, is_desktop};
use super::ReadError;
use crate::util::{jserr, origin};

/// One page of the version chain, newest first, starting at height
/// `from` (default: the current head), at most `limit` long.
pub async fn history(
    id: VaultId,
    from: Option<u64>,
    limit: u32,
) -> Result<Vec<VersionSummary>, String> {
    if !is_desktop() {
        return WasmVersion::history(id, &origin(), from, limit)
            .await
            .map_err(|e| jserr(e.into()));
    }
    let page: Vec<LoggedVersion> = call(
        cmd::VAULT_LOG,
        &LogPage {
            vault: id,
            from,
            limit: u64::from(limit),
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(page
        .into_iter()
        .map(|v| VersionSummary {
            height: v.height,
            manifest: v.link,
            access: if v.author.is_some() {
                Access::Readable
            } else {
                Access::Unavailable
            },
            author: v.author,
        })
        .collect())
}

/// A read-only view of a vault at one height.
pub enum Version {
    Hub(Box<WasmVersion>),
    Desktop { vault: VaultId, height: u64 },
}

impl Version {
    pub async fn open(id: VaultId, height: u64) -> Result<Self, String> {
        if is_desktop() {
            return Ok(Self::Desktop { vault: id, height });
        }
        WasmVersion::open(id, height, &origin())
            .await
            .map(|v| Self::Hub(Box::new(v)))
            .map_err(|e| jserr(e.into()))
    }

    /// List a directory as it was, directories first.
    pub async fn ls(&self, dir: &str) -> Result<Vec<DirEntry>, String> {
        match self {
            Self::Hub(v) => v.ls(dir).await.map_err(|e| jserr(e.into())),
            Self::Desktop { vault, height } => {
                let mut entries: Vec<DirEntry> =
                    call(cmd::VAULT_LS, &at(*vault, dir, Some(*height))?)
                        .await
                        .map_err(|e| e.to_string())?;
                sort_entries(&mut entries);
                Ok(entries)
            }
        }
    }

    /// A file's bytes as they were.
    pub async fn cat(&self, path: &str) -> Result<Vec<u8>, ReadError> {
        match self {
            Self::Hub(v) => v.cat(path.to_string()).await.map_err(|e| {
                if js_sys::Error::from(e.clone()).name() == BLOB_PENDING {
                    ReadError::Pending
                } else {
                    ReadError::Failed(jserr(e))
                }
            }),
            Self::Desktop { vault, height } => desktop_cat(*vault, path, Some(*height))
                .await
                .map_err(|e| ReadError::Failed(e.to_string())),
        }
    }

    /// Whether the file at `path` is the same now as in this version,
    /// so there is nothing to restore. `false` when it's gone (or
    /// different) now, or isn't a file in this version.
    pub async fn is_unchanged(&self, path: &str) -> Result<bool, String> {
        match self {
            Self::Hub(v) => v
                .is_unchanged(path.to_string())
                .await
                .map_err(|e| jserr(e.into())),
            // The daemon has no revision compare; equal bytes mean the
            // same thing here — a restore would write a no-op version.
            Self::Desktop { vault, height } => {
                let Some(then) = found(desktop_cat(*vault, path, Some(*height)).await)? else {
                    return Ok(false);
                };
                let now = found(desktop_cat(*vault, path, None).await)?;
                Ok(now.is_some_and(|now| now == then))
            }
        }
    }
}

fn at(vault: VaultId, path: &str, height: Option<u64>) -> Result<VaultPath, String> {
    Ok(VaultPath {
        vault,
        path: AbsPath::new(path).ok_or_else(|| format!("invalid path: {path}"))?,
        at: height,
    })
}

async fn desktop_cat(
    vault: VaultId,
    path: &str,
    height: Option<u64>,
) -> Result<Vec<u8>, CommandError> {
    let args = at(vault, path, height).map_err(CommandError::BadRequest)?;
    cat_raw(&args).await
}

/// A daemon 404 (no such file there) is an answer, not a failure.
fn found(r: Result<Vec<u8>, CommandError>) -> Result<Option<Vec<u8>>, String> {
    match r {
        Ok(bytes) => Ok(Some(bytes)),
        Err(CommandError::Daemon { status: 404, .. }) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
