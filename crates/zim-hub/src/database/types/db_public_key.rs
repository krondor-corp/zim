use serde::Serialize;
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::sqlite::{SqliteArgumentValue, SqliteTypeInfo, SqliteValueRef};
use sqlx::{Decode, Encode, Sqlite, Type};
use zim_crypto::PublicKey;

/// An Ed25519 public key as a database column: a BLOB of its 32 raw
/// bytes. A value that is not a key is a decode error for the row.
#[derive(Clone, Copy, Debug, Serialize, Eq, PartialEq)]
#[serde(transparent)]
pub struct DbPublicKey(PublicKey);

impl From<DbPublicKey> for PublicKey {
    fn from(val: DbPublicKey) -> Self {
        val.0
    }
}

impl From<PublicKey> for DbPublicKey {
    fn from(key: PublicKey) -> Self {
        Self(key)
    }
}

impl std::ops::Deref for DbPublicKey {
    type Target = PublicKey;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Decode<'_, Sqlite> for DbPublicKey {
    fn decode(value: SqliteValueRef<'_>) -> Result<Self, BoxDynError> {
        let bytes = <Vec<u8> as Decode<Sqlite>>::decode(value)?;
        let key = PublicKey::try_from(bytes.as_slice())?;
        Ok(Self(key))
    }
}

impl Encode<'_, Sqlite> for DbPublicKey {
    fn encode_by_ref(
        &self,
        args: &mut Vec<SqliteArgumentValue<'_>>,
    ) -> Result<IsNull, BoxDynError> {
        args.push(SqliteArgumentValue::Blob(self.0.to_bytes().to_vec().into()));
        Ok(IsNull::No)
    }
}

impl Type<Sqlite> for DbPublicKey {
    fn compatible(ty: &SqliteTypeInfo) -> bool {
        <Vec<u8> as Type<Sqlite>>::compatible(ty)
    }

    fn type_info() -> SqliteTypeInfo {
        <Vec<u8> as Type<Sqlite>>::type_info()
    }
}
