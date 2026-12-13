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
  (`GET /api/v0/devices`, the same call `zim hub peers sync` makes). Daemon
  devices are direct shares; `web` devices are reached via the hub's key. A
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

## Acceptance Policies

Inbound announcements pass through `AcceptPolicy` before a pull begins:

- A daemon accepts an update for an existing vault, or a new vault from a known
  contact.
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

## Sharing With a Newly Enrolled Device (Browser)

Genesis seals to the roster at create time, so a device enrolled later holds
none of the account's existing vaults. The hub's web app mints those shares
itself: the browser's web key is a shareholder of every vault sealed to the
roster, so it can seal the root state to the new key like `shares add` does.

- **Trigger** — the approval page (`/auth/device`, server-rendered and
  key-free) links to `/devices/share?device=<key>`; a sign-in notice opens
  the same wizard while any rostered device is missing a vault the browser
  holds; the Devices page has a per-device "Share vaults".
- **Which key** — the `device` parameter only selects an entry of
  `GET /api/v0/devices`. A key that never appears in the roster (polled for a
  device code's lifetime, since enrollment lands on the daemon's next poll)
  is refused and never sealed to.
- **Which vaults** — `GET /api/v0/vaults` lists, per vault, the account's own
  keys among the head's shareholders (`VaultItem.devices`, never another
  account's keys). The app offers the vaults that list the web key and not
  the device (`zim_wasm::device_share`). This is a hint: sealing re-checks
  the manifest the browser verified.
- **Sealing** — one vault at a time, `WasmFs::share_with` opens the vault,
  calls `Vault::grant` (a no-op when the key already holds a share, so a
  re-run costs nothing), and saves. A `web` device is reached via the hub's
  key, a `daemon` directly. A `409` fast-forwards and retries once.
- **Delivery** — the hub's head write announces to every shareholder, the new
  device included, and its daemon bootstraps the vault from the hub (the hub
  is a contact after `zim hub login`). Announces are fire-and-forget: an
  offline device hears about a vault the next time it changes.

`zim hub login` writes the hub contact right after the poll that enrolls the
device; the wizard only seals after the user confirms the review step, so in
practice the contact exists before the first announce.

Trusted-contact records still exist, but automatic trusted-contact sharing is
not wired — genesis shares come from the hub's account roster, not the address
book. Adding a recipient remains an explicit operation; the deferred
consent model is tracked in the
[roadmap](../../product/roadmap/trusted-contact-auto-share.md).
