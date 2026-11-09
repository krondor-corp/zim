//! Desktop half of the [`VaultBackend`] seam: every call goes through
//! [`ipc`](super::ipc) to the shell, which proxies the local zim daemon's
//! HTTP API. No WASM crypto here — the daemon owns the keys and the
//! blobs; the SPA only ever sees plaintext paths and bytes.
//!
//! The daemon serializes writes itself, so nothing here holds a lock.
//! What the follow loop needs instead is bookkeeping: the head height
//! last seen for the open vault, and how many of our own writes are in
//! flight, so our own saves never read as changes from elsewhere.

use js_sys::{Reflect, Uint8Array};
use serde::Serialize;
use zim_api::desktop::{
    cmd, AddHeaders, CommandError, CreateVault, Head, LogPage, Share, VaultMove, VaultPath,
    VaultRef, VaultSummary, Version,
};
use zim_core::fs::{AbsPath, DirEntry, EntryKind};
use zim_core::vault::VaultId;
use zim_wasm::{ShareInfo, VaultInfo};

use super::ipc::{call, call0, cat_raw, from_value, invoke_raw, Result};
use super::{ReadError, VaultBackend};

/// Directories first, then by name — as the hub backend lists.
pub(crate) fn sort_entries(entries: &mut [DirEntry]) {
    entries.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
}

fn abs(path: &str) -> Result<AbsPath> {
    AbsPath::new(path).ok_or_else(|| CommandError::BadRequest(format!("invalid path: {path}")))
}

pub async fn list_vaults() -> std::result::Result<Vec<VaultSummary>, String> {
    call0(cmd::VAULT_LIST).await.map_err(|e| e.to_string())
}

pub async fn create_vault(name: String) -> std::result::Result<VaultId, String> {
    let v: VaultSummary = call(cmd::VAULT_CREATE, &CreateVault { name })
        .await
        .map_err(|e| e.to_string())?;
    Ok(v.id)
}

/// The vault the desktop backend has open.
#[derive(Clone)]
pub(super) struct Opened {
    pub id: VaultId,
    /// The head height last seen (by a refresh or our own write).
    pub height: u64,
    /// Our own writes in flight: while any are, the follow loop leaves
    /// the vault alone (as the hub backend's borrow makes it).
    pub writes: u32,
}

/// Counts one of our writes as in flight until dropped.
struct Writing<'a> {
    backend: &'a VaultBackend,
    vault: VaultId,
}

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        if let Some(o) = self.backend.desktop.borrow_mut().as_mut() {
            if o.id == self.vault {
                o.writes = o.writes.saturating_sub(1);
            }
        }
    }
}

impl VaultBackend {
    fn opened(&self) -> Result<Opened> {
        self.desktop
            .borrow()
            .clone()
            .ok_or_else(|| CommandError::BadRequest("vault not open".into()))
    }

    fn at(&self, path: &str) -> Result<VaultPath> {
        Ok(VaultPath {
            vault: self.opened()?.id,
            path: abs(path)?,
            at: None,
        })
    }

    pub(super) async fn desktop_open(&self, id: VaultId) -> std::result::Result<(), String> {
        let head: Head = call(cmd::VAULT_HEAD, &VaultRef { vault: id })
            .await
            .map_err(|e| e.to_string())?;
        *self.desktop.borrow_mut() = Some(Opened {
            id,
            height: head.height,
            writes: 0,
        });
        Ok(())
    }

    pub(super) async fn desktop_ls(
        &self,
        path: &str,
    ) -> std::result::Result<Vec<DirEntry>, String> {
        let run = async {
            let mut entries: Vec<DirEntry> = call(cmd::VAULT_LS, &self.at(path)?).await?;
            sort_entries(&mut entries);
            Ok(entries)
        };
        run.await.map_err(|e: CommandError| e.to_string())
    }

    /// A daemon 404 is either a file that's gone or one whose content
    /// hasn't synced in yet (the daemon advances its head before every
    /// blob lands). The parent listing tells them apart: still listed
    /// means pending, as the hub backend reports a blob not yet mirrored.
    pub(super) async fn desktop_cat(&self, path: &str) -> std::result::Result<Vec<u8>, ReadError> {
        let args = self
            .at(path)
            .map_err(|e| ReadError::Failed(e.to_string()))?;
        match cat_raw(&args).await {
            Ok(bytes) => Ok(bytes),
            Err(CommandError::Daemon { status: 404, .. }) if self.is_listed(path).await => {
                Err(ReadError::Pending)
            }
            Err(e) => Err(ReadError::Failed(e.to_string())),
        }
    }

    /// Does the open vault's head list `path` as a file?
    async fn is_listed(&self, path: &str) -> bool {
        let (parent, name) = match path.rsplit_once('/') {
            Some(("", name)) => ("/", name),
            Some((parent, name)) => (parent, name),
            None => return false,
        };
        let Ok(entries) = self.desktop_ls(parent).await else {
            return false;
        };
        entries
            .iter()
            .any(|e| e.kind == EntryKind::File && e.name == name)
    }

    /// The open vault's details, assembled from the daemon's head,
    /// listing, log (the head's author) and shares.
    pub(super) async fn desktop_info(&self) -> std::result::Result<VaultInfo, String> {
        let run = async {
            let id = self.opened()?.id;
            let vault = VaultRef { vault: id };
            let head: Head = call(cmd::VAULT_HEAD, &vault).await?;
            let shares: Vec<Share> = call(cmd::VAULT_SHARES, &vault).await?;
            let top: Vec<Version> = call(
                cmd::VAULT_LOG,
                &LogPage {
                    vault: id,
                    from: Some(head.height),
                    limit: 1,
                },
            )
            .await?;
            let listed: Vec<VaultSummary> = call0(cmd::VAULT_LIST).await?;
            let author = top.first().and_then(|v| v.author).ok_or_else(|| {
                CommandError::Garbled("the daemon doesn't hold the head's manifest".into())
            })?;
            Ok(VaultInfo {
                id,
                name: listed
                    .into_iter()
                    .find(|v| v.id == id)
                    .map(|v| v.name)
                    .unwrap_or_default(),
                height: head.height,
                manifest: head.link,
                author,
                shares: shares
                    .into_iter()
                    .map(|s| ShareInfo {
                        key: s.key,
                        identity: s.identity,
                        via: s.via,
                    })
                    .collect(),
            })
        };
        run.await.map_err(|e: CommandError| e.to_string())
    }

    /// Follow the daemon: `true` when its head moved past what we last
    /// saw (a peer synced a change in). Best-effort, like the hub's
    /// refresh. A head that moved while one of our writes was in flight
    /// may be that write, so it isn't reported; the next tick decides.
    pub(super) async fn desktop_refresh(&self) -> bool {
        let Ok(o) = self.opened() else { return false };
        let Ok(head) = call::<_, Head>(cmd::VAULT_HEAD, &VaultRef { vault: o.id }).await else {
            return false;
        };
        match self.desktop.borrow_mut().as_mut() {
            Some(now) if now.id == o.id && now.writes == 0 && head.height > now.height => {
                now.height = head.height;
                true
            }
            _ => false,
        }
    }

    pub(super) async fn desktop_write(
        &self,
        path: &str,
        bytes: Vec<u8>,
    ) -> std::result::Result<(), String> {
        let run = async {
            let target = AddHeaders {
                vault: self.opened()?.id,
                path: abs(path)?,
            };
            let _writing = self.writing(target.vault);
            let headers = js_sys::Object::new();
            for (name, value) in target.to_pairs() {
                let _ = Reflect::set(&headers, &name.into(), &value.into());
            }
            let options = js_sys::Object::new();
            let _ = Reflect::set(&options, &"headers".into(), &headers);
            let body = Uint8Array::from(bytes.as_slice());
            let height = invoke_raw(cmd::VAULT_ADD, body.into(), options.into()).await?;
            self.note_height(target.vault, from_value(&height)?);
            Ok(())
        };
        run.await.map_err(|e: CommandError| e.to_string())
    }

    pub(super) async fn desktop_mkdir(&self, path: &str) -> std::result::Result<(), String> {
        self.mutate(cmd::VAULT_MKDIR, self.at(path)).await
    }

    pub(super) async fn desktop_rm(&self, path: &str) -> std::result::Result<(), String> {
        self.mutate(cmd::VAULT_RM, self.at(path)).await
    }

    pub(super) async fn desktop_mv(&self, from: &str, to: &str) -> std::result::Result<(), String> {
        let args = self.opened().and_then(|o| {
            Ok(VaultMove {
                vault: o.id,
                from: abs(from)?,
                to: abs(to)?,
            })
        });
        self.mutate(cmd::VAULT_MV, args).await
    }

    /// Run a structure-changing command; it answers the new head height.
    async fn mutate<A: Serialize>(
        &self,
        command: &str,
        args: Result<A>,
    ) -> std::result::Result<(), String> {
        let run = async {
            let vault = self.opened()?.id;
            let _writing = self.writing(vault);
            let height: u64 = call(command, &args?).await?;
            self.note_height(vault, height);
            Ok(())
        };
        run.await.map_err(|e: CommandError| e.to_string())
    }

    /// Count a write to `vault` as in flight until the guard drops.
    fn writing(&self, vault: VaultId) -> Writing<'_> {
        if let Some(o) = self.desktop.borrow_mut().as_mut() {
            if o.id == vault {
                o.writes += 1;
            }
        }
        Writing {
            backend: self,
            vault,
        }
    }

    /// Our own write to `vault` advanced its head: record it so the
    /// follow loop doesn't report it back as a remote change. Heights
    /// only move forward, and only for the vault still open.
    fn note_height(&self, vault: VaultId, height: u64) {
        if let Some(o) = self.desktop.borrow_mut().as_mut() {
            if o.id == vault && height > o.height {
                o.height = height;
            }
        }
    }
}
