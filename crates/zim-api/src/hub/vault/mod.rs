//! `/api/v0/vaults/{vault_id}/*` — one vault's mirror surface: its
//! tips, head writes, and prunes. (Ciphertext blobs are the vault-agnostic
//! [`super::blob`] — content-addressed, no vault id in the request.)
//!
//! Spoken by the browser wasm SDK (`zim-hub-wasm`, per-call JWT auth
//! through its own dispatcher) and serialized by the hub server. Daemons
//! sync vaults over iroh, not these routes.

pub mod heads;
pub mod prune;
pub mod write_head;

pub use heads::{HeadsRequest, HeadsResponse};
pub use prune::{PruneBody, PruneRequest, MAX_PRUNE_LINKS};
pub use write_head::{WriteHeadBody, WriteHeadRequest, WriteHeadResponse};
