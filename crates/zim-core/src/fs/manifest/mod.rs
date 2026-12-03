//! The [`Manifest`]: one version of a vault, as it is stored and sent.
//!
//! Each save produces a new manifest pointing back at the previous one,
//! forming an immutable history chain. Format version 2 splits it in
//! two (the full specification is `docs/architecture/vaults/manifest.md`):
//!
//! - **Plaintext** — what a peer that is *not* a member (a hub, a
//!   mirror) needs to store and serve the vault: the format `version`,
//!   `height`, the `previous` / `root` / `ops` links, `pins`, the
//!   already-encrypted `metadata` pack, the genesis `nonce`, and a list
//!   of opaque, unaddressed [`SealedShare`]s.
//! - **Encrypted roster** — who the members and sync peers are, who
//!   wrote this version, and their signature. AEAD under a key derived
//!   from the root ratchet at this height, so only members read it.
//!
//! A manifest holder therefore sees the chain's shape and how many
//! shares there are — not who holds them, where the vault is mirrored,
//! or who wrote what. There is no vault name here: names are local
//! labels.
//!
//! The vault's id is *derived*: `blake3(genesis manifest blob)` (see
//! `zim_core::vault::VaultId`). Genesis carries a random `nonce` so
//! identical-content vaults can't collide on it; the same nonce is the
//! domain-separating context every share is sealed under.
//!
//! [`Manifest`] is the sealed, on-the-wire value. A member turns it into
//! an [`OpenManifest`] with [`Manifest::open`].

use serde::{Deserialize, Serialize};

use crate::linked_data::{BlockEncoded, CodecError, Link};
use zim_crypto::{
    EntryRatchet, PrivateKey, PublicKey, SealedShare, SealedShareError, SecretError, Signature,
};

use super::content_store::Metadata;
use super::pins::Pins;
use super::roster::Roster;

/// The manifest format this build reads and writes.
pub const MANIFEST_VERSION: u32 = 2;

/// Domain separation for the manifest signature.
const SIGNATURE_LABEL: &[u8] = b"zim/manifest/v2";

/// Errors building or opening a manifest.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    /// DAG-CBOR encode/decode failed.
    #[error("codec error: {0}")]
    Codec(#[from] CodecError),
    /// The manifest is in a format this build does not understand.
    #[error("unsupported manifest version {0} (this build reads version {MANIFEST_VERSION})")]
    UnsupportedVersion(u32),
    /// No share opened with the reader's key: the reader is not a
    /// member at this height. Indistinguishable (by design) from a
    /// manifest whose shares are junk.
    #[error("no share in this manifest opens with this key")]
    NotAMember,
    /// A share is sealed at or before the height of the manifest it
    /// sits in; a newer `sealed_at` means the manifest is corrupt.
    #[error("share sealed at height {sealed_at} is newer than manifest height {height}")]
    SealedAfterManifest { sealed_at: u64, height: u64 },
    /// The roster did not decrypt under the root ratchet's roster key.
    #[error("roster does not decrypt")]
    RosterUnreadable,
    /// The author's signature does not cover these contents.
    #[error("signature verification failed")]
    SignatureVerificationFailed,
    /// Sealing a share failed.
    #[error("share: {0}")]
    Share(#[from] SealedShareError),
    /// Encrypting the roster failed.
    #[error("roster encryption: {0}")]
    Secret(#[from] SecretError),
}

/// The plaintext half of a manifest: everything a non-member may see.
/// Also the builder input — fill one in, then [`Manifest::seal`] it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestBody {
    /// Format version; checked on open.
    pub version: u32,
    /// Random salt minted at genesis and carried forward verbatim by
    /// every save. Makes the genesis hash (the vault id) unique and is
    /// the context every share is sealed under.
    pub nonce: [u8; 16],
    /// Height in the version chain (0 at genesis).
    pub height: u64,
    /// Link to the previous manifest version. Default for genesis.
    pub previous: Link,
    /// Link to the root directory body of the file tree.
    pub root: Link,
    /// Link to the encrypted path operations log. Default if empty.
    pub ops: Link,
    /// Hashes of every blob this version needs.
    #[serde(default)]
    pub pins: Pins,
    /// All dir bodies (ciphertext) packed inline.
    #[serde(default)]
    pub metadata: Metadata,
    /// The root ratchet sealed to each member. Unaddressed; kept sorted
    /// so the order says nothing about who was added when.
    pub shares: Vec<SealedShare>,
}

impl ManifestBody {
    /// A genesis body: fresh nonce, height 0, nothing linked yet.
    pub fn genesis(root: Link) -> Self {
        let mut nonce = [0u8; 16];
        getrandom::getrandom(&mut nonce).expect("os rng");
        Self {
            version: MANIFEST_VERSION,
            nonce,
            height: 0,
            previous: Link::default(),
            root,
            ops: Link::default(),
            pins: Pins::default(),
            metadata: Metadata::new(),
            shares: Vec::new(),
        }
    }
}

/// What the roster ciphertext holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SealedRoster {
    roster: Roster,
    /// Lamport clock value at the time of this save.
    ops_clock: u64,
    author: PublicKey,
    signature: Signature,
}

/// Exactly what the author signs: every plaintext field and the roster
/// contents, minus the signature itself.
#[derive(Serialize)]
struct Signable<'a> {
    body: &'a ManifestBody,
    roster: &'a Roster,
    ops_clock: u64,
    author: &'a PublicKey,
}

fn signable_bytes(
    body: &ManifestBody,
    roster: &Roster,
    ops_clock: u64,
    author: &PublicKey,
) -> Result<Vec<u8>, ManifestError> {
    let encoded = serde_ipld_dagcbor::to_vec(&Signable {
        body,
        roster,
        ops_clock,
        author,
    })
    .map_err(|_| CodecError::EncodeError)?;
    let mut bytes = Vec::with_capacity(SIGNATURE_LABEL.len() + encoded.len());
    bytes.extend_from_slice(SIGNATURE_LABEL);
    bytes.extend_from_slice(&encoded);
    Ok(bytes)
}

/// One sealed vault version. Serialized using DAG-CBOR; its hash is the
/// version's link (and, for genesis, the vault id).
#[serde_with::serde_as]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    body: ManifestBody,
    /// `SealedRoster`, AEAD-encrypted under the root ratchet's roster
    /// key at `body.height`.
    #[serde_as(as = "serde_with::Bytes")]
    roster: Vec<u8>,
}

/// A manifest a member has opened: the roster, who wrote it, and the
/// root ratchet state at its height.
#[derive(Debug, Clone)]
pub struct OpenManifest {
    pub roster: Roster,
    /// Lamport clock at save time; seeds the in-memory ops log.
    pub ops_clock: u64,
    /// The member who wrote this version. Signature already verified.
    pub author: PublicKey,
    /// The root ratchet as of this manifest's height. Its `.key()` is
    /// the root dir + ops-log key.
    pub root_ratchet: EntryRatchet,
}

impl Manifest {
    /// Seal `body` and `roster` into a manifest signed by `author`.
    /// `root_ratchet` is the root state **at `body.height`**.
    pub fn seal(
        mut body: ManifestBody,
        roster: &Roster,
        ops_clock: u64,
        root_ratchet: &EntryRatchet,
        author: &PrivateKey,
    ) -> Result<Self, ManifestError> {
        body.version = MANIFEST_VERSION;
        body.shares.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        let author_id = author.public();
        let signature = author.sign(&signable_bytes(&body, roster, ops_clock, &author_id)?);
        let sealed = SealedRoster {
            roster: roster.clone(),
            ops_clock,
            author: author_id,
            signature,
        };
        let roster = root_ratchet.roster_key().encrypt(&sealed.encode()?)?;
        Ok(Self { body, roster })
    }

    /// Open the manifest as the holder of `key`: find our share by
    /// trial decryption, catch the ratchet up, decrypt the roster and
    /// check the author's signature.
    pub fn open(&self, key: &PrivateKey) -> Result<OpenManifest, ManifestError> {
        self.check_version()?;
        let kem = key.kem();
        for share in &self.body.shares {
            match self.open_with_share(share, &kem) {
                Err(ManifestError::NotAMember) => continue,
                opened => return opened,
            }
        }
        Err(ManifestError::NotAMember)
    }

    /// Open the manifest with a share held outside it (a detached share
    /// handed over out of band) or one of its own. `NotAMember` if the
    /// share is not sealed to `kem` for this vault.
    pub fn open_with_share(
        &self,
        share: &SealedShare,
        kem: &zim_crypto::KemSecretKey,
    ) -> Result<OpenManifest, ManifestError> {
        self.check_version()?;
        let grant = match share.open(kem, &self.body.nonce) {
            Ok(grant) => grant,
            Err(SealedShareError::NotForRecipient) => return Err(ManifestError::NotAMember),
            Err(e) => return Err(e.into()),
        };
        let height = self.body.height;
        if grant.sealed_at > height {
            return Err(ManifestError::SealedAfterManifest {
                sealed_at: grant.sealed_at,
                height,
            });
        }
        self.open_with_ratchet(grant.ratchet.advanced_by(height - grant.sealed_at))
    }

    /// Open with the root ratchet state at this manifest's height
    /// already in hand.
    fn open_with_ratchet(&self, root_ratchet: EntryRatchet) -> Result<OpenManifest, ManifestError> {
        let plaintext = root_ratchet
            .roster_key()
            .decrypt(&self.roster)
            .map_err(|_| ManifestError::RosterUnreadable)?;
        let sealed = SealedRoster::decode(&plaintext)?;
        let bytes = signable_bytes(&self.body, &sealed.roster, sealed.ops_clock, &sealed.author)?;
        sealed
            .author
            .verify(&bytes, &sealed.signature)
            .map_err(|_| ManifestError::SignatureVerificationFailed)?;
        Ok(OpenManifest {
            roster: sealed.roster,
            ops_clock: sealed.ops_clock,
            author: sealed.author,
            root_ratchet,
        })
    }

    fn check_version(&self) -> Result<(), ManifestError> {
        if self.body.version != MANIFEST_VERSION {
            return Err(ManifestError::UnsupportedVersion(self.body.version));
        }
        Ok(())
    }

    /* Plaintext getters — available to members and non-members alike */

    /// The plaintext half.
    pub fn body(&self) -> &ManifestBody {
        &self.body
    }

    pub fn version(&self) -> u32 {
        self.body.version
    }

    pub fn nonce(&self) -> &[u8; 16] {
        &self.body.nonce
    }

    pub fn root(&self) -> &Link {
        &self.body.root
    }

    pub fn pins(&self) -> &Pins {
        &self.body.pins
    }

    /// The pins that are file content: [`Self::pins`] minus this
    /// version's ops-log blob and previous manifest. This is the live
    /// pin set an [`Fs`](super::Fs) carries between saves; the other
    /// two are per-version and re-derived at the next save.
    pub fn file_pins(&self) -> Pins {
        let mut pins = self.body.pins.clone();
        pins.remove(&self.body.ops.hash());
        pins.remove(&self.body.previous.hash());
        pins
    }

    pub fn previous(&self) -> &Link {
        &self.body.previous
    }

    /// True for a genesis manifest (no previous version).
    pub fn is_genesis(&self) -> bool {
        self.body.previous == Link::default()
    }

    pub fn height(&self) -> u64 {
        self.body.height
    }

    pub fn ops(&self) -> &Link {
        &self.body.ops
    }

    pub fn metadata(&self) -> &Metadata {
        &self.body.metadata
    }

    /// The sealed shares. Opaque: their count is all a non-member learns.
    pub fn shares(&self) -> &[SealedShare] {
        &self.body.shares
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Alice's genesis manifest for a vault she shares with `others`,
    /// mirrored on `sync`.
    fn genesis(
        alice: &PrivateKey,
        others: &[&PrivateKey],
        sync: &[PublicKey],
    ) -> (Manifest, EntryRatchet) {
        let root = EntryRatchet::seed();
        let mut body = ManifestBody::genesis(Link::default());
        let mut roster = Roster::new();
        for member in std::iter::once(&alice).chain(others) {
            roster.add_member(member.public(), member.kem().public());
            body.shares
                .push(SealedShare::seal(&root, 0, &member.kem().public(), &body.nonce).unwrap());
        }
        for node in sync {
            roster.add_sync(*node);
        }
        (
            Manifest::seal(body, &roster, 7, &root, alice).unwrap(),
            root,
        )
    }

    #[test]
    fn bob_opens_alices_manifest_and_sees_the_roster_and_its_author() {
        let alice = PrivateKey::generate();
        let bob = PrivateKey::generate();
        let hub = PrivateKey::generate().public();
        let (manifest, root) = genesis(&alice, &[&bob], &[hub]);

        let open = manifest.open(&bob).unwrap();
        assert_eq!(open.author, alice.public());
        assert!(open.roster.is_member(&alice.public()));
        assert!(open.roster.is_member(&bob.public()));
        assert_eq!(open.roster.sync().collect::<Vec<_>>(), vec![&hub]);
        assert_eq!(open.ops_clock, 7);
        assert_eq!(open.root_ratchet.key(), root.key());
    }

    #[test]
    fn mallory_holding_the_manifest_bytes_learns_no_identities() {
        let alice = PrivateKey::generate();
        let bob = PrivateKey::generate();
        let hub = PrivateKey::generate().public();
        let (manifest, _) = genesis(&alice, &[&bob], &[hub]);

        // She is not a member, so nothing opens for her.
        let mallory = PrivateKey::generate();
        assert!(matches!(
            manifest.open(&mallory),
            Err(ManifestError::NotAMember)
        ));

        // And the stored bytes name nobody: no member's or sync peer's
        // identity key, no KEM key.
        let bytes = manifest.encode().unwrap();
        let contains = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        for key in [alice.public(), bob.public(), hub] {
            assert!(!contains(&key.to_bytes()));
        }
        assert!(!contains(&bob.kem().public().to_bytes()[..64]));

        // All she can count is the shares, and they look alike.
        assert_eq!(manifest.shares().len(), 2);
        assert_eq!(
            manifest.shares()[0].as_bytes().len(),
            manifest.shares()[1].as_bytes().len()
        );
    }

    #[test]
    fn a_manifest_survives_storage_and_still_opens() {
        let alice = PrivateKey::generate();
        let (manifest, _) = genesis(&alice, &[], &[]);

        let decoded = Manifest::decode(&manifest.encode().unwrap()).unwrap();
        assert_eq!(decoded, manifest);
        assert_eq!(decoded.open(&alice).unwrap().author, alice.public());
    }

    #[test]
    fn mallory_tampering_with_any_plaintext_field_breaks_the_signature() {
        let alice = PrivateKey::generate();
        let (manifest, _) = genesis(&alice, &[], &[]);

        // A relay adds a pin (or rewrites any other plaintext field)…
        let mut moved = manifest.clone();
        moved
            .body
            .pins
            .insert(crate::linked_data::Hash::from([9u8; 32]));
        assert!(matches!(
            moved.open(&alice),
            Err(ManifestError::SignatureVerificationFailed)
        ));
        let mut taller = manifest.clone();
        taller.body.height = 1;
        assert!(taller.open(&alice).is_err());

        // …or strips a share to lock a member out.
        let bob = PrivateKey::generate();
        let (shared, _) = genesis(&alice, &[&bob], &[]);
        let mut stripped = shared.clone();
        stripped.body.shares.pop();
        let outcomes = [stripped.open(&alice), stripped.open(&bob)];
        assert!(outcomes.iter().all(|o| matches!(
            o,
            Err(ManifestError::SignatureVerificationFailed) | Err(ManifestError::NotAMember)
        )));
        assert!(outcomes
            .iter()
            .any(|o| matches!(o, Err(ManifestError::SignatureVerificationFailed))));
    }

    #[test]
    fn mallory_cannot_swap_in_her_own_roster() {
        // Mallory was a member once, so she holds an old root state. She
        // re-encrypts a roster naming herself the author under a key she
        // can derive — but she cannot produce Alice's signature over it,
        // and signing as herself is caught by the validation rules
        // (author must be in the previous roster), not here.
        let alice = PrivateKey::generate();
        let (manifest, root) = genesis(&alice, &[], &[]);

        let mut forged = manifest.clone();
        let fake = SealedRoster {
            roster: Roster::new(),
            ops_clock: 0,
            author: alice.public(),
            signature: Signature::from_bytes(&[0u8; 64]),
        };
        forged.roster = root.roster_key().encrypt(&fake.encode().unwrap()).unwrap();
        assert!(matches!(
            forged.open(&alice),
            Err(ManifestError::SignatureVerificationFailed)
        ));
    }

    #[test]
    fn a_manifest_from_another_format_version_is_refused_by_name() {
        let alice = PrivateKey::generate();
        let (mut manifest, _) = genesis(&alice, &[], &[]);
        manifest.body.version = 3;
        assert!(matches!(
            manifest.open(&alice),
            Err(ManifestError::UnsupportedVersion(3))
        ));
    }

    #[test]
    fn a_share_claiming_to_be_sealed_after_its_manifest_is_rejected() {
        let alice = PrivateKey::generate();
        let root = EntryRatchet::seed();
        let mut body = ManifestBody::genesis(Link::default());
        body.height = 3;
        body.shares
            .push(SealedShare::seal(&root, 4, &alice.kem().public(), &body.nonce).unwrap());
        let mut roster = Roster::new();
        roster.add_member(alice.public(), alice.kem().public());
        let manifest = Manifest::seal(body, &roster, 0, &root, &alice).unwrap();

        assert!(matches!(
            manifest.open(&alice),
            Err(ManifestError::SealedAfterManifest {
                sealed_at: 4,
                height: 3
            })
        ));
    }
}
