//! The desktop's [`Backend`]: every call goes through [`ipc`](crate::ipc)
//! to the shell, which proxies the user's zim daemon. No wasm crypto
//! here — the daemon owns the keys and the blobs; this side only ever
//! sees plaintext paths and bytes.
//!
//! The daemon serializes writes itself, so nothing here holds a lock.
//! What the follow loop needs instead is bookkeeping, per open vault: the
//! head height last seen, and how many of our own writes are in flight,
//! so our own saves never read as changes from elsewhere.

mod version;

use std::cell::Cell;
use std::rc::Rc;

use async_trait::async_trait;
use js_sys::{Reflect, Uint8Array};
use serde::Serialize;
use zim_api::hub::{Device, VaultItem};
use zim_api::Url;
use zim_core::fs::{AbsPath, EntryKind};
use zim_core::vault::{Access, VaultId, VaultInfo, VersionSummary};
use zim_desktop_ipc::{
    cmd, AddHeaders, CommandError, CreateVault, Head, Holders, Listed, LogPage, VaultMove,
    VaultPath, VaultRef, Version as Logged,
};
use zim_web::backend::{Backend, OpenVault, ReadError, Version};

use crate::ipc::{call, call0, cat_raw, from_value, invoke_raw, Result};
use crate::node;
use version::DesktopVersion;

/// The vaults of the daemon the shell connected to.
pub struct DesktopBackend;

#[async_trait(?Send)]
impl Backend for DesktopBackend {
    async fn vaults(&self) -> std::result::Result<Vec<VaultItem>, String> {
        call0(cmd::VAULT_LIST).await.map_err(|e| e.to_string())
    }

    /// The daemon creates it, and shares it per its hub link.
    async fn create_vault(&self, name: String) -> std::result::Result<VaultId, String> {
        call(cmd::VAULT_CREATE, &CreateVault { name })
            .await
            .map_err(|e| e.to_string())
    }

    /// Just this device: there's no hub account to list devices from.
    async fn devices(&self) -> std::result::Result<Vec<Device>, String> {
        Ok(node::this_device().into_iter().collect())
    }

    /// The daemon's share is labelled by its device; no account identity.
    async fn own_did(&self) -> Option<String> {
        None
    }

    async fn open(&self, id: VaultId) -> std::result::Result<Rc<dyn OpenVault>, String> {
        let head: Head = call(cmd::VAULT_HEAD, &VaultRef { vault: id })
            .await
            .map_err(|e| e.to_string())?;
        Ok(Rc::new(DesktopVault {
            id,
            height: Cell::new(head.height),
            writes: Cell::new(0),
        }))
    }

    async fn history(
        &self,
        id: VaultId,
        from: Option<u64>,
        limit: u32,
    ) -> std::result::Result<Vec<VersionSummary>, String> {
        let page: Vec<Logged> = call(
            cmd::VAULT_LOG,
            &LogPage {
                vault: id,
                from,
                limit: u64::from(limit),
            },
        )
        .await
        .map_err(|e| e.to_string())?;
        // The daemon holds the keys, so a listed version is readable
        // unless it doesn't hold that version's manifest.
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

    async fn version(
        &self,
        id: VaultId,
        height: u64,
    ) -> std::result::Result<Rc<dyn Version>, String> {
        Ok(Rc::new(DesktopVersion { vault: id, height }))
    }
}

fn abs(path: &str) -> Result<AbsPath> {
    AbsPath::new(path).ok_or_else(|| CommandError::BadRequest(format!("invalid path: {path}")))
}

/// `path` in `vault`, at `height` (`None`: the head).
fn at(vault: VaultId, path: &str, height: Option<u64>) -> Result<VaultPath> {
    Ok(VaultPath {
        vault,
        path: abs(path)?,
        at: height,
    })
}

/// An open vault on the daemon.
struct DesktopVault {
    id: VaultId,
    /// The head height last seen (by a refresh or our own write).
    height: Cell<u64>,
    /// Our own writes in flight: while any are, the follow loop leaves
    /// the vault alone.
    writes: Cell<u32>,
}

/// Counts one of our writes as in flight until dropped.
struct Writing<'a>(&'a DesktopVault);

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        self.0.writes.set(self.0.writes.get().saturating_sub(1));
    }
}

#[async_trait(?Send)]
impl OpenVault for DesktopVault {
    fn busy(&self) -> bool {
        self.writes.get() > 0
    }

    /// Assembled from the daemon's head, roster, log (the head's author)
    /// and vault list (the name).
    async fn info(&self) -> std::result::Result<VaultInfo, String> {
        let run = async {
            let vault = VaultRef { vault: self.id };
            let head: Head = call(cmd::VAULT_HEAD, &vault).await?;
            let holders: Holders = call(cmd::VAULT_SHARES, &vault).await?;
            let top: Vec<Logged> = call(
                cmd::VAULT_LOG,
                &LogPage {
                    vault: self.id,
                    from: Some(head.height),
                    limit: 1,
                },
            )
            .await?;
            let listed: Vec<VaultItem> = call0(cmd::VAULT_LIST).await?;
            let author = top.first().and_then(|v| v.author).ok_or_else(|| {
                CommandError::Garbled("the daemon doesn't hold the head's manifest".into())
            })?;
            Ok(VaultInfo {
                id: self.id,
                name: listed
                    .into_iter()
                    .find(|v| v.vault_id == self.id)
                    .map(|v| v.name)
                    .unwrap_or_default(),
                height: head.height,
                manifest: head.link,
                author,
                members: holders.members,
                sync: holders.sync,
            })
        };
        run.await.map_err(|e: CommandError| e.to_string())
    }

    async fn ls(&self, path: &str) -> std::result::Result<Vec<(String, EntryKind)>, String> {
        let run = async {
            let listed: Vec<Listed> = call(cmd::VAULT_LS, &at(self.id, path, None)?).await?;
            Ok(listed.into_iter().map(|l| (l.name, l.kind)).collect())
        };
        run.await.map_err(|e: CommandError| e.to_string())
    }

    /// A daemon 404 is either a file that's gone or one whose content
    /// hasn't synced in yet (the daemon advances its head before every
    /// blob lands). The parent listing tells them apart: still listed
    /// means pending.
    async fn cat(&self, path: &str) -> std::result::Result<Vec<u8>, ReadError> {
        let args = at(self.id, path, None).map_err(|e| ReadError::Failed(e.to_string()))?;
        match cat_raw(&args).await {
            Ok(bytes) => Ok(bytes),
            Err(CommandError::Daemon { status: 404, .. }) if self.is_listed(path).await => {
                Err(ReadError::Pending)
            }
            Err(e) => Err(ReadError::Failed(e.to_string())),
        }
    }

    /// `true` when the daemon's head moved past what we last saw (a peer
    /// synced a change in). A head that moved while one of our writes
    /// was in flight may be that write, so it isn't reported; the next
    /// tick decides.
    async fn refresh(&self) -> bool {
        let Ok(head) = call::<_, Head>(cmd::VAULT_HEAD, &VaultRef { vault: self.id }).await else {
            return false;
        };
        if self.writes.get() == 0 && head.height > self.height.get() {
            self.height.set(head.height);
            return true;
        }
        false
    }

    async fn write(&self, path: &str, bytes: Vec<u8>) -> std::result::Result<(), String> {
        let run = async {
            let target = AddHeaders {
                vault: self.id,
                path: abs(path)?,
            };
            let _writing = self.writing();
            let headers = js_sys::Object::new();
            for (name, value) in target.to_pairs() {
                let _ = Reflect::set(&headers, &name.into(), &value.into());
            }
            let options = js_sys::Object::new();
            let _ = Reflect::set(&options, &"headers".into(), &headers);
            let body = Uint8Array::from(bytes.as_slice());
            let height = invoke_raw(cmd::VAULT_ADD, body.into(), options.into()).await?;
            self.note_height(from_value(&height)?);
            Ok(())
        };
        run.await.map_err(|e: CommandError| e.to_string())
    }

    async fn mkdir(&self, path: &str) -> std::result::Result<(), String> {
        self.mutate(cmd::VAULT_MKDIR, at(self.id, path, None)).await
    }

    async fn rm(&self, path: &str) -> std::result::Result<(), String> {
        self.mutate(cmd::VAULT_RM, at(self.id, path, None)).await
    }

    async fn mv(&self, from: &str, to: &str) -> std::result::Result<(), String> {
        let args = abs(from).and_then(|from| {
            Ok(VaultMove {
                vault: self.id,
                from,
                to: abs(to)?,
            })
        });
        self.mutate(cmd::VAULT_MV, args).await
    }

    async fn publication(&self) -> std::result::Result<Option<Url>, String> {
        call(cmd::VAULT_PUBLICATION, &VaultRef { vault: self.id })
            .await
            .map_err(|e| e.to_string())
    }

    async fn publish(&self) -> std::result::Result<Url, String> {
        call(cmd::VAULT_PUBLISH, &VaultRef { vault: self.id })
            .await
            .map_err(|e| e.to_string())
    }

    async fn unpublish(&self) -> std::result::Result<(), String> {
        call(cmd::VAULT_UNPUBLISH, &VaultRef { vault: self.id })
            .await
            .map_err(|e| e.to_string())
    }
}

impl DesktopVault {
    /// Does the head list `path` as a file?
    async fn is_listed(&self, path: &str) -> bool {
        let (parent, name) = match path.rsplit_once('/') {
            Some(("", name)) => ("/", name),
            Some((parent, name)) => (parent, name),
            None => return false,
        };
        let Ok(entries) = self.ls(parent).await else {
            return false;
        };
        entries
            .iter()
            .any(|(n, kind)| *kind == EntryKind::File && n == name)
    }

    /// Run a structure-changing command; it answers the new head height.
    async fn mutate<A: Serialize>(
        &self,
        command: &str,
        args: Result<A>,
    ) -> std::result::Result<(), String> {
        let run = async {
            let _writing = self.writing();
            let height: u64 = call(command, &args?).await?;
            self.note_height(height);
            Ok(())
        };
        run.await.map_err(|e: CommandError| e.to_string())
    }

    /// Count a write as in flight until the guard drops.
    fn writing(&self) -> Writing<'_> {
        self.writes.set(self.writes.get() + 1);
        Writing(self)
    }

    /// Our own write advanced the head: record it so the follow loop
    /// doesn't report it back as a remote change. Heights only move
    /// forward.
    fn note_height(&self, height: u64) {
        if height > self.height.get() {
            self.height.set(height);
        }
    }
}
