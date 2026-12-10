//! The desktop shell's IPC contract: what the SPA sends to, and gets
//! back from, the Tauri commands in `zim-desktop`.
//!
//! One definition, compiled by both ends — the shell (native) and the
//! SPA (wasm) — so ids, paths, keys and errors cross as domain types
//! ([`VaultId`], [`AbsPath`], [`PublicKey`], [`CommandError`]), never as
//! hand-matched JSON. Each command takes a single `args` struct.
//!
//! The one exception is file bytes on `vault_add`: a raw IPC body can't
//! carry a struct, so the vault and path ride in headers, built and
//! parsed in one place ([`AddHeaders`]).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

mod error;
mod headers;
mod mounts;

pub use error::{CommandError, Incompatibility};
pub use headers::AddHeaders;
pub use mounts::{AddMount, Mount, MountRef, SetMount};
use zim_core::fs::{AbsPath, EntryKind};
use zim_core::linked_data::Link;
use zim_core::vault::VaultId;
use zim_crypto::{KemPublicKey, PublicKey, Signed};
use zim_did::Did;

use url::Url;

/// Command names — the shell registers them, the SPA invokes them.
pub mod cmd {
    pub const BOOT: &str = "boot";
    pub const DEFAULT_HUB: &str = "default_hub";
    pub const HUB_LOGIN_START: &str = "hub_login_start";
    pub const HUB_LOGIN_COMPLETE: &str = "hub_login_complete";
    pub const VAULT_LIST: &str = "vault_list";
    pub const VAULT_CREATE: &str = "vault_create";
    pub const VAULT_HEAD: &str = "vault_head";
    pub const VAULT_LS: &str = "vault_ls";
    pub const VAULT_CAT: &str = "vault_cat";
    pub const VAULT_ADD: &str = "vault_add";
    pub const VAULT_MKDIR: &str = "vault_mkdir";
    pub const VAULT_RM: &str = "vault_rm";
    pub const VAULT_MV: &str = "vault_mv";
    pub const VAULT_LOG: &str = "vault_log";
    pub const VAULT_SHARES: &str = "vault_shares";
    pub const VAULT_PUBLICATION: &str = "vault_publication";
    pub const VAULT_PUBLISH: &str = "vault_publish";
    pub const VAULT_UNPUBLISH: &str = "vault_unpublish";
    pub const PEERS_LIST: &str = "peers_list";
    pub const MOUNT_LIST: &str = "mount_list";
    pub const MOUNT_ADD: &str = "mount_add";
    pub const MOUNT_SET: &str = "mount_set";
    pub const MOUNT_START: &str = "mount_start";
    pub const MOUNT_STOP: &str = "mount_stop";
    pub const MOUNT_REMOVE: &str = "mount_remove";
    pub const PICK_FOLDER: &str = "pick_folder";
}

/// What `boot` learned. Safe to call again after a reload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BootInfo {
    pub home: PathBuf,
    /// This device's identity — the same key the CLI shows.
    pub peer_id: PublicKey,
    /// This device's X-Wing key, signed by `peer_id` — what vault
    /// shares for it are sealed to.
    pub kem_key: Signed<KemPublicKey>,
    pub port: u16,
    /// A hub session is already on disk.
    pub hub_linked: bool,
    /// The `zim` version this app was built against.
    pub app_version: String,
    /// The running daemon's version.
    pub daemon_version: String,
}

impl BootInfo {
    /// The daemon is usable but not the app's exact version (it's ahead
    /// within the same major) — worth a warning, not a refusal.
    pub fn version_differs(&self) -> bool {
        self.app_version != self.daemon_version
    }
}

/// A vault's current head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub id: VaultId,
    pub height: u64,
    pub link: Link,
}

/// A device-code login waiting for approval on the hub.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairInfo {
    pub hub_url: Url,
    pub verification_url: Url,
    pub code: String,
    pub pubkey: PublicKey,
}

/// A finished hub login.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoginInfo {
    pub hub_url: Url,
}

/// `hub_login_start`'s argument.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoginStart {
    pub hub_url: Url,
}

/// `vault_create`'s argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateVault {
    pub name: String,
}

/// An argument naming just a vault (`vault_head`, `vault_shares`,
/// `vault_publication`, `vault_publish`, `vault_unpublish`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultRef {
    pub vault: VaultId,
}

/// An argument naming a path in a vault (`vault_ls`, `vault_cat`,
/// `vault_mkdir`, `vault_rm`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultPath {
    pub vault: VaultId,
    pub path: AbsPath,
    /// Read the vault as it was at this height (`vault_ls`, `vault_cat`);
    /// `None` = the current head. Writes ignore it.
    #[serde(default)]
    pub at: Option<u64>,
}

/// `vault_shares`' reply: who holds the vault, from its decrypted
/// roster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holders {
    /// Everyone who can read and write.
    pub members: Vec<PublicKey>,
    /// Peers that hold the vault without being members (hubs, mirrors).
    pub sync: Vec<PublicKey>,
}

/// One row of `vault_ls`'s reply: a name and a kind, never the entry
/// itself (an entry carries key material).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub name: String,
    pub kind: EntryKind,
}

/// `vault_log`'s argument: one page of the version chain, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogPage {
    pub vault: VaultId,
    /// Height to start from; `None` = the current head.
    pub from: Option<u64>,
    pub limit: u64,
}

/// One version in the chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub height: u64,
    pub link: Link,
    /// The device that saved it; `None` when the daemon doesn't hold the
    /// manifest.
    pub author: Option<PublicKey>,
}

/// A contact in the daemon's peer list (`peers_list`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub nick: String,
    pub did: Did,
    /// Auto-shared into vaults this device owns.
    pub trusted: bool,
}

/// `vault_mv`'s argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultMove {
    pub vault: VaultId,
    pub from: AbsPath,
    pub to: AbsPath,
}
