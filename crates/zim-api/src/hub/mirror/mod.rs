//! `/api/v0/vaults/{vault_id}/mirror` — whether you publish a vault
//! through the hub's public gateway, publish it, or stop. A file per
//! request.
//!
//! Publishing hands the hub a read capability: a
//! [`Share`](zim_core::fs::Share) sealed to the hub's key that stays *off*
//! the manifest (`Vault::detached_share`). The hub can read every version
//! from there on and serve it at [`gateway_url`], yet it never joins the
//! share set, so it can't author a version anyone accepts.

pub mod publication;
pub mod publish;
pub mod unpublish;

use reqwest::Url;
use zim_core::vault::VaultId;

pub use publication::{PublicationRequest, PublicationResponse};
pub use publish::{PublishBody, PublishRequest};
pub use unpublish::UnpublishRequest;

/// Where the hub at `hub` serves a published vault: `<hub>/gw/<vault_id>/`.
pub fn gateway_url(hub: &Url, vault_id: VaultId) -> Url {
    hub.join(&format!("/gw/{vault_id}/"))
        .expect("vault id is hex")
}

/// `<hub>/api/v0/vaults/<vault_id>/mirror`, every request's route.
fn route(base: &Url, vault_id: VaultId) -> Url {
    base.join(&format!("/api/v0/vaults/{vault_id}/mirror"))
        .expect("vault id is hex")
}
