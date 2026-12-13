//! Where a key came from, as a SQLite column.

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use zim_did::WebDid;

use crate::peers::KeySource;

const PEER: &str = "peer";
const RESOLVED_PREFIX: &str = "resolved:";

/// [`KeySource`] as TEXT: `peer`, or `resolved:<did:web…>`. Anything
/// else fails the read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DbKeySource(KeySource);

impl From<KeySource> for DbKeySource {
    fn from(source: KeySource) -> Self {
        Self(source)
    }
}

impl From<DbKeySource> for KeySource {
    fn from(val: DbKeySource) -> Self {
        val.0
    }
}

impl FromSql for DbKeySource {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = value.as_str()?;
        if text == PEER {
            return Ok(Self(KeySource::Peer));
        }
        let did = text
            .strip_prefix(RESOLVED_PREFIX)
            .ok_or_else(|| FromSqlError::Other(format!("not a source: `{text}`").into()))?;
        let did = WebDid::parse(did).map_err(|e| FromSqlError::Other(Box::new(e)))?;
        Ok(Self(KeySource::Resolved { did }))
    }
}

impl ToSql for DbKeySource {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(match &self.0 {
            KeySource::Peer => PEER.to_string(),
            KeySource::Resolved { did } => format!("{RESOLVED_PREFIX}{did}"),
        }))
    }
}
