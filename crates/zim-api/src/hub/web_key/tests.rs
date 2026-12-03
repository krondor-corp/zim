//! Bob's web key against a hub that keeps whatever it is pushed.
//!
//! `FakeHub` answers the hub's routes from memory, with the hub's own
//! rules: it checks only that a new head chains to something it holds,
//! serves every tip, and applies a prune to the account that made it.
//! Alice owns the vault, Bob reads it with a web key, Mallory is the
//! member Alice removes.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use bytes::Bytes;
use reqwest::{Client as HttpClient, Method, Url};
use zim_core::account::Invite;
use zim_core::fs::{AbsPath, Manifest};
use zim_core::linked_data::{BlockEncoded, Hash, Link, LD_CBOR_CODEC};
use zim_core::vault::{leaf_tips, Access};

use super::*;
use crate::hub::account::{encode_blob, InboxItem, InboxResponse, IndexResponse, StoreIndexBody};
use crate::hub::blob::WriteBlobResponse;
use crate::hub::vault::{HeadsResponse, PruneBody, WriteHeadBody};

#[derive(Default)]
struct State {
    blobs: HashMap<Hash, Vec<u8>>,
    entries: Vec<(Head, Option<Link>)>,
    /// (account, link)
    prunes: Vec<(&'static str, Link)>,
    indexes: HashMap<&'static str, (u64, String)>,
    inboxes: HashMap<&'static str, Vec<InboxItem>>,
}

/// One account's session with the hub.
#[derive(Clone)]
struct FakeHub {
    state: Arc<Mutex<State>>,
    account: &'static str,
}

impl std::fmt::Debug for FakeHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FakeHub({})", self.account)
    }
}

fn status(code: u16) -> TransportError {
    TransportError {
        status: Some(code),
        message: format!("HTTP {code}"),
    }
}

fn json(value: &impl serde::Serialize) -> Result<Bytes, TransportError> {
    Ok(serde_json::to_vec(value).unwrap().into())
}

impl FakeHub {
    fn new() -> Self {
        Self {
            state: Arc::default(),
            account: "alice",
        }
    }

    fn as_account(&self, account: &'static str) -> Self {
        Self {
            state: self.state.clone(),
            account,
        }
    }

    /// The tips this account is served.
    fn tips(&self) -> Vec<Link> {
        let state = self.state.lock().unwrap();
        let hidden: Vec<Link> = state
            .prunes
            .iter()
            .filter(|(account, _)| *account == self.account)
            .map(|(_, link)| link.clone())
            .collect();
        leaf_tips(&state.entries, &hidden)
            .into_iter()
            .map(|tip| tip.link)
            .collect()
    }

    /// An enrolled device pushes a head that is not a manifest at all.
    fn push_junk(&self, height: u64) -> Link {
        let junk = b"not a manifest".to_vec();
        let link = Link::new(LD_CBOR_CODEC, Hash::new(&junk));
        let mut state = self.state.lock().unwrap();
        state.blobs.insert(link.hash(), junk);
        state.entries.push((Head::new(link.clone(), height), None));
        link
    }

    fn deliver(&self, account: &'static str, invite: Vec<u8>) {
        let mut state = self.state.lock().unwrap();
        let inbox = state.inboxes.entry(account).or_default();
        inbox.push(InboxItem {
            id: format!("invite-{}", inbox.len()),
            blob: encode_blob(&invite),
        });
    }

    fn inbox_len(&self) -> usize {
        let state = self.state.lock().unwrap();
        state.inboxes.get(self.account).map_or(0, Vec::len)
    }

    fn write_head(&self, body: &[u8]) -> Result<Bytes, TransportError> {
        let body: WriteHeadBody = serde_json::from_slice(body).unwrap();
        let hash: Hash = body.manifest_hash.parse().map_err(|_| status(400))?;
        let mut state = self.state.lock().unwrap();
        let blob = state.blobs.get(&hash).ok_or_else(|| status(404))?;
        let manifest = Manifest::decode(blob).map_err(|_| status(400))?;
        let previous = (!manifest.is_genesis()).then(|| manifest.previous().clone());
        // The hub's only check: the chain reaches something it holds.
        let chains = previous.as_ref().is_none_or(|previous| {
            state.entries.iter().any(|(head, _)| {
                head.link.hash() == previous.hash() && head.height + 1 == manifest.height()
            })
        });
        if !chains {
            return Err(status(409));
        }
        let head = Head::new(Link::new(LD_CBOR_CODEC, hash), manifest.height());
        state.entries.push((head, previous));
        json(&serde_json::json!({ "hash": body.manifest_hash, "height": manifest.height() }))
    }
}

#[async_trait]
impl Transport for FakeHub {
    async fn send<R: Route>(&self, route: R) -> Result<Bytes, TransportError> {
        let base = Url::parse("http://hub.test").unwrap();
        let request = route.build(&base, &HttpClient::new()).build().unwrap();
        let body = request
            .body()
            .and_then(|body| body.as_bytes())
            .unwrap_or_default();
        let path: Vec<&str> = request.url().path().trim_matches('/').split('/').collect();
        let me = self.account;
        match (request.method().clone(), path.as_slice()) {
            (Method::GET, ["api", "v0", "blob", hash]) => {
                let state = self.state.lock().unwrap();
                let blob = state.blobs.get(&hash.parse::<Hash>().unwrap());
                blob.cloned().map(Bytes::from).ok_or_else(|| status(404))
            }
            (Method::PUT, ["api", "v0", "blob"]) => {
                let hash = Hash::new(body);
                let mut state = self.state.lock().unwrap();
                state.blobs.insert(hash, body.to_vec());
                json(&WriteBlobResponse {
                    hash: hash.to_hex(),
                })
            }
            (Method::GET, ["api", "v0", "vaults", _, "heads"]) => {
                if self.state.lock().unwrap().entries.is_empty() {
                    return Err(status(404));
                }
                let state = self.state.lock().unwrap();
                let hidden: Vec<Link> = state
                    .prunes
                    .iter()
                    .filter(|(account, _)| *account == me)
                    .map(|(_, link)| link.clone())
                    .collect();
                json(&HeadsResponse {
                    tips: leaf_tips(&state.entries, &hidden),
                })
            }
            (Method::POST, ["api", "v0", "vaults", _, "head"]) => self.write_head(body),
            (Method::POST, ["api", "v0", "vaults", _, "prune"]) => {
                let body: PruneBody = serde_json::from_slice(body).unwrap();
                let mut state = self.state.lock().unwrap();
                state
                    .prunes
                    .extend(body.links.into_iter().map(|link| (me, link)));
                Ok(Bytes::new())
            }
            (Method::GET, ["api", "v0", "index"]) => {
                let state = self.state.lock().unwrap();
                let (version, blob) = state.indexes.get(me).ok_or_else(|| status(404))?;
                json(&IndexResponse {
                    version: *version,
                    blob: blob.clone(),
                })
            }
            (Method::PUT, ["api", "v0", "index"]) => {
                let body: StoreIndexBody = serde_json::from_slice(body).unwrap();
                let mut state = self.state.lock().unwrap();
                let stored = state.indexes.get(me).map_or(0, |(version, _)| *version);
                if stored != body.replaces {
                    return Err(status(409));
                }
                state.indexes.insert(me, (stored + 1, body.blob));
                Ok(Bytes::new())
            }
            (Method::GET, ["api", "v0", "inbox"]) => {
                let state = self.state.lock().unwrap();
                json(&InboxResponse {
                    invites: state.inboxes.get(me).cloned().unwrap_or_default(),
                })
            }
            (Method::DELETE, ["api", "v0", "inbox", id]) => {
                let mut state = self.state.lock().unwrap();
                if let Some(inbox) = state.inboxes.get_mut(me) {
                    inbox.retain(|item| item.id != *id);
                }
                Ok(Bytes::new())
            }
            (method, _) => panic!("FakeHub has no route for {method} {}", request.url()),
        }
    }
}

fn member(key: &PrivateKey) -> Member {
    Member {
        sign_id: key.public(),
        kem_pk: key.kem().public(),
    }
}

struct Cast {
    hub: FakeHub,
    bob: WebKey<FakeHub>,
    bobs_key: PrivateKey,
    mallory: WebKey<FakeHub>,
    alices: HubVault<FakeHub>,
}

/// Alice makes a vault at the hub with Bob and Mallory on it.
async fn cast() -> Cast {
    let hub = FakeHub::new();
    let bobs_key = PrivateKey::generate();
    let mallorys_key = PrivateKey::generate();
    let alice = WebKey::new(hub.as_account("alice"), PrivateKey::generate());
    let alices = alice
        .create(
            "plans".to_string(),
            &[member(&bobs_key), member(&mallorys_key)],
            &[],
        )
        .await
        .expect("alice creates");
    Cast {
        bob: WebKey::new(hub.as_account("bob"), bobs_key.clone()),
        bobs_key,
        mallory: WebKey::new(hub.as_account("mallory"), mallorys_key),
        hub,
        alices,
    }
}

async fn write(vault: &mut HubVault<FakeHub>, path: &str, body: &'static [u8]) -> Link {
    vault
        .fs()
        .add(&AbsPath::new(path).unwrap(), Cursor::new(body))
        .await
        .unwrap();
    vault.save().await.expect("save")
}

async fn read(vault: &HubVault<FakeHub>, path: &str) -> Option<Vec<u8>> {
    vault.fs().cat(&AbsPath::new(path).unwrap()).await.ok()
}

#[tokio::test]
async fn bob_learns_of_alices_vault_from_his_inbox_and_opens_it() {
    let mut cast = cast().await;
    let id = cast.alices.id();
    write(&mut cast.alices, "/a.md", b"from alice").await;

    // Nothing tells Bob's web key about the vault yet.
    assert!(cast.bob.vaults().await.unwrap().is_empty());

    // Alice drops an invite, sealed to Bob's key agreement key.
    let invite = Invite {
        vault_id: id,
        label: "plans".to_string(),
    };
    let sealed = invite.seal(&cast.bobs_key.kem().public()).unwrap();
    cast.hub.deliver("bob", sealed);

    // Bob's list takes it in, under Alice's label, and empties the inbox.
    let vaults = cast.bob.vaults().await.unwrap();
    assert_eq!(vaults.len(), 1);
    assert_eq!(
        (vaults[0].vault_id, vaults[0].label.as_str()),
        (id, "plans")
    );
    assert_eq!(vaults[0].anchor, None);
    assert_eq!(cast.hub.as_account("bob").inbox_len(), 0);

    // Opening it validates a head and keeps it as the anchor.
    let bobs = cast.bob.open(id).await.expect("bob opens");
    assert_eq!(bobs.label(), "plans");
    assert_eq!(
        read(&bobs, "/a.md").await.as_deref(),
        Some(&b"from alice"[..])
    );
    let vaults = cast.bob.vaults().await.unwrap();
    assert_eq!(
        vaults[0].anchor.as_ref().map(|head| &head.link),
        Some(cast.alices.manifest_link())
    );
}

#[tokio::test]
async fn bob_lands_on_alices_head_past_mallorys_fork_and_a_junk_tip() {
    let mut cast = cast().await;
    let id = cast.alices.id();
    write(&mut cast.alices, "/a.md", b"from alice").await;
    let bobs_first = cast.bob.open(id).await.expect("bob opens");

    // Mallory holds the vault as it is before Alice removes her.
    let mut mallorys = cast.mallory.open(id).await.expect("mallory opens");

    // Alice removes Mallory and writes on.
    let mallorys_id = mallorys.private_key().public();
    cast.alices.remove_member(&mallorys_id).unwrap();
    let alices_head = write(&mut cast.alices, "/a.md", b"after the removal").await;

    // Mallory extends the version from before her removal, higher than
    // Alice's head, and some enrolled device pushes plain junk.
    write(&mut mallorys, "/a.md", b"mallory was here").await;
    let forked = write(&mut mallorys, "/b.md", b"and here").await;
    let junk = cast.hub.push_junk(9);

    // The hub stored all three branches and serves them to Bob.
    let served = cast.hub.as_account("bob").tips();
    assert_eq!(
        served,
        vec![junk.clone(), forked.clone(), alices_head.clone()]
    );

    // Bob's web key rejects both and reads Alice's version.
    let bobs = cast.bob.open(id).await.expect("bob opens");
    assert_eq!(bobs.manifest_link(), &alices_head);
    assert_eq!(
        read(&bobs, "/a.md").await.as_deref(),
        Some(&b"after the removal"[..])
    );
    assert_eq!(read(&bobs, "/b.md").await, None);

    // It pruned them: the hub serves Bob's account only Alice's head.
    assert_eq!(cast.hub.as_account("bob").tips(), vec![alices_head.clone()]);
    // A prune is Bob's verdict, not the hub's: Mallory's account still
    // sees every branch.
    assert_eq!(cast.hub.as_account("mallory").tips().len(), 3);

    // A handle Bob had open from before follows to the same place.
    let mut bobs_first = bobs_first;
    assert!(cast.bob.refresh(&mut bobs_first).await.unwrap());
    assert_eq!(bobs_first.manifest_link(), &alices_head);
}

#[tokio::test]
async fn bob_follows_alice_and_walks_back_through_her_versions() {
    let mut cast = cast().await;
    let id = cast.alices.id();
    let genesis = cast.alices.manifest_link().clone();
    let mut bobs = cast.bob.open(id).await.expect("bob opens");

    // Nothing moved: a refresh is one look at the tips.
    assert!(!cast.bob.refresh(&mut bobs).await.unwrap());

    let first = write(&mut cast.alices, "/a.md", b"first").await;
    let second = write(&mut cast.alices, "/a.md", b"second").await;
    assert!(cast.bob.refresh(&mut bobs).await.unwrap());
    assert_eq!(read(&bobs, "/a.md").await.as_deref(), Some(&b"second"[..]));

    // History is the chain under the head Bob trusts, newest first.
    let alice = cast.alices.private_key().public();
    let history = cast.bob.history(id, None, 10).await.unwrap();
    let rows: Vec<_> = history
        .iter()
        .map(|v| (v.height, v.manifest.clone(), v.author, v.access))
        .collect();
    assert_eq!(
        rows,
        vec![
            (2, second, Some(alice), Access::Readable),
            (1, first.clone(), Some(alice), Access::Readable),
            (0, genesis, Some(alice), Access::Readable),
        ]
    );
    // A later page starts where it is told to.
    let page = cast.bob.history(id, Some(1), 1).await.unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].manifest, first);

    // An old version opens as it was.
    let then = cast.bob.open_at(id, 1).await.expect("open version 1");
    assert_eq!(read(&then, "/a.md").await.as_deref(), Some(&b"first"[..]));
    assert!(matches!(
        cast.bob.open_at(id, 7).await,
        Err(WebKeyError::NoSuchVersion(7))
    ));
}
