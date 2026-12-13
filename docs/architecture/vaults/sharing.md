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
  the device's own identity first, and a mismatch fails the create. Each
  device carries its reach: the hub a relayed key names is listed as a sync
  peer. A roster lookup failure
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
  the DID resolves to). It carries no key agreement key.
- `zim_peer::keys_for` is what sharing uses: the peer book's keys for the DID,
  each `{ sign_id, kem_pk, reach }`. A dialed key becomes a member that is
  pushed to directly; the hub a relayed key names joins the sync list. Only a
  `did:web` with nothing stored is resolved (`zim_did::resolve_members`), and
  the result is stored first. Every listed key must have a reach and a
  `keyAgreement` entry it signed, and an account lists exactly one relayed
  key. A document that breaks this fails the resolution
  (`ResolveError::InvalidDocument`); the share is not made for the remaining
  keys either.

A bare `did:key` is not a share target. It names an identity key and no key
agreement key. A daemon is shared with as a paired peer: `zim peers add`
fetches the signed key agreement key from the peer once, verifies it, and
stores it with the identity in one write, and a share to that peer (by nick,
or by its `did:key`) uses the stored key. Sharing never fetches a key. A
`did:key` that is not in the peer book fails with 409 and a "pair with this
peer first" message.

## Key Agreement Keys

Each key holder derives an X-Wing (X25519 + ML-KEM-768) keypair from its seed:
`PrivateKey::kem()` in `zim-crypto` runs HKDF-SHA256 over the seed with the
label `zim/kem/xwing/v1`. The public half travels as a `Signed<KemPublicKey>`: the
1216-byte key plus an Ed25519 signature by the same holder over
`"zim/kem-binding/v1" || kem_pk`. Its text form is unpadded base64url. Every
consumer calls `Signed<KemPublicKey>::verify(owner)` before using the key.

Where a sharer finds a recipient's key:

| Recipient | Source |
| --- | --- |
| Account (`did:web`) | The peer book: every `PeerEntry` whose `source` is `KeySource::Resolved { did }`, each with its `sign_id`, `kem_pk` and `reach` (`KeyReach::Peer` or `KeyReach::Relay { peer }`). `zim_peer::keys_for` reads the store and resolves through the hub (`zim_did::resolve_members`, from the document's verification methods and `keyAgreement`) only when nothing is stored for the DID, storing the result. `zim peers add` on an account re-resolves it with `zim_peer::refresh_account`. Every write of an account goes through `zim_peer::write_account`, which refuses a resolution whose relayed key differs from the pinned one (`ResolveError::WebKeyChanged`) or that lists another account's key, before writing anything. |
| Daemon (a paired peer) | Its `PeerEntry`, `source` `KeySource::Peer`. `zim peers add` (from `--kem-key`, else from the peer's pong to a `Ping`, via `SyncCoordinator::fetch_kem_key`) verifies the key and writes the whole record in one `PeerStore::upsert`. A stored key without a KEM key does not exist, and nothing is fetched at share time. |
| Your own devices | `zim hub peers sync` reads the roster (`GET /api/v0/devices`: the account DID and each device with its `reach`), verifies each device's KEM key against its identity, and writes them through `write_account` as `Resolved { your account }`. A device that fails verification is listed as rejected in the output. |
| The hub itself (publishing only; the hub is never a vault member) | `keyAgreement` in `/.well-known/did.json`. |

The hub stores the signed key in `user_peers.kem_key` as a BLOB of its raw
bytes, read through `DbSigned<KemPublicKey>`; a daemon stores each key in
its `peers` table (`sign_id`, `kem_pk`, `reach`, `source`, `trusted`, `label`),
every column read through a typed wrapper (`DbPublicKey`, `DbKemPublicKey`,
`DbKeyReach`, `DbKeySource`). A stored value that
does not decode fails the read of that row. It is never treated as a missing
key. The hub's identity key columns (`user_peers.peer_pubkey`,
`device_code_grants.pubkey`) are 32-byte BLOBs read through `DbPublicKey`, with
the same rule. Both enrollment paths
(`POST /api/v0/devices/self` and the signed `device-code/poll`) reject a key
not signed by the enrolling device. A daemon reports its own signed key at
`GET /_status/identity`.

## Acceptance Policies

Inbound announcements pass through `AcceptPolicy` before a pull begins:

- A daemon accepts an update for an existing vault, or a new vault from a key
  in its peer book or the hub a stored key is reached through
  (`PeerStore::knows`). It reads the store only; nothing is resolved per
  inbound push.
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

## Sharing With a Newly Enrolled Device (Browser)

Genesis seals to the account at create time, so a device enrolled later is a
member of none of the account's existing vaults. The hub's web app adds it
itself: the web key is a member of every vault the browser created or was
shared, so it can add the new device like `shares add` does.

- **Trigger** — the approval page (`/auth/device`, server-rendered and
  key-free) links to `/devices/share?device=<key>`; a sign-in notice opens
  the same wizard while any daemon on the account is missing a vault the
  browser holds; the Devices page has a per-device "Share vaults".
- **Which key** — the `device` parameter only selects an entry of
  `GET /api/v0/devices`. A key that never appears there (polled for a device
  code's lifetime, since enrollment lands on the daemon's next poll) is
  refused and never sealed to. Only daemons are offered vaults
  (`zim_wasm::device_share::offerable`): see Delivery.
- **Which vaults** — the hub cannot see members, so the browser opens every
  vault in the account index, one at a time, and reads the roster it
  validated (`backend::held_vaults`). It offers the ones the device is not a
  member of (`device_share::missing`). The sign-in notice skips this when
  there is no other daemon to offer anything to.
- **Sealing** — `WasmFs::share_with` builds the member from the roster
  entry's `kem_key`, checked against the device's own key
  (`device_share::member`), then `Vault::grant` (a no-op when the roster
  already lists that member with that key, so a re-run costs nothing) and
  saves. A conflicting write fast-forwards and retries once.
- **Delivery** — the hub pushes a head the browser writes to the writer's
  own daemons, the new one included, and that daemon adopts the vault from
  the hub (a contact after `zim hub login`). A second browser key would hear
  of a vault only through an invite in its inbox, which the wizard does not
  send; that is why only daemons are offered. Pushes are fire-and-forget: an
  offline daemon hears about a vault the next time it changes.

`zim hub login` writes the hub contact right after the poll that enrolls the
device; the wizard only seals after the user confirms the review step, so in
practice the contact exists before the first push.

Trusted-contact records still exist, but automatic trusted-contact sharing is
not wired — genesis members come from the hub's account roster, not the address
book. Adding a member remains an explicit operation; the deferred
consent model is tracked in the
[roadmap](../../product/roadmap/trusted-contact-auto-share.md).
