//! Mounts: a vault exposed as a folder through the daemon's FUSE layer.
//! The arguments and rows of the `mount_*` commands.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use zim_core::vault::VaultId;

/// One mount the daemon has registered (`mount_list`, and the reply of
/// `mount_add` / `mount_set` / `mount_start`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mount {
    pub vault: VaultId,
    /// The vault's name, when the daemon could resolve it.
    pub name: Option<String>,
    pub mountpoint: PathBuf,
    pub read_only: bool,
    /// Mounted again whenever the daemon starts.
    pub auto_mount: bool,
    /// Live right now.
    pub mounted: bool,
}

/// `mount_add`'s argument: register a mount and mount it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddMount {
    pub vault: VaultId,
    pub mountpoint: PathBuf,
    pub read_only: bool,
    pub auto_mount: bool,
}

/// `mount_set`'s argument: both flags, as the mount should now have them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetMount {
    pub mountpoint: PathBuf,
    pub read_only: bool,
    pub auto_mount: bool,
}

/// An argument naming just a mount (`mount_start`, `mount_stop`,
/// `mount_remove`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountRef {
    pub mountpoint: PathBuf,
}
