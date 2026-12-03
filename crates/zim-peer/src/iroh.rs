//! The iroh bridge: re-exports of the networking/blobs types the peer
//! machinery uses, plus conversions between zim's crypto/hash types and
//! iroh's. This crate is where zim couples to iroh; `zim-core` is
//! iroh-free (and wasm-clean) by construction.

use std::sync::Arc;

// Key conversions
use zim_crypto::{PrivateKey, PublicKey};

pub fn to_iroh_public_key(key: &PublicKey) -> iroh::PublicKey {
    iroh::PublicKey::from_bytes(&key.to_bytes()).expect("valid public key")
}

pub fn from_iroh_public_key(key: &iroh::PublicKey) -> PublicKey {
    PublicKey::from(*key.as_bytes())
}

pub fn to_iroh_secret_key(key: &PrivateKey) -> iroh::SecretKey {
    iroh::SecretKey::from_bytes(&key.to_bytes())
}

pub fn from_iroh_secret_key(key: &iroh::SecretKey) -> PrivateKey {
    PrivateKey::from(key.to_bytes())
}

// Re-export iroh networking types
pub use iroh::address_lookup::MemoryLookup;
pub use iroh::endpoint::{Connection, SendStream};
pub use iroh::protocol::{AcceptError, ProtocolHandler, Router};
pub use iroh::{
    Endpoint, EndpointAddr, EndpointId, PublicKey as IrohPublicKey, SecretKey as IrohSecretKey,
    TransportAddr,
};
pub use iroh_mainline_address_lookup::DhtAddressLookup;

/// The rustls crypto provider zim's iroh endpoints run on: aws-lc-rs,
/// with X25519MLKEM768 preferred (rustls `prefer-post-quantum`). The
/// ring provider has no post-quantum key exchange, so the provider is
/// pinned here explicitly rather than left to iroh's feature-selected
/// default.
pub fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// An endpoint builder with zim's baseline: the node's identity key as
/// the iroh secret key, the post-quantum-preferring
/// [`crypto_provider`], and iroh's default relays. No address lookup is
/// configured — callers add what they need.
pub fn endpoint_builder(secret: &PrivateKey) -> iroh::endpoint::Builder {
    Endpoint::builder(iroh::endpoint::presets::Empty)
        .crypto_provider(crypto_provider())
        .relay_mode(iroh::endpoint::default_relay_mode())
        .secret_key(to_iroh_secret_key(secret))
}

// Re-export iroh-blobs types
pub use iroh_blobs::api::blobs::{BlobReader, BlobStatus as ApiBlobStatus, Blobs};
pub use iroh_blobs::api::downloader::{Downloader, Shuffled};
pub use iroh_blobs::api::Store;
pub use iroh_blobs::api::{ExportBaoError, RequestError};
pub use iroh_blobs::store::mem::MemStore;
pub use iroh_blobs::{BlobFormat, BlobsProtocol, Hash, HashAndFormat, ALPN as BLOBS_ALPN};

// Conversions between our blake3 [`Hash`](zim_core::linked_data::Hash)
// and `iroh_blobs::Hash` — both are `[u8; 32]` newtypes.
pub fn to_iroh_hash(h: zim_core::linked_data::Hash) -> iroh_blobs::Hash {
    iroh_blobs::Hash::from_bytes(*h.as_bytes())
}

pub fn from_iroh_hash(h: iroh_blobs::Hash) -> zim_core::linked_data::Hash {
    zim_core::linked_data::Hash::from_bytes(*h.as_bytes())
}
