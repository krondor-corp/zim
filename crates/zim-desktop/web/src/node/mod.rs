//! This device, inside the desktop shell: what `boot` learned about the
//! connected daemon, and its contacts. Hub-account concepts (enrolled
//! devices, the account DID) don't exist here; the node stands in.

use std::cell::RefCell;

use zim_api::hub::{Device, DeviceKind};
use zim_desktop_ipc::{cmd, BootInfo, Peer};
use zim_did::KeyReach;

use crate::ipc::call0;

thread_local! {
    /// What `boot` learned, kept for the pages that show this device.
    static BOOT: RefCell<Option<BootInfo>> = const { RefCell::new(None) };
}

/// Remember the boot result (the desktop app calls this once connected).
pub fn set_boot(info: BootInfo) {
    BOOT.with(|b| *b.borrow_mut() = Some(info));
}

/// A hub login just finished.
pub fn mark_hub_linked() {
    BOOT.with(|b| {
        if let Some(b) = b.borrow_mut().as_mut() {
            b.hub_linked = true;
        }
    });
}

/// The connected daemon, as of the last `boot`.
pub fn boot_info() -> Option<BootInfo> {
    BOOT.with(|b| b.borrow().clone())
}

/// This device, in the hub's device shape, so author and share labels
/// can say "this device".
pub fn this_device() -> Option<Device> {
    let b = boot_info()?;
    Some(Device {
        pubkey: b.peer_id,
        kem_key: b.kem_key,
        label: Some("this device".into()),
        kind: DeviceKind::Daemon,
        reach: KeyReach::Peer,
        // Not a hub row: this device was never enrolled anywhere, so
        // there is no enrollment time to report.
        created_at: chrono::DateTime::UNIX_EPOCH,
    })
}

/// The daemon's contacts.
pub async fn peers() -> Result<Vec<Peer>, String> {
    call0(cmd::PEERS_LIST).await.map_err(|e| e.to_string())
}
