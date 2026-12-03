use std::path::Path;

use async_trait::async_trait;

use zim_core::linked_data::Link;

mod models;

use crate::db::{Database, DatabaseError};
use models::LogEntry;
use zim_core::vault::{leaf_tips, Head, VaultId, VaultLog, VaultLogError};

#[derive(Debug, Clone)]
pub struct SqliteVaultLog {
    db: Database,
}

impl SqliteVaultLog {
    pub fn new(path: &Path) -> Result<Self, DatabaseError> {
        Ok(Self {
            db: Database::new(path)?,
        })
    }

    pub fn in_memory() -> Result<Self, DatabaseError> {
        Ok(Self {
            db: Database::in_memory()?,
        })
    }
}

#[async_trait]
impl VaultLog for SqliteVaultLog {
    type Error = DatabaseError;

    async fn exists(&self, id: VaultId) -> Result<bool, VaultLogError<Self::Error>> {
        LogEntry::exists(&self.db, id).map_err(VaultLogError::Provider)
    }

    async fn heads(
        &self,
        id: VaultId,
        height: u64,
    ) -> Result<Vec<Link>, VaultLogError<Self::Error>> {
        let strings = LogEntry::heads(&self.db, id, height).map_err(VaultLogError::Provider)?;
        strings.iter().map(|s| link(s)).collect()
    }

    async fn tips(
        &self,
        id: VaultId,
        hidden: &[Link],
    ) -> Result<Vec<Head>, VaultLogError<Self::Error>> {
        let rows = LogEntry::entries(&self.db, id).map_err(VaultLogError::Provider)?;
        let mut entries = Vec::with_capacity(rows.len());
        for (current, previous, height) in rows {
            let previous = previous.as_deref().map(link).transpose()?;
            entries.push((Head::new(link(&current)?, height), previous));
        }
        Ok(leaf_tips(&entries, hidden))
    }

    async fn append(
        &self,
        id: VaultId,
        name: String,
        current: Link,
        previous: Option<Link>,
        height: u64,
    ) -> Result<(), VaultLogError<Self::Error>> {
        let current_str = current.hash().to_string();
        let previous_str = previous.map(|l| l.hash().to_string());
        LogEntry::append(
            &self.db,
            id,
            &name,
            &current_str,
            previous_str.as_deref(),
            height,
        )
        .map_err(VaultLogError::Provider)
    }

    async fn height(&self, id: VaultId) -> Result<u64, VaultLogError<Self::Error>> {
        LogEntry::height(&self.db, id)
            .map_err(VaultLogError::Provider)?
            .ok_or(VaultLogError::HeadNotFound(0))
    }

    async fn has(&self, id: VaultId, link: Link) -> Result<Vec<u64>, VaultLogError<Self::Error>> {
        let hash_str = link.hash().to_string();
        LogEntry::has(&self.db, id, &hash_str).map_err(VaultLogError::Provider)
    }

    async fn list_vaults(&self) -> Result<Vec<VaultId>, VaultLogError<Self::Error>> {
        LogEntry::list_vault_ids(&self.db).map_err(VaultLogError::Provider)
    }

    async fn prune(&self, id: VaultId, links: &[Link]) -> Result<(), VaultLogError<Self::Error>> {
        let hashes: Vec<String> = links.iter().map(|l| l.hash().to_string()).collect();
        LogEntry::prune(&self.db, id, &hashes).map_err(VaultLogError::Provider)
    }

    async fn label(&self, id: VaultId) -> Result<Option<String>, VaultLogError<Self::Error>> {
        LogEntry::label(&self.db, id).map_err(VaultLogError::Provider)
    }

    async fn set_label(
        &self,
        id: VaultId,
        label: String,
    ) -> Result<(), VaultLogError<Self::Error>> {
        LogEntry::set_label(&self.db, id, &label).map_err(VaultLogError::Provider)
    }
}

/// A stored hash as the link it was appended under. Log entries are
/// always manifests, which are CBOR blobs: rebuild the link with the
/// codec `put_cbor` minted, so a head read back equals the
/// `manifest_link` that was appended.
fn link(hash: &str) -> Result<Link, VaultLogError<DatabaseError>> {
    let hash = hash.parse().map_err(|_| {
        VaultLogError::Provider(DatabaseError::Deserialize(anyhow::anyhow!(
            "invalid hash in log: {hash}"
        )))
    })?;
    Ok(Link::new(zim_core::linked_data::LD_CBOR_CODEC, hash))
}

#[cfg(test)]
mod tests {
    fn test_vault_id(byte: u8) -> zim_core::vault::VaultId {
        zim_core::vault::VaultId::from_hash(zim_core::linked_data::Hash::new(&[byte; 32]))
    }

    use super::*;

    #[tokio::test]
    async fn test_sqlite_vault_log() {
        let log = SqliteVaultLog::in_memory().unwrap();
        let id = test_vault_id(1);

        assert!(!log.exists(id).await.unwrap());

        let link0 = Link::default();
        log.append(id, "test".into(), link0.clone(), None, 0)
            .await
            .unwrap();

        assert!(log.exists(id).await.unwrap());
        assert_eq!(log.height(id).await.unwrap(), 0);

        let head = log.head(id, None).await.unwrap();
        assert_eq!(head.height, 0);

        let vaults = log.list_vaults().await.unwrap();
        assert!(vaults.contains(&id));
    }

    #[tokio::test]
    async fn alices_saved_manifest_link_is_the_head_she_reads_back() {
        let blobs = crate::BlobsProvider::memory().await.unwrap();
        let log = SqliteVaultLog::in_memory().unwrap();
        let alice = zim_crypto::PrivateKey::generate();

        // Alice creates a vault: the genesis link round-trips unchanged.
        let mut vault = crate::Vault::init("notes".into(), &alice, blobs, log)
            .await
            .unwrap();
        assert_eq!(vault.head().await.unwrap().link, *vault.manifest_link());

        // She saves locally; the log's head is exactly her new manifest link,
        // so a refresh (or a mount's reconcile poll) sees nothing to reload.
        vault.save().await.unwrap();
        assert_eq!(vault.head().await.unwrap().link, *vault.manifest_link());
        assert!(!vault.refresh().await.unwrap());
    }
}
