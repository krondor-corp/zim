//! `vault_add`'s target in request headers: the body is the file's raw
//! bytes, so the vault and path can't ride in an `args` struct.

use zim_core::fs::AbsPath;
use zim_core::vault::VaultId;

use super::CommandError;

/// Where `vault_add` carries its target, since the body is the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddHeaders {
    pub vault: VaultId,
    pub path: AbsPath,
}

const VAULT_HEADER: &str = "x-zim-vault";
const PATH_HEADER: &str = "x-zim-path";

impl AddHeaders {
    /// `(name, value)` pairs to put on the request. The path is
    /// percent-encoded: header values can't carry raw UTF-8.
    pub fn to_pairs(&self) -> [(&'static str, String); 2] {
        [
            (VAULT_HEADER, self.vault.to_string()),
            (
                PATH_HEADER,
                percent_encode(&self.path.as_ref().to_string_lossy()),
            ),
        ]
    }

    /// Parse them back, looking headers up with `get`.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, CommandError> {
        let bad = |m: &str| CommandError::BadRequest(m.to_string());
        let vault = get(VAULT_HEADER)
            .ok_or_else(|| bad("missing vault header"))?
            .parse()
            .map_err(|e| CommandError::BadRequest(format!("bad vault id: {e}")))?;
        let raw = get(PATH_HEADER).ok_or_else(|| bad("missing path header"))?;
        let path = percent_decode(&raw)
            .and_then(AbsPath::new)
            .ok_or_else(|| bad("path header isn't an absolute path"))?;
        Ok(Self { vault, path })
    }
}

/// Unreserved characters and `/` pass through; everything else is `%XX`.
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alice_notes_with_spaces_and_unicode_survive_the_header_round_trip() {
        // Alice adds "/Notes/café plan.md" to her vault.
        let sent = AddHeaders {
            vault: VaultId::default(),
            path: AbsPath::new("/Notes/café plan.md").unwrap(),
        };

        let pairs = sent.to_pairs();
        let got = AddHeaders::from_lookup(|name| {
            pairs
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.clone())
        })
        .unwrap();

        assert_eq!(got, sent);
        // Headers stay plain ASCII.
        assert!(pairs[1].1.is_ascii());
    }
    #[test]
    fn bob_gets_a_typed_error_for_a_relative_path_header() {
        let err = AddHeaders::from_lookup(|name| match name {
            VAULT_HEADER => Some(VaultId::default().to_string()),
            _ => Some("notes.md".to_string()),
        })
        .unwrap_err();

        assert!(matches!(err, CommandError::BadRequest(_)));
    }
}
