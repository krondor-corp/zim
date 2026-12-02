//! The storage seam: every page reaches vaults through a [`Backend`],
//! which the host app provides (the hub's lives in `zim-hub/web`). Pages
//! read it from context with [`use_backend`] and never name a host type.
//!
//! The vault page holds a [`VaultBackend`]: the currently open
//! [`OpenVault`], shared by user actions, autosave and the follow loop.
//! Opening another vault swaps it; a call already in flight keeps the
//! vault it started on. Serializing writes is the open vault's own job.

use std::cell::RefCell;
use std::rc::Rc;

use async_trait::async_trait;
use yew::prelude::*;
use zim_api::hub::{Device, VaultItem};
use zim_api::Url;
use zim_core::fs::EntryKind;
use zim_core::vault::{VaultId, VaultInfo, VersionSummary};

/// Where vaults come from: what the host app implements.
#[async_trait(?Send)]
pub trait Backend {
    /// The vaults to offer.
    async fn vaults(&self) -> Result<Vec<VaultItem>, String>;
    /// Create a vault named `name`.
    async fn create_vault(&self, name: String) -> Result<VaultId, String>;
    /// The devices that label version authors and shareholders.
    async fn devices(&self) -> Result<Vec<Device>, String>;
    /// The identity to show for this app's own share, when it has one.
    async fn own_did(&self) -> Option<String>;
    /// Open vault `id` at its head.
    async fn open(&self, id: VaultId) -> Result<Rc<dyn OpenVault>, String>;
    /// One page of the version chain, newest first, starting at height
    /// `from` (default: the current head), at most `limit` long.
    async fn history(
        &self,
        id: VaultId,
        from: Option<u64>,
        limit: u32,
    ) -> Result<Vec<VersionSummary>, String>;
    /// Vault `id` as it was at `height`, read-only.
    async fn version(&self, id: VaultId, height: u64) -> Result<Rc<dyn Version>, String>;
}

/// An open vault at its head.
#[async_trait(?Send)]
pub trait OpenVault {
    /// Whether a call holds the vault right now (no waiting).
    fn busy(&self) -> bool;
    /// The manifest header and shareholders.
    async fn info(&self) -> Result<VaultInfo, String>;
    async fn ls(&self, path: &str) -> Result<Vec<(String, EntryKind)>, String>;
    async fn cat(&self, path: &str) -> Result<Vec<u8>, ReadError>;
    /// Catch up with changes made elsewhere; `true` when the tree
    /// changed. Best-effort: a failed refresh keeps the current view.
    async fn refresh(&self) -> bool;
    /// Write `bytes` at `path` (create or replace) as a new version.
    async fn write(&self, path: &str, bytes: Vec<u8>) -> Result<(), String>;
    async fn mkdir(&self, path: &str) -> Result<(), String>;
    async fn rm(&self, path: &str) -> Result<(), String>;
    async fn mv(&self, from: &str, to: &str) -> Result<(), String>;
    /// Where the hub's public gateway serves this vault, when this
    /// account publishes it.
    async fn publication(&self) -> Result<Option<Url>, String>;
    /// Publish through the hub's public gateway: anyone with the
    /// returned link can read the vault, as it changes.
    async fn publish(&self) -> Result<Url, String>;
    /// Stop publishing through the hub's gateway.
    async fn unpublish(&self) -> Result<(), String>;
}

/// A vault as it was at one height. There is no write: restoring is a
/// read here plus a normal write on the live vault.
#[async_trait(?Send)]
pub trait Version {
    async fn ls(&self, path: &str) -> Result<Vec<(String, EntryKind)>, String>;
    async fn cat(&self, path: &str) -> Result<Vec<u8>, ReadError>;
    /// Whether the file at `path` is the same now as in this version, so
    /// there is nothing to restore. `false` when it's gone or different
    /// now, or isn't a file in this version.
    async fn is_unchanged(&self, path: &str) -> Result<bool, String>;
}

/// The host's [`Backend`], as Yew context.
#[derive(Clone)]
pub struct BackendContext(pub Rc<dyn Backend>);

impl PartialEq for BackendContext {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// The host's [`Backend`]. Every page renders under the app's provider.
#[hook]
pub fn use_backend() -> Rc<dyn Backend> {
    use_context::<BackendContext>()
        .expect("zim_web::App provides the backend")
        .0
}

/// One listed entry, as the vault page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub kind: EntryKind,
}

/// `entries` as [`Row`]s, directories first, then by name: the one
/// listing order, wherever they were listed.
pub(crate) fn rows(entries: impl IntoIterator<Item = (String, EntryKind)>) -> Vec<Row> {
    let mut rows: Vec<Row> = entries
        .into_iter()
        .map(|(name, kind)| Row { name, kind })
        .collect();
    rows.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    rows
}

/// Why a read came back without bytes.
pub enum ReadError {
    /// The tree names content that hasn't arrived yet — another device
    /// just wrote it. Retry shortly; don't show an empty file.
    Pending,
    Failed(String),
}

/// What the handle is doing right now, without waiting on it.
#[derive(Clone, Copy, PartialEq)]
pub enum BackendState {
    /// No vault open yet.
    Closed,
    /// A vault is open and nothing holds it.
    Idle,
    /// A call holds the open vault.
    Busy,
}

/// The vault page's handle on the open vault.
#[derive(Clone)]
pub struct VaultBackend {
    backend: Rc<dyn Backend>,
    open: Rc<RefCell<Option<Rc<dyn OpenVault>>>>,
}

impl PartialEq for VaultBackend {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.open, &other.open)
    }
}

impl VaultBackend {
    pub fn new(backend: Rc<dyn Backend>) -> Self {
        Self {
            backend,
            open: Rc::default(),
        }
    }

    pub fn state(&self) -> BackendState {
        match self.open.borrow().as_ref() {
            None => BackendState::Closed,
            Some(v) if v.busy() => BackendState::Busy,
            Some(_) => BackendState::Idle,
        }
    }

    /// Open `id`, replacing whichever vault was open.
    pub async fn open(&self, id: VaultId) -> Result<(), String> {
        let opened = self.backend.open(id).await?;
        *self.open.borrow_mut() = Some(opened);
        Ok(())
    }

    /// The open vault's manifest header and shareholders. `None` while
    /// closed, or when they couldn't be read.
    pub async fn info(&self) -> Option<VaultInfo> {
        self.vault().ok()?.info().await.ok()
    }

    pub async fn ls(&self, path: String) -> Result<Vec<Row>, String> {
        self.vault()?.ls(&path).await.map(rows)
    }

    pub async fn cat(&self, path: String) -> Result<Vec<u8>, ReadError> {
        self.vault().map_err(ReadError::Failed)?.cat(&path).await
    }

    pub async fn refresh(&self) -> bool {
        match self.vault() {
            Ok(v) => v.refresh().await,
            Err(_) => false,
        }
    }

    pub async fn write(&self, path: String, bytes: Vec<u8>) -> Result<(), String> {
        self.vault()?.write(&path, bytes).await
    }

    pub async fn mkdir(&self, path: String) -> Result<(), String> {
        self.vault()?.mkdir(&path).await
    }

    pub async fn rm(&self, path: String) -> Result<(), String> {
        self.vault()?.rm(&path).await
    }

    pub async fn mv(&self, from: String, to: String) -> Result<(), String> {
        self.vault()?.mv(&from, &to).await
    }

    pub async fn publication(&self) -> Result<Option<Url>, String> {
        self.vault()?.publication().await
    }

    pub async fn publish(&self) -> Result<Url, String> {
        self.vault()?.publish().await
    }

    pub async fn unpublish(&self) -> Result<(), String> {
        self.vault()?.unpublish().await
    }

    /// The open vault, cloned out so no borrow is held across an await.
    fn vault(&self) -> Result<Rc<dyn OpenVault>, String> {
        self.open
            .borrow()
            .clone()
            .ok_or_else(|| "vault not open".to_string())
    }
}
