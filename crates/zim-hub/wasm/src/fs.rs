//! Browser-side vault — a real networked `Vault` over the hub's HTTP API.
//!
//! [`WasmFs`] wraps `Vault<HubBlobStore, HubVaultLog>`. The two backends are
//! the browser equivalents of the daemon's local stores, and both hold
//! nothing but a base [`Url`] + a `reqwest::Client`: every request is a typed
//! route dispatched through [`crate::api::call`], which owns auth + transport.
//!
//! This module is wasm32-only (reqwest's wasm client needs a browser
//! `fetch`); `lib.rs` gates it behind `#[cfg(target_arch = "wasm32")]`.

use std::io::Read;
use std::str::FromStr;

use async_trait::async_trait;
use bytes::Bytes;
use reqwest::{Client, StatusCode};
use url::Url;
use wasm_bindgen::prelude::*;

use zim_api::hub::mirror::{self, PublicationRequest, PublishRequest, UnpublishRequest};
use zim_core::blobs::{BlobError, BlobStore};
use zim_core::linked_data::{Hash, Link};
use zim_core::vault::log::{Head, VaultLog, VaultLogError};
use zim_core::vault::{default_label, Vault, VaultId, VaultInfo};
use zim_crypto::PublicKey;

use crate::api::{self, GetBlob, GetHead, GetLog, PostHead, PutBlob};
use crate::SESSION_KEY;
use crate::{labels, read};
use zim_core::fs::EntryKind;

fn blob_err(e: String) -> BlobError {
    BlobError::Store(anyhow::anyhow!(e))
}

// ---------------------------------------------------------------------------
// HubBlobStore — stateless content store over /api/v0/blob.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct HubBlobStore {
    client: Client,
    base: Url,
}

impl HubBlobStore {
    pub(crate) fn new(base: Url) -> Self {
        Self {
            client: Client::new(),
            base,
        }
    }
}

#[async_trait]
impl BlobStore for HubBlobStore {
    async fn get(&self, hash: &Hash) -> Result<Bytes, BlobError> {
        match api::try_call(&self.base, &self.client, GetBlob(*hash)).await {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.status == Some(StatusCode::NOT_FOUND) => Err(BlobError::NotFound(*hash)),
            Err(e) => Err(blob_err(e.message)),
        }
    }

    async fn put(&self, data: Vec<u8>) -> Result<Hash, BlobError> {
        let resp = api::call(&self.base, &self.client, PutBlob(data))
            .await
            .map_err(blob_err)?;
        Hash::from_str(&resp.hash).map_err(|e| blob_err(e.to_string()))
    }

    async fn put_reader(
        &self,
        mut reader: Box<dyn Read + Send + 'static>,
    ) -> Result<Hash, BlobError> {
        let mut buf = Vec::new();
        reader
            .read_to_end(&mut buf)
            .map_err(|e| BlobError::Store(e.into()))?;
        self.put(buf).await
    }

    async fn stat(&self, hash: &Hash) -> Result<bool, BlobError> {
        match self.get(hash).await {
            Ok(_) => Ok(true),
            Err(BlobError::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }
}

// ---------------------------------------------------------------------------
// HubVaultLog — per-vault head log over /api/v0/vaults/{id}/...
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct HubVaultLog {
    client: Client,
    base: Url,
    /// The web key the browser's vault labels are filed under.
    me: PublicKey,
}

impl HubVaultLog {
    pub(crate) fn new(base: Url, me: PublicKey) -> Self {
        Self {
            client: Client::new(),
            base,
            me,
        }
    }
}

#[async_trait]
impl VaultLog for HubVaultLog {
    type Error = String;

    async fn head(&self, id: VaultId, height: Option<u64>) -> Result<Head, VaultLogError<String>> {
        // The hub's /head endpoint hands back the canonical head + height
        // in one round-trip; use it for "current" reads. Historical reads
        // at an explicit height fall through to the height-indexed walk.
        if height.is_none() {
            let resp = api::call(&self.base, &self.client, GetHead(id))
                .await
                .map_err(VaultLogError::Provider)?;
            return Ok(Head::new(resp.link, resp.height));
        }
        let height = height.expect("checked Some above");
        self.heads(id, height)
            .await?
            .into_iter()
            .max()
            .map(|link| Head::new(link, height))
            .ok_or(VaultLogError::HeadNotFound(height))
    }

    async fn exists(&self, id: VaultId) -> Result<bool, VaultLogError<String>> {
        Ok(api::call(&self.base, &self.client, GetHead(id))
            .await
            .is_ok())
    }

    async fn height(&self, id: VaultId) -> Result<u64, VaultLogError<String>> {
        let resp = api::call(&self.base, &self.client, GetHead(id))
            .await
            .map_err(VaultLogError::Provider)?;
        Ok(resp.height)
    }

    async fn heads(&self, id: VaultId, height: u64) -> Result<Vec<Link>, VaultLogError<String>> {
        let resp = api::call(
            &self.base,
            &self.client,
            GetLog {
                id,
                from: height,
                limit: 1,
            },
        )
        .await
        .map_err(VaultLogError::Provider)?;
        Ok(resp
            .entries
            .into_iter()
            .filter(|e| e.height == height)
            .map(|e| e.link)
            .collect())
    }

    async fn append(
        &self,
        id: VaultId,
        name: String,
        current: Link,
        _prev: Option<Link>,
        _height: u64,
    ) -> Result<(), VaultLogError<String>> {
        // First write under this browser: remember the vault and what
        // it was called here. Later appends keep the label.
        if self.label(id).await?.is_none() {
            self.set_label(id, name).await?;
        }
        api::call(
            &self.base,
            &self.client,
            PostHead {
                id,
                manifest_hash: current.hash().to_hex(),
            },
        )
        .await
        .map_err(VaultLogError::Provider)
    }

    async fn has(&self, id: VaultId, link: Link) -> Result<Vec<u64>, VaultLogError<String>> {
        let top = self.height(id).await?;
        let resp = api::call(
            &self.base,
            &self.client,
            GetLog {
                id,
                from: top,
                limit: 100,
            },
        )
        .await
        .map_err(VaultLogError::Provider)?;
        Ok(resp
            .entries
            .into_iter()
            .filter(|e| e.link == link)
            .map(|e| e.height)
            .collect())
    }

    async fn list_vaults(&self) -> Result<Vec<VaultId>, VaultLogError<String>> {
        // The hub serves no list; the browser knows the vaults it has
        // created or opened.
        let known = labels::list(&self.me).map_err(VaultLogError::Provider)?;
        Ok(known.into_iter().map(|(id, _)| id).collect())
    }

    async fn label(&self, id: VaultId) -> Result<Option<String>, VaultLogError<String>> {
        labels::get(&self.me, id).map_err(VaultLogError::Provider)
    }

    async fn prune(&self, _id: VaultId, _links: &[Link]) -> Result<(), VaultLogError<String>> {
        // The hub's log is not the browser's to prune yet: it takes no
        // prune requests until stage 4.
        Ok(())
    }

    async fn set_label(&self, id: VaultId, label: String) -> Result<(), VaultLogError<String>> {
        labels::set(&self.me, id, label).map_err(VaultLogError::Provider)
    }
}

// ---------------------------------------------------------------------------
// WasmFs — the JS-facing handle.
// ---------------------------------------------------------------------------

#[wasm_bindgen]
pub struct WasmFs {
    vault: Vault<HubBlobStore, HubVaultLog>,
    base: Url,
}

pub(crate) fn session_key() -> Result<zim_crypto::PrivateKey, JsError> {
    SESSION_KEY.with(|cell| {
        cell.borrow()
            .as_ref()
            .cloned()
            .ok_or_else(|| JsError::new("no session key loaded; unlock first"))
    })
}

pub(crate) fn parse_base(hub_base: &str) -> Result<Url, JsError> {
    hub_base
        .parse()
        .map_err(|e| JsError::new(&format!("invalid hub url: {e}")))
}

// Rust-only surface: the SPA links this crate directly, so these hand it
// typed values instead of JSON for JS.
impl WasmFs {
    /// Open an existing vault. Fetches the head from the hub, pulls the
    /// manifest blob, recovers the local share, and materialises the
    /// tree. Blobs are fetched lazily thereafter. A vault opened for
    /// the first time joins this browser's list under a default label.
    pub async fn open(id: VaultId, hub_base: &str) -> Result<WasmFs, JsError> {
        let pk = session_key()?;
        let base = parse_base(hub_base)?;
        let log = HubVaultLog::new(base.clone(), pk.public());
        let vault = Vault::open(id, HubBlobStore::new(base.clone()), log.clone(), &pk)
            .await
            .map_err(|e| JsError::new(&format!("open: {e}")))?;
        if labels::get(&pk.public(), id)
            .map_err(|e| JsError::new(&e))?
            .is_none()
        {
            labels::set(&pk.public(), id, default_label(id)).map_err(|e| JsError::new(&e))?;
        }
        Ok(WasmFs { vault, base })
    }

    /// The vaults this browser has created or opened, with its labels
    /// for them. The hub keeps no such list.
    pub fn known() -> Result<Vec<(VaultId, String)>, JsError> {
        labels::list(&session_key()?.public()).map_err(|e| JsError::new(&e))
    }

    pub fn id(&self) -> VaultId {
        self.vault.id()
    }

    /// The open vault's header, members and sync peers. No network.
    pub fn info(&self) -> VaultInfo {
        self.vault.info()
    }

    /// List a directory: each entry's name and kind.
    pub async fn ls(&self, path: &str) -> Result<Vec<(String, EntryKind)>, JsError> {
        read::ls(self.vault.fs(), path).await
    }

    /// Where the hub's public gateway serves this vault.
    pub fn gateway_url(&self) -> Url {
        mirror::gateway_url(&self.base, self.vault.id())
    }

    /// Whether this account publishes the vault through the hub's gateway.
    pub async fn is_published(&self) -> Result<bool, JsError> {
        api::call(
            &self.base,
            &Client::new(),
            PublicationRequest {
                vault_id: self.vault.id(),
            },
        )
        .await
        .map(|r| r.published)
        .map_err(|e| JsError::new(&format!("publication: {e}")))
    }

    /// Publish through the hub's gateway: seal this version's root state
    /// to the hub's key as a detached share (off the manifest, so the hub
    /// reads every later version but can't author one) and hand it over.
    pub async fn publish(&self) -> Result<(), JsError> {
        let hub = api::resolve_hub(&self.base)
            .await
            .map_err(|e| JsError::new(&format!("resolve hub key: {e}")))?;
        let share = self
            .vault
            .detached_share(&hub.kem_pk)
            .map_err(|e| JsError::new(&format!("seal to the hub: {e}")))?;
        let req = PublishRequest {
            vault_id: self.vault.id(),
            share,
        };
        api::call(&self.base, &Client::new(), req)
            .await
            .map_err(|e| JsError::new(&format!("publish: {e}")))
    }

    /// Stop publishing through the hub's gateway.
    pub async fn unpublish(&self) -> Result<(), JsError> {
        api::call(
            &self.base,
            &Client::new(),
            UnpublishRequest {
                vault_id: self.vault.id(),
            },
        )
        .await
        .map_err(|e| JsError::new(&format!("unpublish: {e}")))
    }
}

#[wasm_bindgen]
impl WasmFs {
    /// Initialise a brand-new vault on the hub and share it with every device
    /// enrolled to `user_id`. We resolve the user's did:web document to its
    /// devices and their key agreement keys, and seal the vault to all of
    /// them right in the genesis manifest: one head, no chain advance, so
    /// the owner's other devices have access from the first commit. The hub
    /// joins the vault's sync list, because this browser has no endpoint of
    /// its own: daemons push there, and the browser reads from there.
    /// Resolution failure is surfaced, not swallowed.
    pub async fn init(name: String, hub_base: String, user_id: String) -> Result<WasmFs, JsError> {
        let pk = session_key()?;
        let base = parse_base(&hub_base)?;

        let members = api::resolve_user_members(&base, &user_id)
            .await
            .map_err(|e| JsError::new(&format!("share with your devices failed: {e}")))?;
        let hub = api::resolve_hub(&base)
            .await
            .map_err(|e| JsError::new(&format!("resolve hub key: {e}")))?;

        let vault = Vault::init_with(
            name,
            &pk,
            &members,
            &[hub.node],
            HubBlobStore::new(base.clone()),
            HubVaultLog::new(base.clone(), pk.public()),
        )
        .await
        .map_err(|e| JsError::new(&format!("init: {e}")))?;

        web_sys::console::log_1(
            &format!(
                "vault init: genesis sealed to {} device key(s) for user {user_id}",
                vault.roster().members().count()
            )
            .into(),
        );
        Ok(WasmFs { vault, base })
    }

    /// Read and decrypt a file's plaintext bytes. When the tree points at
    /// a blob the hub hasn't mirrored yet (another device just wrote it),
    /// the error's `name` is [`BLOB_PENDING`](crate::BLOB_PENDING) so the UI can show "syncing"
    /// and retry, rather than treat the file as empty or broken.
    pub async fn cat(&self, path: String) -> Result<Vec<u8>, JsValue> {
        read::cat(self.vault.fs(), &path).await
    }

    pub async fn add_file(&self, path: String, plaintext: Vec<u8>) -> Result<(), JsError> {
        let abs = zim_core::fs::AbsPath::new(&path)
            .ok_or_else(|| JsError::new(&format!("invalid path: {path}")))?;
        self.vault
            .fs()
            .add(&abs, std::io::Cursor::new(plaintext))
            .await
            .map_err(|e| JsError::new(&format!("add: {e}")))
    }

    pub async fn mkdir(&self, path: String) -> Result<(), JsError> {
        let abs = zim_core::fs::AbsPath::new(&path)
            .ok_or_else(|| JsError::new(&format!("invalid path: {path}")))?;
        self.vault
            .fs()
            .mkdir(&abs, true)
            .await
            .map_err(|e| JsError::new(&format!("mkdir: {e}")))
    }

    pub async fn rm(&self, path: String) -> Result<(), JsError> {
        let abs = zim_core::fs::AbsPath::new(&path)
            .ok_or_else(|| JsError::new(&format!("invalid path: {path}")))?;
        self.vault
            .fs()
            .rm(&abs)
            .await
            .map_err(|e| JsError::new(&format!("rm: {e}")))
    }

    pub async fn mv(&self, from: String, to: String) -> Result<(), JsError> {
        let from = zim_core::fs::AbsPath::new(&from)
            .ok_or_else(|| JsError::new(&format!("invalid path: {from}")))?;
        let to = zim_core::fs::AbsPath::new(&to)
            .ok_or_else(|| JsError::new(&format!("invalid path: {to}")))?;
        self.vault
            .fs()
            .mv(&from, &to)
            .await
            .map_err(|e| JsError::new(&format!("mv: {e}")))
    }

    /// Fast-forward to the hub's current head if it moved (another device
    /// wrote). Returns `true` when the tree changed. Staged, unsaved
    /// mutations are discarded on a real refresh — save first, or replay.
    pub async fn refresh(&mut self) -> Result<bool, JsError> {
        self.vault
            .refresh()
            .await
            .map_err(|e| JsError::new(&format!("refresh: {e}")))
    }

    /// Persist staged mutations. `Vault::save` uploads the new manifest
    /// blob and any new file blobs via `HubBlobStore`, then `POST`s the new
    /// head via `HubVaultLog` — all inline.
    pub async fn save(&mut self) -> Result<(), JsError> {
        self.vault
            .save()
            .await
            .map(|_| ())
            .map_err(|e| JsError::new(&format!("save: {e}")))
    }
}
