//! `zim hub peers sync` — write the account's device roster into the
//! local peer book.
//!
//! Reads `GET /api/v0/devices` (the account and every key enrolled to
//! it, via `zim_api::hub`) and writes each device other than this
//! daemon as a key **resolved from your account's DID**, with the
//! reach the roster gives it, **trusted** — these are *your own*
//! devices, so they're auto-shared into the vaults you own. A device's
//! identity and key agreement key are verified together before it is
//! written; a device the hub lists with a key it did not sign is
//! reported and left out. The account's relayed key is pinned: a
//! roster naming a different one fails the sync and writes nothing.
//! This is how the book follows your account's daemons as they come
//! and go. Idempotent: re-running only adds what's new and drops what
//! the account no longer lists.

use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;
use clap::Args;
use zim_api::hub::Device;
use zim_crypto::PublicKey;
use zim_did::{ResolvedMember, ResolvedMembers, WebDid};
use zim_peer::{write_account, PeerEntry, PeerStore, SqlitePeerStore};

use crate::cli::op::Op;
use crate::cli::ops::hub::{load_hub_client, HubSessionError};
use crate::cli::ui;
use crate::context::paths;

#[derive(Args, Debug, Clone)]
pub struct Sync {}

#[derive(Debug, serde::Serialize)]
pub struct SyncOutput {
    pub hub_url: String,
    /// `(nick, did)` for each device freshly added this run.
    pub added: Vec<(String, String)>,
    /// Count of roster devices already present in the book.
    pub already: usize,
    /// `(nick, did)` for each device the account no longer lists.
    pub removed: Vec<(String, String)>,
    /// `(nick, did)` for each device the hub listed with a key
    /// agreement key that device did not sign. Not added.
    pub rejected: Vec<(String, String)>,
}

/// What folding a roster into the book did.
#[derive(Debug, Default, PartialEq)]
struct Folded {
    added: Vec<(String, String)>,
    already: usize,
    removed: Vec<(String, String)>,
    rejected: Vec<(String, String)>,
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Session(#[from] HubSessionError),
    #[error(transparent)]
    Api(#[from] zim_api::ApiError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("peer book: {0}")]
    Peers(String),
}

#[async_trait]
impl Op for Sync {
    type Context = ();
    type Output = SyncOutput;
    type Error = SyncError;

    async fn build_context(&self) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn run(&self, _ctx: ()) -> Result<SyncOutput, SyncError> {
        let client = load_hub_client()?;
        let self_pk = client.self_pubkey();
        let roster = client.roster().await?;

        let home = paths::home_dir(None)?;
        let store = SqlitePeerStore::open(&paths::log_file(&home))
            .map_err(|e| SyncError::Peers(e.to_string()))?;
        let folded = fold_roster(&store, &roster.account, &roster.devices, &self_pk).await?;

        Ok(SyncOutput {
            hub_url: client.hub_url().to_string(),
            added: folded.added,
            already: folded.already,
            removed: folded.removed,
            rejected: folded.rejected,
        })
    }
}

fn named(entry: &PeerEntry) -> (String, String) {
    (entry.label.clone(), entry.did().to_string())
}

/// Write every roster device but our own into `store` as a key of
/// `account`.
async fn fold_roster(
    store: &SqlitePeerStore,
    account: &WebDid,
    devices: &[Device],
    self_pk: &PublicKey,
) -> Result<Folded, SyncError> {
    let before = store
        .resolved_from(account)
        .await
        .map_err(|e| SyncError::Peers(e.to_string()))?;

    let mut folded = Folded::default();
    let mut members = Vec::new();
    let mut nicks = BTreeMap::new();
    for d in devices {
        // Never add ourselves to our own peer book.
        if &d.pubkey == self_pk {
            continue;
        }
        // Identity and KEM key go in together, so vaults can be shared
        // to the device without reaching it — but only if the device
        // itself signed the key. The hub passes it on; it does not get
        // to vouch.
        let Ok(kem_pk) = d.kem_key.verify(&d.pubkey) else {
            folded.rejected.push((d.nick(), d.did().to_string()));
            continue;
        };
        nicks.insert(d.pubkey, d.nick());
        members.push(ResolvedMember {
            sign_id: d.pubkey,
            kem_pk: kem_pk.clone(),
            reach: d.reach,
        });
    }

    // One write of the whole account: your own devices are trusted, so
    // they auto-share into the vaults you own. A changed relayed key
    // fails here with nothing written.
    let written = write_account(
        store,
        account,
        ResolvedMembers { members },
        |member| nicks[&member.sign_id].clone(),
        true,
    )
    .await
    .map_err(|e| SyncError::Peers(e.to_string()))?;

    for entry in &written {
        match before.iter().any(|b| b.sign_id == entry.sign_id) {
            true => folded.already += 1,
            false => folded.added.push(named(entry)),
        }
    }
    folded.removed = before
        .iter()
        .filter(|b| written.iter().all(|w| w.sign_id != b.sign_id))
        .map(named)
        .collect();
    Ok(folded)
}

impl fmt::Display for SyncOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{} {}",
            ui::success("synced", "hub peers"),
            ui::dim(&self.hub_url)
        )?;
        for (nick, did) in &self.added {
            writeln!(f, "  + {} {}", ui::ident(nick), ui::dim(did))?;
        }
        for (nick, did) in &self.removed {
            writeln!(f, "  - {} {}", ui::ident(nick), ui::dim(did))?;
        }
        for (nick, did) in &self.rejected {
            writeln!(
                f,
                "  {} {} {}",
                ui::failure("rejected", nick),
                ui::dim(did),
                ui::bad("listed with a key agreement key it did not sign")
            )?;
        }
        if self.added.is_empty() {
            write!(
                f,
                "  {} ({} already known)",
                ui::dim("no new devices"),
                self.already
            )?;
        } else {
            write!(
                f,
                "  {} added, {} already known",
                ui::num(self.added.len().to_string()),
                self.already
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use zim_api::hub::DeviceKind;
    use zim_crypto::PrivateKey;
    use zim_did::{Did, KeyReach};
    use zim_peer::KeySource;

    use super::*;

    fn alice() -> WebDid {
        WebDid::parse("did:web:hub.example.com:u:alice").unwrap()
    }

    fn daemon(key: &PrivateKey, label: &str) -> Device {
        Device {
            pubkey: key.public(),
            kem_key: key.signed_kem_key(),
            did: None,
            label: Some(label.into()),
            kind: DeviceKind::Daemon,
            reach: KeyReach::Peer,
            created_at: None,
        }
    }

    fn browser(key: &PrivateKey, hub: PublicKey) -> Device {
        Device {
            kind: DeviceKind::Web,
            reach: KeyReach::Relay { peer: hub },
            ..daemon(key, "browser")
        }
    }

    #[tokio::test]
    async fn alices_laptop_learns_her_other_devices_with_their_keys() {
        let laptop = PrivateKey::generate();
        let desktop = PrivateKey::generate();
        let web = PrivateKey::generate();
        let hub = PrivateKey::generate().public();
        let store = SqlitePeerStore::in_memory().unwrap();

        // The hub lists all three of Alice's devices.
        let roster = [
            daemon(&laptop, "laptop"),
            daemon(&desktop, "desktop"),
            browser(&web, hub),
        ];
        let folded = fold_roster(&store, &alice(), &roster, &laptop.public())
            .await
            .unwrap();

        // The laptop adds the other two, not itself.
        let nicks: Vec<_> = folded.added.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(nicks, ["desktop", "browser"]);
        assert!(folded.rejected.is_empty());

        // Each arrived whole: trusted, with the key it signed, as a
        // key of her account.
        let stored = store.get(&desktop.public()).await.unwrap().unwrap();
        assert!(stored.trusted);
        assert_eq!(stored.kem_pk, desktop.kem().public());
        assert_eq!(stored.reach, KeyReach::Peer);
        assert_eq!(stored.source, KeySource::Resolved { did: alice() });
        // The browser is reached through the hub.
        let stored = store.get(&web.public()).await.unwrap().unwrap();
        assert_eq!(stored.reach, KeyReach::Relay { peer: hub });

        // Syncing again adds nothing.
        let again = fold_roster(&store, &alice(), &roster, &laptop.public())
            .await
            .unwrap();
        assert!(again.added.is_empty());
        assert_eq!(again.already, 2);

        // Alice retires the desktop. The next sync drops it.
        let roster = [daemon(&laptop, "laptop"), browser(&web, hub)];
        let after = fold_roster(&store, &alice(), &roster, &laptop.public())
            .await
            .unwrap();
        let desktop_did = Did::from_key(&desktop.public()).to_string();
        assert_eq!(after.removed, [("desktop".to_string(), desktop_did)]);
        assert!(store.get(&desktop.public()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_device_the_hub_lists_with_mallorys_key_is_reported_not_added() {
        let laptop = PrivateKey::generate();
        let desktop = PrivateKey::generate();
        let phone = PrivateKey::generate();
        let mallory = PrivateKey::generate();
        let store = SqlitePeerStore::in_memory().unwrap();

        // The hub lists Alice's desktop with a key Mallory signed.
        let mut swapped = daemon(&desktop, "desktop");
        swapped.kem_key = mallory.signed_kem_key();
        let roster = [swapped, daemon(&phone, "phone")];

        let folded = fold_roster(&store, &alice(), &roster, &laptop.public())
            .await
            .unwrap();

        // The swap is named in the output, and the desktop stays out of
        // the book: nothing would be sealed to Mallory.
        let desktop_did = Did::from_key(&desktop.public()).to_string();
        assert_eq!(folded.rejected, [("desktop".to_string(), desktop_did)]);
        assert!(store.get(&desktop.public()).await.unwrap().is_none());

        // The honest entry still lands.
        assert!(store.get(&phone.public()).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn mallorys_hub_lists_a_new_browser_key_for_alice_and_the_sync_fails() {
        let laptop = PrivateKey::generate();
        let web = PrivateKey::generate();
        let hub = PrivateKey::generate().public();
        let store = SqlitePeerStore::in_memory().unwrap();

        // Alice's laptop has synced: her browser key is pinned.
        let roster = [daemon(&laptop, "laptop"), browser(&web, hub)];
        fold_roster(&store, &alice(), &roster, &laptop.public())
            .await
            .unwrap();
        let pinned = store.list().await.unwrap();

        // Mallory takes over the hub and lists her own key as Alice's
        // browser key. It is properly signed — by Mallory.
        let mallory = PrivateKey::generate();
        let roster = [daemon(&laptop, "laptop"), browser(&mallory, hub)];
        let refused = fold_roster(&store, &alice(), &roster, &laptop.public()).await;

        // The sync fails and the book is as it was: new vaults are not
        // sealed to Mallory.
        assert!(matches!(refused, Err(SyncError::Peers(_))));
        assert_eq!(store.list().await.unwrap(), pinned);
    }
}
