//! `/api/v0/vaults/{vault_id}/mirror` — whether the caller publishes a
//! vault through the public gateway (`/gw/{vault_id}/…`), publish it, or
//! stop. A route per file.
//!
//! A grant is a [`Share`](zim_core::fs::Share) sealed to the hub's own
//! key and kept off the manifest, so the hub can read but never author.

pub mod publish;
pub mod status;
pub mod unpublish;
