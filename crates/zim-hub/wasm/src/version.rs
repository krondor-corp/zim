//! [`WasmVersion`] — a read-only view of a vault as it was at an earlier
//! height.
//!
//! Every manifest pins its whole tree, so the manifest at a height on the
//! trusted chain fully reconstructs that version. Decryption uses this browser's share
//! in *that* manifest: versions from before the key was granted don't
//! carry one and fail to open (see [`Access::Sealed`](zim_core::vault::Access::Sealed)).
//!
//! Exposes reads only — there is no `save`, so a historical handle can
//! never chain a new head off a stale version. Restoring is a `cat` here
//! plus an `add_file` + `save` on the live [`WasmFs`](crate::WasmFs).
//!
//! [`WasmVersion::history`] lists the chain to pick a version from.

use std::cell::RefCell;

use wasm_bindgen::prelude::*;

use zim_api::hub::web_key::{HubVault, WebKey};
use zim_core::fs::{AbsPath, FsError};
use zim_core::vault::{VaultId, VersionSummary};

use crate::api::SdkTransport;
use crate::fs::session;
use crate::read;
use zim_core::fs::EntryKind;

#[wasm_bindgen]
pub struct WasmVersion {
    vault: HubVault<SdkTransport>,
    web_key: WebKey<SdkTransport>,
    /// The vault's current head, opened on demand to answer "has this
    /// file changed since?" and followed from then on.
    live: RefCell<Option<HubVault<SdkTransport>>>,
}

// Rust-only surface: the SPA links this crate directly, so these hand it
// typed values instead of JSON for JS.
impl WasmVersion {
    /// One page of the version chain, newest first, starting at height
    /// `from` (default: the head this key trusts) and walking back at
    /// most `limit` versions. The chain is the one below that head, by
    /// `previous` links: the hub's log holds every branch it was pushed
    /// and cannot say which entries are versions of the vault. Each
    /// manifest is opened with this browser's key to learn whether it
    /// can read it and, if so, who wrote it.
    pub async fn history(
        id: VaultId,
        hub_base: &str,
        from: Option<u64>,
        limit: u32,
    ) -> Result<Vec<VersionSummary>, JsError> {
        let (web_key, _) = session(hub_base)?;
        web_key
            .history(id, from, limit as usize)
            .await
            .map_err(|e| JsError::new(&format!("history: {e}")))
    }

    /// Open vault `id` as it was at `height` on the trusted chain.
    pub async fn open(id: VaultId, height: u64, hub_base: &str) -> Result<WasmVersion, JsError> {
        let (web_key, _) = session(hub_base)?;
        let vault = web_key
            .open_at(id, height)
            .await
            .map_err(|e| JsError::new(&format!("open version {height}: {e}")))?;
        Ok(WasmVersion {
            vault,
            web_key,
            live: RefCell::new(None),
        })
    }

    /// List a directory as it was: each entry's name and kind.
    pub async fn ls(&self, path: &str) -> Result<Vec<(String, EntryKind)>, JsError> {
        read::ls(self.vault.fs(), path).await
    }
}

#[wasm_bindgen]
impl WasmVersion {
    /// A file's plaintext as it was at this version.
    pub async fn cat(&self, path: String) -> Result<Vec<u8>, JsValue> {
        read::cat(self.vault.fs(), &path).await
    }

    /// Whether the file at `path` is the same saved revision in this
    /// version and at the vault's *current* head — its ratchet hasn't
    /// advanced, so there is nothing to restore. `false` when the file is
    /// gone or different now (restorable), or isn't a file in this
    /// version. Checks the head afresh on every call.
    pub async fn is_unchanged(&self, path: String) -> Result<bool, JsError> {
        let abs =
            AbsPath::new(&path).ok_or_else(|| JsError::new(&format!("invalid path: {path}")))?;
        let fs_err = |e: FsError| JsError::new(&format!("compare {path}: {e}"));
        let Some(then) = self
            .vault
            .fs()
            .get_entry_at_path(&abs)
            .await
            .map_err(fs_err)?
        else {
            return Ok(false);
        };
        let live = self.live().await?;
        // A path that no longer resolves (a parent became a file, …) is as
        // changed as a missing one. Any other failure (a blob the hub
        // didn't serve) is an error, never "changed": a hiccup must not
        // offer a restore of a file that is in fact unchanged.
        let now = match live.fs().get_entry_at_path(&abs).await {
            Ok(now) => now,
            Err(FsError::PathNotFound(_) | FsError::CannotMutate(..)) => None,
            Err(e) => return Err(fs_err(e)),
        };
        Ok(now.is_some_and(|now| then.is_same_file_revision(&now)))
    }
}

impl WasmVersion {
    /// The vault at its current head: resolved once, then followed.
    /// `Vault` clones are cheap, so no borrow outlives a call.
    async fn live(&self) -> Result<HubVault<SdkTransport>, JsError> {
        let cached = self.live.borrow().clone();
        let live = match cached {
            Some(mut live) => {
                self.web_key
                    .refresh(&mut live)
                    .await
                    .map_err(|e| JsError::new(&format!("current head: {e}")))?;
                live
            }
            None => self
                .web_key
                .open(self.vault.id())
                .await
                .map_err(|e| JsError::new(&format!("open current head: {e}")))?,
        };
        *self.live.borrow_mut() = Some(live.clone());
        Ok(live)
    }
}
