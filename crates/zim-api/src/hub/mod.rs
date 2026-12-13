//! Typed hub HTTP client — a module per subject, a file per request.
//!
//! Each request type documents the hub route it targets. The hub server
//! (`zim-hub`) serializes the **same wire types** and compiles the
//! **same request impls** defined here, so the shapes can't drift; the
//! route *paths* still have no compile-time link — if you change a path
//! here, change the matching `zim-hub` route.

pub mod account;
#[cfg(feature = "admin")]
pub mod admin;
pub mod auth;
// Part of the `vault` capability (same speakers: wasm SDK + hub server)
// even though the route is vault-agnostic — blobs are content-addressed.
#[cfg(feature = "vault")]
pub mod blob;
pub mod client;
pub mod devices;
pub mod did_doc;
pub mod escrow;
pub mod jwt;
// `/api/v0/vaults/{id}/mirror` — publishing through the gateway. Its own
// subject, not `vault`: daemons speak it, and they never speak the mirror
// surface.
pub mod mirror;
pub mod resolver;
#[cfg(feature = "vault")]
pub mod vault;
pub mod vaults;
mod wire;
// The web key's client over the vault and account routes. Same speakers
// as `vault`, plus the e2e harness.
#[cfg(feature = "vault")]
pub mod web_key;

#[cfg(feature = "admin")]
pub use admin::{AdminActionRequest, AdminUser, AdminUsers, AdminUsersRequest};
pub use auth::{
    DeviceCodePollBody, DeviceCodePollOk, DeviceCodePollRequest, DeviceCodeStart,
    DeviceCodeStartBody, DeviceCodeStartRequest, Me, MeRequest,
};
pub use client::HubClient;
pub use devices::{
    Device, DeviceKind, DevicesRequest, DevicesResponse, EnrollChallenge, EnrollChallengeRequest,
    RemoveDeviceRequest, SelfEnrollBody, SelfEnrollRequest,
};
pub use did_doc::{DidDoc, DidDocRequest};
pub use escrow::{
    EscrowBlob, EscrowListItem, GetEscrowRequest, Kdf, ListEscrowRequest, PutEscrowBody,
    PutEscrowRequest,
};
pub use mirror::{
    PublicationRequest, PublicationResponse, PublishBody, PublishRequest, UnpublishRequest,
};
pub use resolver::HttpDidResolver;
pub use vaults::VaultItem;
