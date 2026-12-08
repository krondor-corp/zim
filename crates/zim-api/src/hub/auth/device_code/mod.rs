//! `POST /api/v0/auth/device-code/{start,poll}` — the daemon side of the
//! device-code pairing flow.
//!
//! The daemon commits to its pubkey at [`start`], the user approves the
//! returned code on the hub's `/auth/device` page, and the daemon's
//! signed [`poll`] *is* the enrollment. Every poll carries the
//! possession proof and the KEM key; there is no status-only poll. See
//! the hub handler (`zim-hub/src/http/api/v0/auth/`) for the full
//! sequence.
//!
//! `poll` answers with its status code, not just its body: `200` +
//! [`DeviceCodePollOk`] once enrolled, `202` while pending approval,
//! `410` once the code is gone or expired, `401` when the signature or
//! the KEM key is not the committed key's. Callers that need the
//! pending/gone distinction send
//! [`DeviceCodePollRequest::build_request`] themselves and match on the
//! status instead of going through [`Client::call`](crate::Client::call),
//! which treats any 2xx as a decodable body.

pub mod poll;
pub mod start;

pub use poll::{DeviceCodePollBody, DeviceCodePollOk, DeviceCodePollRequest};
pub use start::{DeviceCodeStart, DeviceCodeStartBody, DeviceCodeStartRequest};
