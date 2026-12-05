//! A contact's X-Wing public key as a SQLite column.

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use zim_crypto::KemPublicKey;

/// [`KemPublicKey`] as a BLOB of its raw bytes. The column is
/// nullable, so rows read it as `Option<DbKemPublicKey>`; a value that
/// is present and is not a key fails the read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DbKemPublicKey(KemPublicKey);

impl From<KemPublicKey> for DbKemPublicKey {
    fn from(key: KemPublicKey) -> Self {
        Self(key)
    }
}

impl From<DbKemPublicKey> for KemPublicKey {
    fn from(val: DbKemPublicKey) -> Self {
        val.0
    }
}

impl FromSql for DbKemPublicKey {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        KemPublicKey::try_from(value.as_blob()?)
            .map(Self)
            .map_err(|e| FromSqlError::Other(Box::new(e)))
    }
}

impl ToSql for DbKemPublicKey {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.0.to_bytes().to_vec()))
    }
}
