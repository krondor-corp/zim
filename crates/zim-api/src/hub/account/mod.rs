//! `/api/v0/index` and `/api/v0/inbox` — what the hub stores for an
//! account's web key without being able to read it: the encrypted
//! account index, and the invites other members drop for it.
//!
//! The plaintext shapes and the crypto are `zim_core::account`. Blobs
//! cross the wire as unpadded base64url.

pub mod inbox;
pub mod index;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;

pub use inbox::{
    DismissInviteRequest, InboxItem, InboxRequest, InboxResponse, InviteBody, InviteRequest,
    MAX_INVITE_BYTES,
};
pub use index::{IndexRequest, IndexResponse, StoreIndexBody, StoreIndexRequest, MAX_INDEX_BYTES};

/// Opaque bytes as they ride in a JSON body.
pub fn encode_blob(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// `None` when `text` is not base64url.
pub fn decode_blob(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}
