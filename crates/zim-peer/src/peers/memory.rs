//! In-memory [`PeerStore`] for tests.

use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::RwLock;
use zim_crypto::PublicKey;

use crate::peers::{PeerEntry, PeerStore, PeerStoreError};

#[derive(Debug, Clone, Default)]
pub struct MemoryPeerStore {
    inner: Arc<RwLock<Vec<PeerEntry>>>,
}

impl MemoryPeerStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MemoryPeerError {}

#[async_trait]
impl PeerStore for MemoryPeerStore {
    type Error = MemoryPeerError;

    async fn list(&self) -> Result<Vec<PeerEntry>, PeerStoreError<Self::Error>> {
        Ok(self.inner.read().await.clone())
    }

    async fn upsert(&self, entry: PeerEntry) -> Result<(), PeerStoreError<Self::Error>> {
        let mut guard = self.inner.write().await;
        match guard.iter_mut().find(|e| e.sign_id == entry.sign_id) {
            Some(existing) => *existing = entry,
            None => guard.push(entry),
        }
        Ok(())
    }

    async fn remove(&self, sign_id: &PublicKey) -> Result<PeerEntry, PeerStoreError<Self::Error>> {
        let mut guard = self.inner.write().await;
        let at = guard
            .iter()
            .position(|e| &e.sign_id == sign_id)
            .ok_or_else(|| PeerStoreError::NotFound(sign_id.to_hex()))?;
        Ok(guard.remove(at))
    }
}
