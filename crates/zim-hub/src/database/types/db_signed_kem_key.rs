use serde::Serialize;
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::sqlite::{SqliteArgumentValue, SqliteTypeInfo, SqliteValueRef};
use sqlx::{Decode, Encode, Sqlite, Type};
use zim_crypto::SignedKemKey;

/// A device's signed X-Wing key as a database column: a BLOB of the
/// raw bytes (`kem_pk || signature`). A value that is not one is a
/// decode error for the row, not a missing key.
#[derive(Clone, Debug, Serialize, Eq, PartialEq)]
#[serde(transparent)]
pub struct DbSignedKemKey(SignedKemKey);

impl From<DbSignedKemKey> for SignedKemKey {
    fn from(val: DbSignedKemKey) -> Self {
        val.0
    }
}

impl From<SignedKemKey> for DbSignedKemKey {
    fn from(key: SignedKemKey) -> Self {
        Self(key)
    }
}

impl std::ops::Deref for DbSignedKemKey {
    type Target = SignedKemKey;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Decode<'_, Sqlite> for DbSignedKemKey {
    fn decode(value: SqliteValueRef<'_>) -> Result<Self, BoxDynError> {
        let bytes = <Vec<u8> as Decode<Sqlite>>::decode(value)?;
        let key = SignedKemKey::try_from(bytes.as_slice())?;
        Ok(Self(key))
    }
}

impl Encode<'_, Sqlite> for DbSignedKemKey {
    fn encode_by_ref(
        &self,
        args: &mut Vec<SqliteArgumentValue<'_>>,
    ) -> Result<IsNull, BoxDynError> {
        args.push(SqliteArgumentValue::Blob(self.0.to_bytes().into()));
        Ok(IsNull::No)
    }
}

impl Type<Sqlite> for DbSignedKemKey {
    fn compatible(ty: &SqliteTypeInfo) -> bool {
        <Vec<u8> as Type<Sqlite>>::compatible(ty)
    }

    fn type_info() -> SqliteTypeInfo {
        <Vec<u8> as Type<Sqlite>>::type_info()
    }
}
