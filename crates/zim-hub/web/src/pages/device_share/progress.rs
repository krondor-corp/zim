//! Step 3: share the chosen vaults one at a time, with per-vault status.

use std::rc::Rc;

use yew::prelude::*;
use zim_core::vault::VaultId;

use crate::api::Device;
use crate::backend::share_vault;
use zim_api::hub::VaultItem;

/// Share each vault in turn — one open + one version each, with
/// progress as it goes.
pub(super) async fn share_all(
    device: Device,
    vaults: Vec<VaultItem>,
    progress: UseReducerHandle<Progress>,
) {
    for (i, vault) in vaults.iter().enumerate() {
        share_one(device.clone(), i, vault.vault_id, progress.clone()).await;
    }
}

/// Share row `i`'s vault `id`. Takes the id rather than reading the
/// row: a reducer handle shows the state as of when it was cloned.
pub(super) async fn share_one(
    device: Device,
    i: usize,
    id: VaultId,
    progress: UseReducerHandle<Progress>,
) {
    progress.dispatch(Action::Set(i, Status::Sharing));
    let status = match share_vault(id, &device).await {
        Ok(true) => Status::Shared,
        Ok(false) => Status::Already,
        Err(e) => Status::Failed(e),
    };
    progress.dispatch(Action::Set(i, status));
}

#[derive(Clone, PartialEq)]
pub(super) enum Status {
    Queued,
    Sharing,
    Shared,
    /// The verified manifest already had the device's share.
    Already,
    Failed(String),
}

#[derive(Default, PartialEq)]
pub(super) struct Progress {
    pub(super) rows: Vec<(VaultItem, Status)>,
}

pub(super) enum Action {
    Start(Vec<VaultItem>),
    Set(usize, Status),
}

impl Reducible for Progress {
    type Action = Action;

    fn reduce(self: Rc<Self>, action: Action) -> Rc<Self> {
        let mut rows = self.rows.clone();
        match action {
            Action::Start(vaults) => {
                rows = vaults.into_iter().map(|v| (v, Status::Queued)).collect();
            }
            Action::Set(i, status) => {
                if let Some(row) = rows.get_mut(i) {
                    row.1 = status;
                }
            }
        }
        Rc::new(Progress { rows })
    }
}
