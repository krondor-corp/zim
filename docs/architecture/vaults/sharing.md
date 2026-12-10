# Vault Sharing

Sharing combines decryption authority with routing information. The manifest
maps recipient public keys to shares.

## Shares

A share contains:

- the recipient identity,
- the vault secret sealed to that recipient, and
- an optional always-on host through which the recipient is reached.

For a direct share, the recipient is dialed directly. For a hosted share, such
as a browser key, synchronization dials the hub while the secret remains sealed
to the browser. The hub therefore stores ciphertext without becoming a
shareholder.

There is no `dialable` flag and no separate `Relay` manifest object.

## Authority

The manifest has no permanent owner-only ACL. A later manifest is valid when
its signer appeared in the preceding manifest's shares. Every current
shareholder is therefore structurally able to author the next state, including
changing the share set.

Removing a share rotates the vault secret on the next save and excludes that
recipient from future versions. It cannot revoke plaintext or historical
secrets the recipient already obtained.

## Genesis Shares

A new vault can be sealed to several recipients in its genesis manifest
(`Vault::init_with_shares`), each with its own reach. That keeps the vault a
single height-0 head instead of a genesis plus an immediate share save, which a
hub would have to verify as a chain advance.

Both create paths seal to the whole account roster:

- **Browser** — resolves the user's `did:web` document to every enrolled key;
  the browser owner share is reached via the hub.
- **Daemon** — when `hub-session.json` exists, reads the hub's device roster
  (`GET /api/v0/devices`, the same call `zim hub peers sync` makes). Each
  device carries its reach: dialed keys are direct shares; a relayed key is
  reached via the hub key the roster names. A
  roster lookup failure fails the create rather than silently sealing to the
  owner only. An unpaired daemon, or `zim vault create --private`, seals to the
  daemon alone.

The daemon announces the genesis head to each device it sealed in, so browser
keys see the vault through the hub without a separate share step.

## DID Expansion

The daemon resolves a supplied DID outside the peer protocol. A `did:web`
identity can expand to several verification methods, producing one concrete
share per recipient key. The peer layer handles only concrete keys, sealed
shares, and reach targets.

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
| Daemon (`did:key`) | Its `PeerEntry`, `source` `KeySource::Peer`. `zim peers add` (from `--kem-key`, else from the peer's pong to a `Ping`, via `SyncCoordinator::fetch_kem_key`) verifies the key and writes the whole record in one `PeerStore::upsert`. A stored key without a KEM key does not exist. |
| Your own devices | `zim hub peers sync` reads the roster (`GET /api/v0/devices`: the account DID and each device with its `reach`), verifies each device's KEM key against its identity, and writes them through `write_account` as `Resolved { your account }`. A device that fails verification is listed as rejected in the output. |
| The hub itself (publishing only; the hub is never a vault member) | `keyAgreement` in `/.well-known/did.json`. |

The hub stores the signed key in `user_peers.kem_key` as a BLOB of its raw
bytes, read through `DbSigned<KemPublicKey>`; a daemon stores each key in
its `peers` table (`sign_id`, `kem_pk`, `reach`, `source`, `trusted`, `label`),
every column read through a typed wrapper (`DbPublicKey`, `DbKemPublicKey`,
`DbKeyReach`, `DbKeySource`). A stored value that
does not decode fails the read of that row. It is never treated as a missing
key. Both enrollment paths
(`POST /api/v0/devices/self` and the signed `device-code/poll`) reject a key
not signed by the enrolling device. A daemon reports its own signed key at
`GET /_status/identity`.

The manifest does not use these keys yet: shares are still sealed with the
classical construction until the manifest format changes.

## Acceptance Policies

Inbound announcements pass through `AcceptPolicy` before a pull begins:

- A daemon accepts an update for an existing vault, or a new vault from a key
  in its peer book or the hub a stored key is reached through
  (`PeerStore::knows`). It reads the store only; nothing is resolved per
  inbound push.
- A hub requires both the sender and hosted recipient to be enrolled devices,
  or that the sender belongs to a user who published the vault.
- Blob connections are gated separately by the same policy boundary.

HTTP read authorization at the hub checks whether one of the authenticated
user's registered keys is a shareholder in the current manifest.

## Publishing Through the Hub

A shareholder can publish a vault through the hub's public gateway
(`/gw/<vault_id>/…`). Publishing seals the current root ratchet state to the
hub's key as a *detached* share (`Vault::detached_share`) and hands it to the
hub, which stores it in its own database. It never enters the manifest:

- The hub reads every later version: it steps the sealed state forward to
  the head's height (`Vault::open_with_share`).
- The hub is not a shareholder, so no version it signs would be accepted.
  Publishing confers read access only.
- Revoking any share re-seeds the root lineage, so the grant stops opening
  new versions. The vault reads as unpublished until someone publishes
  again. Versions the hub already read stay readable to it, as with any
  revoked holder.
- A grant counts only while its user owns a shareholder key on the head.

The hub holds a published vault even when no hosted key is a recipient: it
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
not wired — genesis shares come from the hub's account roster, not the address
book. Adding a recipient remains an explicit operation; the deferred
consent model is tracked in the
[roadmap](../../product/roadmap/trusted-contact-auto-share.md).
