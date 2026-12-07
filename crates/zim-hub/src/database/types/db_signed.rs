use serde::Serialize;
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::sqlite::{SqliteArgumentValue, SqliteTypeInfo, SqliteValueRef};
use sqlx::{Decode, Encode, Sqlite, Type};
use zim_crypto::{Signable, Signed};

/// A [`Signed`] value as a database column: a BLOB of the raw bytes
/// (`value || signature`). A value that is not one is a decode error
/// for the row, not a missing value.
#[derive(Clone, Debug, Serialize, Eq, PartialEq)]
#[serde(transparent)]
pub struct DbSigned<T: Signable>(Signed<T>);

impl<T: Signable> From<DbSigned<T>> for Signed<T> {
    fn from(val: DbSigned<T>) -> Self {
        val.0
    }
}

impl<T: Signable> From<Signed<T>> for DbSigned<T> {
    fn from(signed: Signed<T>) -> Self {
        Self(signed)
    }
}

impl<T: Signable> std::ops::Deref for DbSigned<T> {
    type Target = Signed<T>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> Decode<'_, Sqlite> for DbSigned<T>
where
    T: Signable + for<'a> TryFrom<&'a [u8]>,
{
    fn decode(value: SqliteValueRef<'_>) -> Result<Self, BoxDynError> {
        let bytes = <Vec<u8> as Decode<Sqlite>>::decode(value)?;
        let signed = Signed::try_from(bytes.as_slice())?;
        Ok(Self(signed))
    }
}

impl<T: Signable> Encode<'_, Sqlite> for DbSigned<T> {
    fn encode_by_ref(
        &self,
        args: &mut Vec<SqliteArgumentValue<'_>>,
    ) -> Result<IsNull, BoxDynError> {
        args.push(SqliteArgumentValue::Blob(self.0.to_bytes().into()));
        Ok(IsNull::No)
    }
}

impl<T: Signable> Type<Sqlite> for DbSigned<T> {
    fn compatible(ty: &SqliteTypeInfo) -> bool {
        <Vec<u8> as Type<Sqlite>>::compatible(ty)
    }

    fn type_info() -> SqliteTypeInfo {
        <Vec<u8> as Type<Sqlite>>::type_info()
    }
}
