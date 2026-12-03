//! Read-side helpers shared by the live [`WasmFs`](crate::WasmFs) and the
//! read-only [`WasmVersion`](crate::WasmVersion): both list and decrypt
//! from a materialised [`Fs`] tree, one at the head and one at a
//! historical height.

use wasm_bindgen::prelude::*;

use zim_core::fs::{AbsPath, EntryKind, Fs};

use crate::api::SdkTransport;
use zim_api::hub::web_key::HubBlobStore;

/// `Error.name` of a `cat` failure whose blob the hub doesn't have yet.
pub const BLOB_PENDING: &str = "BlobPending";

fn abs(path: &str) -> Result<AbsPath, JsError> {
    AbsPath::new(path).ok_or_else(|| JsError::new(&format!("invalid path: {path}")))
}

/// List a directory: each entry's name and kind, by name. Ordering for
/// display (directories first) is the caller's.
pub(crate) async fn ls(
    fs: &Fs<HubBlobStore<SdkTransport>>,
    path: &str,
) -> Result<Vec<(String, EntryKind)>, JsError> {
    let entries = fs
        .ls(&abs(path)?)
        .await
        .map_err(|e| JsError::new(&format!("ls: {e}")))?;
    Ok(entries
        .into_iter()
        .map(|(p, e)| {
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            (name, e.kind())
        })
        .collect())
}

/// Decrypt a file's plaintext. A blob the hub hasn't mirrored yet fails
/// with `Error.name` [`BLOB_PENDING`].
pub(crate) async fn cat(
    fs: &Fs<HubBlobStore<SdkTransport>>,
    path: &str,
) -> Result<Vec<u8>, JsValue> {
    fs.cat(&abs(path)?).await.map_err(|e| {
        let err = js_sys::Error::new(&format!("cat: {e}"));
        if e.missing_blob().is_some() {
            err.set_name(BLOB_PENDING);
        }
        err.into()
    })
}
