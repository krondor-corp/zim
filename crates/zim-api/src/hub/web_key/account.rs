//! [`HubAccountStore`] — the account's index and inbox on the hub, as
//! an [`AccountStore`].

use async_trait::async_trait;
use zim_core::account::{AccountStore, StoredIndex, StoredInvite};

use super::transport::{call, Transport, TransportError};
use crate::hub::account::{
    decode_blob, encode_blob, DismissInviteRequest, InboxRequest, IndexRequest, StoreIndexRequest,
};

#[derive(Clone, Debug)]
pub struct HubAccountStore<T> {
    transport: T,
}

impl<T: Transport> HubAccountStore<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }
}

#[async_trait]
impl<T: Transport> AccountStore for HubAccountStore<T> {
    type Error = TransportError;

    async fn load_index(&self) -> Result<Option<StoredIndex>, TransportError> {
        let reply = match call(&self.transport, IndexRequest).await {
            Ok(reply) => reply,
            Err(e) if e.is_not_found() => return Ok(None),
            Err(e) => return Err(e),
        };
        let blob = decode_blob(&reply.blob)
            .ok_or_else(|| TransportError::decode("index blob is not base64url"))?;
        Ok(Some(StoredIndex {
            version: reply.version,
            blob,
        }))
    }

    async fn store_index(&self, replaces: u64, blob: Vec<u8>) -> Result<bool, TransportError> {
        let req = StoreIndexRequest {
            replaces,
            blob: encode_blob(&blob),
        };
        match call(&self.transport, req).await {
            Ok(()) => Ok(true),
            Err(e) if e.is_conflict() => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Invites that are not base64url cannot be anyone's; they are
    /// listed empty so the caller dismisses them like any other it
    /// cannot open.
    async fn invites(&self) -> Result<Vec<StoredInvite>, TransportError> {
        let reply = call(&self.transport, InboxRequest).await?;
        Ok(reply
            .invites
            .into_iter()
            .map(|item| StoredInvite {
                blob: decode_blob(&item.blob).unwrap_or_default(),
                id: item.id,
            })
            .collect())
    }

    async fn dismiss_invite(&self, id: &str) -> Result<(), TransportError> {
        call(&self.transport, DismissInviteRequest { id: id.to_string() }).await
    }
}
