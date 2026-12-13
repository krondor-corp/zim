//! A key's reach as a SQLite column.

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use zim_crypto::PublicKey;
use zim_did::KeyReach;

const PEER: &str = "peer";
const RELAY_PREFIX: &str = "relay:";

/// [`KeyReach`] as TEXT: `peer`, or `relay:<hub key hex>`. Anything
/// else fails the read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DbKeyReach(KeyReach);

impl From<KeyReach> for DbKeyReach {
    fn from(reach: KeyReach) -> Self {
        Self(reach)
    }
}

impl From<DbKeyReach> for KeyReach {
    fn from(val: DbKeyReach) -> Self {
        val.0
    }
}

impl FromSql for DbKeyReach {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = value.as_str()?;
        if text == PEER {
            return Ok(Self(KeyReach::Peer));
        }
        let hex = text
            .strip_prefix(RELAY_PREFIX)
            .ok_or_else(|| FromSqlError::Other(format!("not a reach: `{text}`").into()))?;
        let peer = PublicKey::from_hex(hex).map_err(|e| FromSqlError::Other(Box::new(e)))?;
        Ok(Self(KeyReach::Relay { peer }))
    }
}

impl ToSql for DbKeyReach {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(match self.0 {
            KeyReach::Peer => PEER.to_string(),
            KeyReach::Relay { peer } => format!("{RELAY_PREFIX}{}", peer.to_hex()),
        }))
    }
}
