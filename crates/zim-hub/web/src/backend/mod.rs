//! The hub's [`Backend`]: vaults through the SDK (`WasmFs` /
//! `WasmVersion`), with all blob crypto inside it, and the account's
//! devices through the hub's JSON API. The vault list is the account's
//! encrypted index (the hub cannot tell whose a vault is, so it serves
//! none it can read).
//!
//! An open [`WasmFs`] needs `&mut` to refresh and save, so [`HubVault`]
//! keeps it in a `RefCell`. Calls wait out an in-flight borrow
//! ([`HubVault::lock`], [`HubVault::lock_mut`]) instead of panicking on
//! it, and hold their borrow across the SDK's awaits on purpose: that is
//! what serializes writes against each other and against reads.

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

use async_trait::async_trait;
use zim_api::hub::{Device, Me, VaultItem};
use zim_api::Url;
use zim_core::fs::EntryKind;
use zim_core::vault::{VaultId, VaultInfo, VersionSummary};
use zim_wasm::device_share::Held;
use zim_wasm::{WasmFs, WasmVersion, BLOB_PENDING};
use zim_web::backend::{Backend, OpenVault, ReadError, Version};
use zim_web::util::{jserr, sleep};

use crate::api;
use crate::util::origin;

/// The signed-in account's vaults on this hub.
pub struct HubBackend {
    /// New vaults are shared with all of this user's devices.
    user_id: String,
    /// The account `did:web` the web key is.
    did: String,
}

impl HubBackend {
    pub fn new(me: &Me) -> Self {
        Self {
            user_id: me.user_id.clone(),
            did: me.did.to_string(),
        }
    }
}

#[async_trait(?Send)]
impl Backend for HubBackend {
    async fn vaults(&self) -> Result<Vec<VaultItem>, String> {
        let known = WasmFs::known(&origin())
            .await
            .map_err(|e| jserr(e.into()))?;
        Ok(known
            .into_iter()
            .map(|(vault_id, name)| VaultItem {
                vault_id,
                name,
                hub: None,
            })
            .collect())
    }

    async fn create_vault(&self, name: String) -> Result<VaultId, String> {
        let fs = WasmFs::init(name, origin(), self.user_id.clone())
            .await
            .map_err(|e| jserr(e.into()))?;
        Ok(fs.id())
    }

    async fn devices(&self) -> Result<Vec<Device>, String> {
        api::fetch_devices().await
    }

    async fn own_did(&self) -> Option<String> {
        Some(self.did.clone())
    }

    async fn open(&self, id: VaultId) -> Result<Rc<dyn OpenVault>, String> {
        let fs = WasmFs::open(id, &origin())
            .await
            .map_err(|e| jserr(e.into()))?;
        Ok(Rc::new(HubVault(RefCell::new(fs))))
    }

    async fn history(
        &self,
        id: VaultId,
        from: Option<u64>,
        limit: u32,
    ) -> Result<Vec<VersionSummary>, String> {
        WasmVersion::history(id, &origin(), from, limit)
            .await
            .map_err(|e| jserr(e.into()))
    }

    async fn version(&self, id: VaultId, height: u64) -> Result<Rc<dyn Version>, String> {
        let v = WasmVersion::open(id, height, &origin())
            .await
            .map_err(|e| jserr(e.into()))?;
        Ok(Rc::new(HubVersion(v)))
    }
}

/// A content read's failure: the blob not mirrored yet, or anything else.
fn read_error(e: wasm_bindgen::JsValue) -> ReadError {
    if js_sys::Error::from(e.clone()).name() == BLOB_PENDING {
        ReadError::Pending
    } else {
        ReadError::Failed(jserr(e))
    }
}

/// How long [`HubVault::lock`]/[`HubVault::lock_mut`] wait before
/// re-trying a busy handle.
const LOCK_RETRY_MS: i32 = 25;

/// An open vault, mirrored by the hub.
struct HubVault(RefCell<WasmFs>);

#[async_trait(?Send)]
impl OpenVault for HubVault {
    fn busy(&self) -> bool {
        self.0.try_borrow().is_err()
    }

    async fn info(&self) -> Result<VaultInfo, String> {
        Ok(self.lock().await.info())
    }

    #[allow(clippy::await_holding_refcell_ref)] // see module docs
    async fn ls(&self, path: &str) -> Result<Vec<(String, EntryKind)>, String> {
        let fs = self.lock().await;
        fs.ls(path).await.map_err(|e| jserr(e.into()))
    }

    #[allow(clippy::await_holding_refcell_ref)] // see module docs
    async fn cat(&self, path: &str) -> Result<Vec<u8>, ReadError> {
        let fs = self.lock().await;
        fs.cat(path.to_string()).await.map_err(read_error)
    }

    #[allow(clippy::await_holding_refcell_ref)] // see module docs
    async fn refresh(&self) -> bool {
        self.lock_mut().await.refresh().await.unwrap_or(false)
    }

    async fn write(&self, path: &str, bytes: Vec<u8>) -> Result<(), String> {
        self.save_with_retry(async |f: &mut WasmFs| {
            f.add_file(path.to_string(), bytes.clone())
                .await
                .map_err(|e| jserr(e.into()))
        })
        .await
    }

    async fn mkdir(&self, path: &str) -> Result<(), String> {
        self.save_with_retry(async |f: &mut WasmFs| {
            f.mkdir(path.to_string()).await.map_err(|e| jserr(e.into()))
        })
        .await
    }

    async fn rm(&self, path: &str) -> Result<(), String> {
        self.save_with_retry(async |f: &mut WasmFs| {
            f.rm(path.to_string()).await.map_err(|e| jserr(e.into()))
        })
        .await
    }

    async fn mv(&self, from: &str, to: &str) -> Result<(), String> {
        self.save_with_retry(async |f: &mut WasmFs| {
            f.mv(from.to_string(), to.to_string())
                .await
                .map_err(|e| jserr(e.into()))
        })
        .await
    }

    #[allow(clippy::await_holding_refcell_ref)] // see module docs
    async fn publication(&self) -> Result<Option<Url>, String> {
        let fs = self.lock().await;
        let published = fs.is_published().await.map_err(|e| jserr(e.into()))?;
        Ok(published.then(|| fs.gateway_url()))
    }

    #[allow(clippy::await_holding_refcell_ref)] // see module docs
    async fn publish(&self) -> Result<Url, String> {
        let fs = self.lock().await;
        fs.publish().await.map_err(|e| jserr(e.into()))?;
        Ok(fs.gateway_url())
    }

    #[allow(clippy::await_holding_refcell_ref)] // see module docs
    async fn unpublish(&self) -> Result<(), String> {
        self.lock()
            .await
            .unpublish()
            .await
            .map_err(|e| jserr(e.into()))
    }
}

impl HubVault {
    /// Run `op` + save; on a head conflict (another device wrote since we
    /// loaded — the hub answers 409), fast-forward and replay once.
    #[allow(clippy::await_holding_refcell_ref)] // see module docs
    async fn save_with_retry<F>(&self, op: F) -> Result<(), String>
    where
        F: for<'a> AsyncFn(&'a mut WasmFs) -> Result<(), String>,
    {
        let mut f = self.lock_mut().await;
        op(&mut f).await?;
        match f.save().await {
            Ok(_) => Ok(()),
            Err(e) => {
                let msg = jserr(e.into());
                if !msg.contains("409") {
                    return Err(msg);
                }
                f.refresh().await.map_err(|e| jserr(e.into()))?;
                op(&mut f).await?;
                f.save().await.map_err(|e| jserr(e.into()))?;
                Ok(())
            }
        }
    }

    /// Borrow the handle, waiting while another call holds it mutably
    /// across an await (a save, or the follow loop's refresh).
    async fn lock(&self) -> Ref<'_, WasmFs> {
        loop {
            if let Ok(guard) = self.0.try_borrow() {
                return guard;
            }
            sleep(LOCK_RETRY_MS).await;
        }
    }

    /// Mutably borrow the handle, waiting out any in-flight borrow.
    async fn lock_mut(&self) -> RefMut<'_, WasmFs> {
        loop {
            if let Ok(guard) = self.0.try_borrow_mut() {
                return guard;
            }
            sleep(LOCK_RETRY_MS).await;
        }
    }
}

/// A vault as it was, read with this browser's share in that version.
struct HubVersion(WasmVersion);

#[async_trait(?Send)]
impl Version for HubVersion {
    async fn ls(&self, path: &str) -> Result<Vec<(String, EntryKind)>, String> {
        self.0.ls(path).await.map_err(|e| jserr(e.into()))
    }

    async fn cat(&self, path: &str) -> Result<Vec<u8>, ReadError> {
        self.0.cat(path.to_string()).await.map_err(read_error)
    }

    async fn is_unchanged(&self, path: &str) -> Result<bool, String> {
        self.0
            .is_unchanged(path.to_string())
            .await
            .map_err(|e| jserr(e.into()))
    }
}

/// Share vault `id` with `device` (a roster entry), as the enroll wizard
/// does: open it with this browser's key, seal, save. `Ok(false)` when
/// the verified manifest already has the device's share, so a re-run
/// costs nothing. On a head conflict (another device wrote since the
/// open — the hub answers 409), fast-forward and try once more.
pub async fn share_vault(id: VaultId, device: &Device) -> Result<bool, String> {
    let mut fs = WasmFs::open(id, &origin())
        .await
        .map_err(|e| jserr(e.into()))?;
    match fs.share_with(device).await {
        Ok(shared) => Ok(shared),
        Err(e) => {
            let msg = jserr(e.into());
            if !msg.contains("409") {
                return Err(msg);
            }
            fs.refresh().await.map_err(|e| jserr(e.into()))?;
            fs.share_with(device).await.map_err(|e| jserr(e.into()))
        }
    }
}

/// The vaults in the account's index, each with its members. The hub
/// can't see who a vault's members are, so this opens every vault, one
/// at a time, and reads the roster it validated. A vault that won't open
/// for this key is left out: the browser couldn't share it anyway.
pub async fn held_vaults() -> Result<Vec<Held>, String> {
    let known = WasmFs::known(&origin())
        .await
        .map_err(|e| jserr(e.into()))?;
    let mut held = Vec::with_capacity(known.len());
    for (vault_id, name) in known {
        if let Ok(fs) = WasmFs::open(vault_id, &origin()).await {
            held.push(Held {
                vault: VaultItem {
                    vault_id,
                    name,
                    hub: None,
                },
                members: fs.info().members,
            });
        }
    }
    Ok(held)
}
