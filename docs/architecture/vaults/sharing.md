# Vault Sharing

Sharing is membership. A vault's roster lists its members and the peers that
hold it without being members. The roster is encrypted inside the manifest;
see [Manifest Format And Validation](manifest.md) for the layout.

## Members And Sync Peers

A member is `{ sign_id, kem_pk }`: an Ed25519 identity and the X-Wing key the
vault's root state is sealed to. The manifest carries one sealed share per
member. Shares are unaddressed; a member finds its own by trial decryption.

A sync peer is a node id in the roster's `sync` list: a hub or mirror that
stores the vault's ciphertext and passes it on. It holds no share and cannot
read the vault or its roster.

There is no routing information on a share. A browser key has no endpoint, so
a vault it belongs to lists the hub as a sync peer; daemons push to every
member and every sync peer, and a push to a key with no endpoint fails
harmlessly.

## Authority

The manifest has no permanent owner-only ACL. A later manifest is valid when
its author is a member in the preceding manifest's roster. Every current
member can therefore author the next state, including changing the roster.

Removing a member re-seeds the root lineage and re-seals it to every remaining
member from the `kem_pk` values in the roster, in the same save. The removed
member cannot open that version or any later one. It cannot revoke plaintext
or historical state the member already obtained. A removal also overrides
anything the removed member wrote on a concurrent branch (rule 2 in
[manifest.md](manifest.md#validation-rules)).

## Genesis Roster

A new vault can start with several members and sync peers in its genesis
manifest (`Vault::init_with`). That keeps the vault a single height-0 head
instead of a genesis plus an immediate membership save.

Both create paths seal to the whole account:

- **Browser** — resolves the user's `did:web` document to every enrolled key
  and the key agreement key each one signed, and lists the hub as a sync peer.
- **Daemon** — when `hub-session.json` exists, reads the hub's device roster
  (`GET /api/v0/devices`, the same call `zim hub peers sync` makes). Every
  device becomes a member; each device's key agreement key is checked against
  the device's own identity first, and a mismatch fails the create. The hub is
  listed as a sync peer when any device is a web key. A roster lookup failure
  fails the create rather than silently sealing to the owner only. An unpaired
  daemon, or `zim vault create --private`, seals to the daemon alone.

The daemon announces the genesis head to every member and sync peer.

A web key has no endpoint to announce to and the hub serves no vault list, so
the daemon also drops an invite in the web key's inbox on the hub
(`POST /api/v0/inbox/:pubkey`): the vault id and the daemon's label, sealed
with X-Wing to the web key. It does this at create for every web key on the
account roster, and at `zim vault shares add` for a member whose DID resolves
through a hub. It is best effort; a hub that does not know the recipient
answers 404 and the share still stands. See
[the account index and inbox](hub.md#finding-vaults-the-account-index-and-the-inbox).

## Vault Names

A manifest carries no name. Each peer keeps its own label for a vault
(`VaultLog::label`). The creator's label is the name given at create time; a
vault that arrives by sync is labelled `vault-<first 8 hex of the id>` until
renamed (`zim vault rename`, `POST /api/v0/vaults/:id/rename`). A daemon's
labels never leave it. A web key's labels are in its account index, which the
hub stores encrypted to that key.

## DID Expansion

The daemon resolves a supplied DID outside the peer protocol. The peer layer
handles only concrete keys. There are two resolutions, for two jobs:

- `zim_did::resolve_reaches` is identity expansion: a DID to the identity keys
  it names, `Reach { client, host }`. Unsharing uses it (it removes every key
  the DID resolves to) and so does the daemon's accept policy. It carries no
  key agreement key.
- `zim_did::resolve_members` is what sharing uses: an account `did:web` to
  `{ sign_id, kem_pk }` per listed device, plus the hub that hosts the account,
  which joins the sync list. Every listed device must have a `keyAgreement`
  entry that the device signed. One without it, or with an entry that does not
  verify, fails the resolution (`ResolveError::InvalidDocument`); the share is
  not made for the remaining devices either.

A bare `did:key` is not a share target. It names an identity key and no key
agreement key, so `resolve_members` refuses it. A daemon is shared with as a
paired contact: `zim peers add` fetches the signed key agreement key from the
peer once, verifies it, and stores it with the contact, and a share to that
contact (by nick, or by the `did:key` of a contact) uses the stored key. Sharing
never fetches a key. A `did:key` that is not a contact fails with 409 and a
"pair with this peer first" message; a contact added while its peer was
unreachable has no key yet and fails with 409 until `zim peers add` is run
again with the peer online or with `--kem-key`.

## Key Agreement Keys

Each key holder derives an X-Wing (X25519 + ML-KEM-768) keypair from its seed:
`PrivateKey::kem()` in `zim-crypto` runs HKDF-SHA256 over the seed with the
label `zim/kem/xwing/v1`. The public half travels as a `SignedKemKey`: the
1216-byte key plus an Ed25519 signature by the same holder over
`"zim/kem-binding/v1" || kem_pk`. Its text form is unpadded base64url. Every
consumer calls `SignedKemKey::verify(owner)` before using the key.

Where a sharer finds a recipient's key:

| Recipient | Source |
| --- | --- |
| Account (`did:web`) | `keyAgreement` in the DID document. `zim_did::resolve_members` returns each device as `{ sign_id, kem_pk }` and rejects a document that lists a device without an entry it signed. |
| Daemon (a paired contact) | The contacts `kem_pk` column. It is filled at pairing by `zim peers add` (from `--kem-key`, else by asking the peer with the `KemKey` wire request) and by `zim hub peers sync` (from the device roster). `SyncCoordinator::fetch_kem_key` does the ask-and-verify. Nothing fills it at share time. |
| The hub itself (publishing only; the hub is never a vault member) | `keyAgreement` in `/.well-known/did.json`. |

The hub stores the signed key in `user_peers.kem_key` as a BLOB of its raw
bytes, read through `DbSignedKemKey`; a daemon stores a contact's key in
`contacts.kem_pk` the same way, through `DbKemPublicKey`. A stored value that
does not decode fails the read of that row. It is never treated as a missing
key. Both enrollment paths
(`POST /api/v0/devices/self` and the signed `device-code/poll`) reject a key
not signed by the enrolling device. A daemon reports its own signed key at
`GET /_status/identity`.

## Acceptance Policies

Inbound announcements pass through `AcceptPolicy` before a pull begins:

- A daemon accepts an update for an existing vault, or a new vault from a known
  contact.
- A hub accepts a push when the sender is an enrolled device, or belongs to a
  user who published the vault. It cannot ask whether the sender is a member.
- Blob connections are gated separately by the same policy boundary.

Acceptance only decides whether a pull starts. A member then validates what it
pulled before any of it enters its log.

The hub's HTTP tips route serves any signed-in user who knows the vault id.
The hub cannot tell members from non-members; what it serves is ciphertext.

## Publishing Through the Hub

A member can publish a vault through the hub's public gateway
(`/gw/<vault_id>/…`). Publishing seals the current root ratchet state with
X-Wing to the hub's key agreement key as a *detached* share
(`Vault::detached_share`) and hands it to the hub, which stores it in its own
database (`vault_mirrors.share`). It never enters the manifest, and the hub
never enters the roster:

- The hub reads every later version: it steps the sealed state forward to
  the head's height (`Vault::open_with_share`).
- The hub is not a member, so no version it signs would be accepted.
  Publishing confers read access only.
- Removing any member re-seeds the root lineage, so the grant stops opening
  new versions. The vault reads as unpublished until someone publishes
  again. Versions the hub already read stay readable to it, as with any
  revoked holder.
- A grant counts only while one of the publishing user's enrolled keys is a
  member in the head's decrypted roster. The hub checks this when the grant
  arrives (if it already holds the vault) and on every gateway request.
- The hub's log holds every branch it was pushed, so the gateway resolves the
  head to serve with the member validation rules, reading through the grant,
  and fails closed on a tip it cannot validate. See
  [Publishing](hub.md#publishing).

The hub holds a published vault even when it is not on the sync list: it
pulls it from the publisher's daemons when the grant arrives, accepts their
pushes for it, and its periodic sweep keeps it current. Only whole vaults
are published; a subtree's latest location is wrapped in parent directories
the hub can't read.

Every client publishes the same way: the CLI and the desktop app through the
daemon (`/publish`, `/unpublish`, `/publication`), the hub's web app through
the SDK (`WasmFs::publish`, which seals in the browser). The vault Details
panel shows whether the signed-in account publishes the vault (the hub's
`GET …/mirror`), with the link and an Unpublish button.

Trusted-contact records still exist, but automatic trusted-contact sharing is
not wired — genesis members come from the hub's account roster, not the address
book. Adding a member remains an explicit operation; the deferred
consent model is tracked in the
[roadmap](../../product/roadmap/trusted-contact-auto-share.md).
