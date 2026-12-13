use serde_json::json;

use super::*;

const ALICE: &str = "did:web:hub.example.com:u:11111111-1111-4111-a111-111111111111#browser-1";

#[test]
fn alices_wrapped_key_reads_as_text_on_the_wire() {
    // Alice's browser escrows its wrapped key.
    let body = PutEscrowBody {
        did: ALICE.parse().unwrap(),
        salt: vec![0xfb, 0xff, 0x01],
        kdf: Kdf::Argon2idChaCha20Poly1305,
        wrapped_secret: vec![0xde, 0xad, 0xbe, 0xef],
    };
    let wire = serde_json::to_value(&body).unwrap();

    // The DID is one string, the bytes are unpadded base64url, and the
    // scheme is its tag.
    assert_eq!(
        wire,
        json!({
            "did": ALICE,
            "salt": "-_8B",
            "kdf": "argon2id-19456-2-1+chacha20poly1305",
            "wrapped_secret": "3q2-7w",
        })
    );
    assert_eq!(serde_json::from_value::<PutEscrowBody>(wire).unwrap(), body);
}

#[test]
fn the_hub_hands_alice_her_blob_back_with_when_it_was_stored() {
    let wire = json!({
        "did": ALICE,
        "salt": "-_8B",
        "kdf": "argon2id-19456-2-1+chacha20poly1305",
        "wrapped_secret": "3q2-7w",
        "created_at": "2026-01-02T03:04:05Z",
    });

    let blob: EscrowBlob = serde_json::from_value(wire.clone()).unwrap();

    assert_eq!(blob.did.fragment, "browser-1");
    assert_eq!(blob.salt, vec![0xfb, 0xff, 0x01]);
    assert_eq!(blob.wrapped_secret, vec![0xde, 0xad, 0xbe, 0xef]);
    assert_eq!(blob.created_at.to_rfc3339(), "2026-01-02T03:04:05+00:00");
    assert_eq!(serde_json::to_value(&blob).unwrap(), wire);
}

#[test]
fn mallorys_malformed_escrow_body_does_not_decode() {
    let good = json!({
        "did": ALICE,
        "salt": "-_8B",
        "kdf": "argon2id-19456-2-1+chacha20poly1305",
        "wrapped_secret": "3q2-7w",
    });
    let with = |field: &str, value: serde_json::Value| {
        let mut body = good.clone();
        body[field] = value;
        serde_json::from_value::<PutEscrowBody>(body)
    };

    // A DID with no device fragment, a scheme the hub does not know,
    // and bytes that are not base64url.
    assert!(with("did", json!("did:web:hub.example.com:u:someone")).is_err());
    assert!(with("kdf", json!("rot13")).is_err());
    assert!(with("salt", json!("not base64!")).is_err());
    assert!(with("wrapped_secret", json!("+/+/")).is_err());

    // The tag round-trips through its text form too.
    assert_eq!(
        "argon2id-19456-2-1+chacha20poly1305".parse::<Kdf>(),
        Ok(Kdf::Argon2idChaCha20Poly1305)
    );
    assert!("rot13".parse::<Kdf>().is_err());
}
