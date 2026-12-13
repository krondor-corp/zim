//! Browser-side vault — a real networked `Vault` over the hub's HTTP API.
//!
//! [`WasmFs`] is the JS-facing handle on a vault the web key has open.
//! The work is `zim_api::hub::web_key`: the stores over the hub's
//! routes, and the flow that picks a head out of the hub's tips. This
//! module gives it the session key and the browser's transport.
//!
//! This module is wasm32-only (reqwest's wasm client needs a browser
//! `fetch`); `lib.rs` gates it behind `#[cfg(target_arch = "wasm32")]`.

use url::Url;
use wasm_bindgen::prelude::*;

use zim_api::hub::mirror::{self, PublicationRequest, PublishRequest, UnpublishRequest};
use zim_api::hub::web_key::{self, HubVault, WebKey};
use zim_api::hub::Device;
use zim_core::vault::{VaultId, VaultInfo};

use crate::api::{self, SdkTransport};
use crate::read;
use crate::SESSION_KEY;
use zim_core::fs::EntryKind;

#[wasm_bindgen]
pub struct WasmFs {
    vault: HubVault<SdkTransport>,
    web_key: WebKey<SdkTransport>,
    transport: SdkTransport,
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

/// The session's web key against the hub at `hub_base`.
pub(crate) fn session(hub_base: &str) -> Result<(WebKey<SdkTransport>, SdkTransport), JsError> {
    let transport = SdkTransport::new(parse_base(hub_base)?);
    Ok((WebKey::new(transport.clone(), session_key()?), transport))
}

// Rust-only surface: the SPA links this crate directly, so these hand it
// typed values instead of JSON for JS.
impl WasmFs {
    /// Open an existing vault at the head this key validates among the
    /// hub's tips (the hub cannot name one), and remember that head as
    /// the vault's trust anchor. Blobs are fetched lazily thereafter. A
    /// vault opened for the first time joins the account's index under
    /// a default label.
    pub async fn open(id: VaultId, hub_base: &str) -> Result<WasmFs, JsError> {
        let (web_key, transport) = session(hub_base)?;
        let vault = web_key
            .open(id)
            .await
            .map_err(|e| JsError::new(&format!("open: {e}")))?;
        Ok(WasmFs {
            vault,
            web_key,
            transport,
        })
    }

    /// The account's vaults with this key's labels for them: its
    /// encrypted index on the hub, after taking in any invites. The hub
    /// keeps no list it can read.
    pub async fn known(hub_base: &str) -> Result<Vec<(VaultId, String)>, JsError> {
        let (web_key, _) = session(hub_base)?;
        let vaults = web_key
            .vaults()
            .await
            .map_err(|e| JsError::new(&format!("vaults: {e}")))?;
        Ok(vaults
            .into_iter()
            .map(|entry| (entry.vault_id, entry.label))
            .collect())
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
        mirror::gateway_url(self.transport.base(), self.vault.id())
    }

    /// Whether this account publishes the vault through the hub's gateway.
    pub async fn is_published(&self) -> Result<bool, JsError> {
        let req = PublicationRequest {
            vault_id: self.vault.id(),
        };
        web_key::call(&self.transport, req)
            .await
            .map(|r| r.published)
            .map_err(|e| JsError::new(&format!("publication: {e}")))
    }

    /// Publish through the hub's gateway: seal this version's root state
    /// to the hub's key as a detached share (off the manifest, so the hub
    /// reads every later version but can't author one) and hand it over.
    pub async fn publish(&self) -> Result<(), JsError> {
        let hub = api::resolve_hub(self.transport.base())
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
        web_key::call(&self.transport, req)
            .await
            .map_err(|e| JsError::new(&format!("publish: {e}")))
    }

    /// Make `device`, an entry from the account's device roster, a
    /// member of this vault, and save: one new version, which the hub
    /// announces to the account's daemons, the device included. Sealed
    /// to the key agreement key the device signed. A no-op (`false`, no
    /// version) when the roster this handle validated already lists it.
    pub async fn share_with(&mut self, device: &Device) -> Result<bool, JsError> {
        let member = crate::device_share::member(device).map_err(|e| JsError::new(&e))?;
        let granted = self
            .vault
            .grant(member)
            .map_err(|e| JsError::new(&format!("seal to the device: {e}")))?;
        if granted {
            self.save().await?;
        }
        Ok(granted)
    }

    /// Stop publishing through the hub's gateway.
    pub async fn unpublish(&self) -> Result<(), JsError> {
        let req = UnpublishRequest {
            vault_id: self.vault.id(),
        };
        web_key::call(&self.transport, req)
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
    /// its own: daemons push there, and the browser reads from there. The
    /// vault is filed in the account's index under `name`.
    /// Resolution failure is surfaced, not swallowed.
    pub async fn init(name: String, hub_base: String, user_id: String) -> Result<WasmFs, JsError> {
        let (web_key, transport) = session(&hub_base)?;
        let base = transport.base();

        let members = api::resolve_user_members(base, &user_id)
            .await
            .map_err(|e| JsError::new(&format!("share with your devices failed: {e}")))?;
        let hub = api::resolve_hub(base)
            .await
            .map_err(|e| JsError::new(&format!("resolve hub key: {e}")))?;

        let vault = web_key
            .create(name, &members, &[hub.node])
            .await
            .map_err(|e| JsError::new(&format!("init: {e}")))?;

        web_sys::console::log_1(
            &format!(
                "vault init: genesis sealed to {} device key(s) for user {user_id}",
                vault.roster().members().count()
            )
            .into(),
        );
        Ok(WasmFs {
            vault,
            web_key,
            transport,
        })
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

    /// Follow the hub: when its tips are no longer just the head this
    /// handle is at (another device wrote, or someone pushed a branch),
    /// resolve the valid head again and move there. Returns `true` when
    /// the tree changed. Staged, unsaved mutations are discarded on a
    /// real refresh — save first, or replay.
    pub async fn refresh(&mut self) -> Result<bool, JsError> {
        self.web_key
            .refresh(&mut self.vault)
            .await
            .map_err(|e| JsError::new(&format!("refresh: {e}")))
    }

    /// Persist staged mutations. `Vault::save` uploads the new manifest
    /// blob and any new file blobs, then `POST`s the new head — all
    /// inline, through the hub-backed stores.
    pub async fn save(&mut self) -> Result<(), JsError> {
        self.vault
            .save()
            .await
            .map(|_| ())
            .map_err(|e| JsError::new(&format!("save: {e}")))
    }
}
