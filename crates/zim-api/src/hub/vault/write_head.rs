//! `POST /api/v0/vaults/{vault_id}/head` — advance the vault head.
//!
//! The client submits the blake3 hash of a manifest blob it already
//! pushed via `PUT /api/v0/blob`; the hub checks only that it chains to
//! something it holds for the vault (see the hub handler's docs).

use reqwest::{Client as HttpClient, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use zim_core::linked_data::Hash;
use zim_core::vault::VaultId;

use crate::ApiRequest;

/// The JSON body — `vault_id` rides in the path, not here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteHeadBody {
    /// blake3 of the new manifest blob (already uploaded via
    /// `PUT /api/v0/blob`); hex on the wire.
    pub manifest_hash: Hash,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteHeadResponse {
    pub hash: Hash,
    pub height: u64,
}

/// **Hub route to mirror:** `POST /api/v0/vaults/:vault_id/head`
/// (RequireUser).
pub struct WriteHeadRequest {
    pub vault_id: VaultId,
    pub manifest_hash: Hash,
}

impl ApiRequest for WriteHeadRequest {
    type Response = WriteHeadResponse;
    fn build_request(self, base: &Url, http: &HttpClient) -> RequestBuilder {
        http.post(
            base.join(&format!("/api/v0/vaults/{}/head", self.vault_id))
                .expect("vault id is hex"),
        )
        .json(&WriteHeadBody {
            manifest_hash: self.manifest_hash,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn alices_new_head_names_its_manifest_by_hex_hash() {
        let hash = Hash::new(b"alice's manifest");

        // Alice's browser submits the manifest it uploaded.
        let wire = serde_json::to_value(WriteHeadBody {
            manifest_hash: hash,
        })
        .unwrap();
        assert_eq!(wire, json!({ "manifest_hash": hash.to_hex() }));

        let back: WriteHeadBody = serde_json::from_value(wire).unwrap();
        assert_eq!(back.manifest_hash, hash);
    }

    #[test]
    fn mallorys_head_that_is_not_a_hash_never_decodes() {
        let short = json!({ "manifest_hash": "abcd" });
        let not_hex = json!({ "manifest_hash": "z".repeat(64) });
        assert!(serde_json::from_value::<WriteHeadBody>(short).is_err());
        assert!(serde_json::from_value::<WriteHeadBody>(not_hex).is_err());
    }
}
