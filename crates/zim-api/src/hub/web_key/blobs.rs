//! [`HubBlobStore`] — the hub's ciphertext store as a [`BlobStore`].

use std::io::Read;
use std::str::FromStr;

use async_trait::async_trait;
use bytes::Bytes;
use reqwest::{Client as HttpClient, RequestBuilder, Url};
use zim_core::blobs::{BlobError, BlobStore};
use zim_core::linked_data::Hash;

use super::transport::{call, Route, Transport, TransportError};
use crate::hub::blob::PutBlobRequest;

/// `GET /api/v0/blob/{hash}` — the raw ciphertext, not JSON.
struct GetBlob(Hash);

impl Route for GetBlob {
    fn build(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.get(
            base.join(&format!("/api/v0/blob/{}", self.0.to_hex()))
                .expect("hash is hex"),
        )
    }
}

fn store_err(e: TransportError) -> BlobError {
    BlobError::Store(anyhow::anyhow!(e))
}

/// Stateless: every read and write is one request to the hub.
#[derive(Clone, Debug)]
pub struct HubBlobStore<T> {
    transport: T,
}

impl<T: Transport> HubBlobStore<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }
}

#[async_trait]
impl<T: Transport> BlobStore for HubBlobStore<T> {
    async fn get(&self, hash: &Hash) -> Result<Bytes, BlobError> {
        match self.transport.send(GetBlob(*hash)).await {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.is_not_found() => Err(BlobError::NotFound(*hash)),
            Err(e) => Err(store_err(e)),
        }
    }

    async fn put(&self, data: Vec<u8>) -> Result<Hash, BlobError> {
        let reply = call(&self.transport, PutBlobRequest { data })
            .await
            .map_err(store_err)?;
        Hash::from_str(&reply.hash).map_err(|e| BlobError::Store(anyhow::anyhow!("{e}")))
    }

    async fn put_reader(
        &self,
        mut reader: Box<dyn Read + Send + 'static>,
    ) -> Result<Hash, BlobError> {
        let mut buf = Vec::new();
        reader
            .read_to_end(&mut buf)
            .map_err(|e| BlobError::Store(e.into()))?;
        self.put(buf).await
    }

    async fn stat(&self, hash: &Hash) -> Result<bool, BlobError> {
        match self.get(hash).await {
            Ok(_) => Ok(true),
            Err(BlobError::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }
}
