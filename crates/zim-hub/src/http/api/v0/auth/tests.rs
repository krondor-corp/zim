//! Device-code polls against an in-memory hub database.

use zim_api::hub::DeviceCodePollBody;
use zim_crypto::PrivateKey;

use super::poll::{poll, Poll};
use crate::database::models::{DeviceCodeGrant, UserPeer};
use crate::test_fixtures::user;
use crate::Database;

/// The poll `key`'s daemon sends for `code`: its possession proof and
/// its signed KEM key.
fn poll_body(key: &PrivateKey, code: &str) -> DeviceCodePollBody {
    let mut payload = code.as_bytes().to_vec();
    payload.extend_from_slice(&key.public().to_bytes());
    DeviceCodePollBody {
        code: code.to_string(),
        signature: key.sign(&payload),
        kem_key: key.signed_kem_key(),
    }
}

#[tokio::test]
async fn alices_laptop_polls_until_she_approves_and_is_then_enrolled() {
    let db = Database::in_memory().await;
    let alice = user(&db, "alice").await;
    let laptop = PrivateKey::generate();

    // The laptop starts a login, committing to its key.
    let grant = DeviceCodeGrant::create(&laptop.public(), "laptop", &db)
        .await
        .unwrap();
    let code = grant.code();

    // It polls before Alice has approved: pending, nothing enrolled.
    let first = poll(poll_body(&laptop, code), &db).await.unwrap();
    assert_eq!(first, Poll::Pending);
    assert!(UserPeer::find_by_pubkey(&laptop.public(), &db)
        .await
        .unwrap()
        .is_none());

    // Alice approves; the very next poll is the enrollment.
    assert!(DeviceCodeGrant::approve(code, alice.id(), &db)
        .await
        .unwrap());
    let second = poll(poll_body(&laptop, code), &db).await.unwrap();
    assert_eq!(second, Poll::Enrolled(laptop.public()));

    // The device row carries the laptop's KEM key, and the code is spent.
    let row = UserPeer::find_by_pubkey(&laptop.public(), &db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.user_id(), alice.id());
    assert_eq!(row.label(), Some("laptop"));
    let again = poll(poll_body(&laptop, code), &db).await.unwrap();
    assert_eq!(again, Poll::Gone("code not found"));
}

#[tokio::test]
async fn mallory_cannot_ride_alices_approved_code() {
    let db = Database::in_memory().await;
    let alice = user(&db, "alice").await;
    let laptop = PrivateKey::generate();
    let mallory = PrivateKey::generate();

    // Alice's laptop starts a login and she approves it.
    let grant = DeviceCodeGrant::create(&laptop.public(), "laptop", &db)
        .await
        .unwrap();
    let code = grant.code();
    DeviceCodeGrant::approve(code, alice.id(), &db)
        .await
        .unwrap();

    // Mallory saw the code and polls with her own key's proof.
    let hers = poll(poll_body(&mallory, code), &db).await.unwrap();
    assert_eq!(hers, Poll::Unauthorized("signature does not verify"));

    // She replays the laptop's real signature with her own KEM key.
    let mut spliced = poll_body(&laptop, code);
    spliced.kem_key = mallory.signed_kem_key();
    let spliced = poll(spliced, &db).await.unwrap();
    assert_eq!(
        spliced,
        Poll::Unauthorized("kem_key is not signed by pubkey")
    );

    // Neither enrolled anything, and the laptop can still finish.
    assert!(UserPeer::list_for_user(alice.id(), &db)
        .await
        .unwrap()
        .is_empty());
    let laptops = poll(poll_body(&laptop, code), &db).await.unwrap();
    assert_eq!(laptops, Poll::Enrolled(laptop.public()));
}

#[tokio::test]
async fn a_grant_row_with_a_corrupt_key_is_an_error_not_a_grant() {
    let db = Database::in_memory().await;
    let laptop = PrivateKey::generate();
    let grant = DeviceCodeGrant::create(&laptop.public(), "laptop", &db)
        .await
        .unwrap();

    // Something truncates the committed key.
    sqlx::query("UPDATE device_code_grants SET pubkey = ? WHERE code = ?")
        .bind(vec![7u8; 5])
        .bind(grant.code())
        .execute(&*db)
        .await
        .unwrap();

    // Reading the grant fails; the poll never sees a keyless grant.
    let found = DeviceCodeGrant::find(grant.code(), &db).await;
    assert!(
        matches!(found, Err(sqlx::Error::ColumnDecode { .. })),
        "{found:?}"
    );
    assert!(poll(poll_body(&laptop, grant.code()), &db).await.is_err());
}
