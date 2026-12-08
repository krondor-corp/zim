//! Daemon-side SQLite store shared by every table the peer keeps in
//! `log.sqlite`: the vault log ([`crate::log::SqliteVaultLog`]) and the
//! peer book ([`crate::peers::SqlitePeerStore`]). One
//! connection, one migration set — adding a table is a new `M::up` in
//! [`migrations`], not a second database.

mod client;
mod error;
mod kem_public_key;
mod key_reach;
mod key_source;
mod migrations;
mod public_key;

pub(crate) use client::Database;
pub use error::DatabaseError;
pub(crate) use error::Result;
pub(crate) use kem_public_key::DbKemPublicKey;
pub(crate) use key_reach::DbKeyReach;
pub(crate) use key_source::DbKeySource;
pub(crate) use public_key::DbPublicKey;
