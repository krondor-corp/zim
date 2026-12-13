//! An Ed25519 identity key as a SQLite column.

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use zim_crypto::PublicKey;

/// [`PublicKey`] as a BLOB of its 32 raw bytes. A value that is not a
/// key fails the read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DbPublicKey(PublicKey);

impl From<PublicKey> for DbPublicKey {
    fn from(key: PublicKey) -> Self {
        Self(key)
    }
}

impl From<DbPublicKey> for PublicKey {
    fn from(val: DbPublicKey) -> Self {
        val.0
    }
}

impl FromSql for DbPublicKey {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        PublicKey::try_from(value.as_blob()?)
            .map(Self)
            .map_err(|e| FromSqlError::Other(Box::new(e)))
    }
}

impl ToSql for DbPublicKey {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.0.to_bytes().to_vec()))
    }
}
