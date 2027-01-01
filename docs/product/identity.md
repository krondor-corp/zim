# Identity And Devices

Zim separates a person's account identity from the keys held by their devices.
Vault authorization ultimately belongs to device keys.

## DID Forms

- `did:key` is self-describing and identifies one concrete key. Native peers
  use this form for direct identity.
- `did:web` names a key roster published by a web host. Zim uses it to represent
  an account whose current devices are managed through a hub.

Sharing to an account DID resolves its current roster and grants access to each
resolved device key. The account name itself is not a decryption key.

## Key Agreement Keys

Every device holds one 32-byte seed. Its Ed25519 identity key is that seed;
its post-quantum key agreement key (X-Wing: X25519 combined with ML-KEM-768)
is derived from the same seed, so nothing extra is stored or escrowed. The
account's web key is one seed shared by every browser and the iOS app.

The key agreement public key cannot be derived from the identity public key,
so it is distributed, always signed by the identity key it belongs to:

- **Hub enrollment** registers it. The hub checks the signature, stores it,
  and publishes it in the account's `did:web` document under `keyAgreement`
  and in the device roster. The hub's own document lists the hub's key.
- **Pairing daemons** (`zim peers add`) pings the peer, takes the key from its
  pong, checks the signature, and stores identity and key together in one
  write. A peer can also be added with the key attached. A stored key always
  has its key agreement key: if the peer is unreachable and no key is
  attached, nothing is added.
- **`did:web` resolution** returns each device's identity key paired with its
  key agreement key and its **reach**: `peer` (dialed directly) or `relay`
  (delivered to the named hub's key). Every listed device must have a key
  agreement key that it signed, and a reach. An account's document has exactly
  one relayed key. A
  document that lists a device without it, or with an entry that does not
  verify, is rejected as a whole; no device of that account is shared with.
  The same goes for an entry no listed device signed, an entry named under a
  DID other than the document's own, a document with no
  devices, and a document carrying fields zim does not define: zim reads only
  documents a zim hub wrote.

### The peer book holds keys

The specification, with its diagrams and numbered rules, is
[architecture/identity/resolution](../architecture/identity/resolution.md).

A daemon's peer book has one record per **key**, not per DID. Each record is
the key's identity and key agreement key (verified together, written together),
plus:

- its **reach**: `Peer` (dial it) or `Relay { peer }` (push to that hub's key);
- its **source**: `Peer` (the peer handed it to us, by pairing or attached to
  `peers add`) or `Resolved { did }` (learned by resolving that `did:web`);
- whether it is trusted, and the name the user gave it.

An account is the set of keys resolved from its `did:web`. Removing an account
removes every one of them. Finding the keys for a DID is tiered:

1. The peer book. No network.
2. Only if nothing is stored for the DID, and only for a `did:web`: resolve it
   through its hub, verify it, and store it.

So an account is resolved once, not on every share, and a daemon recognises a
push from a stored key, or from the hub a stored key is reached through, from
the book alone. Sharing with a stored account works while its hub is down.

An account has exactly one relayed key, and the first resolution pins it. It
never rotates. Dialed keys come and go: `zim hub peers sync` writes your own
account's devices as keys resolved from your account, and adding an account
again re-resolves its keys. If any such resolve returns a relayed key other
than the pinned one, it fails (`ResolveError::WebKeyChanged`), nothing is
stored, and nothing is sealed. The only way past it is to remove the account
and add it again. A key already held as one account's is never taken over by
another account's document.

A bare `did:key` names an identity key and nothing else, so it is not
something a vault can be shared to on its own. A daemon is shared with as a
paired peer; an account is shared with by its `did:web`.

Whoever seals to a key agreement key first verifies that signature against the
identity they meant to share with. The hub passes keys on; it cannot substitute
one for a device key it does not hold.

That signature is Ed25519, so the binding is classical. An adversary able to
forge Ed25519 signatures could substitute a key agreement key, but only as an
active attack at the moment a vault is shared. It does not let anyone decrypt
recorded traffic or stored data later. This is accepted until peer identities
themselves are post-quantum.

## Enrollment And Sharing

Hub enrollment proves that a device belongs to an authenticated account. Vault
sharing is a separate act. Enrolling a new device does not retroactively add it
to existing vaults, because no service without an existing vault secret can
mint the required encrypted grant.

Account sharing is therefore a snapshot of the device roster at share time.
An existing member must explicitly grant a newly enrolled device access.

The hub's web app offers that grant at enrollment: after the user approves a
device, it lists the vaults the browser holds that the device is not a member
of and adds it to the ones the user confirms, sealing in the browser. It adds
only keys in the account's device roster, sealed to the key agreement key the
device signed, so it trusts the hub's roster to name the account's devices, as
genesis sealing already does. Vaults the browser does not hold
(`zim vault create --private`, or a daemon never paired with the hub) still
need an explicit share from a device that has them. Nothing is granted
without the confirmation.

Removing a device from a hub prevents future hub authentication and removes it
from future DID resolution. It does not remove the key from existing vault
histories or erase data already received.

## Browser Key Custody

The browser generates and unlocks its key client-side. The hub stores a copy
encrypted under a passphrase-derived key so the browser identity can be
recovered in another session.

Passive theft of the hub database does not immediately reveal the browser key,
but permits offline passphrase guessing. A live malicious hub is more powerful:
it controls the application delivered to the browser and could capture a
passphrase or unlocked key. Browser users therefore trust the code served by
their hub.

The unlocked browser seed is retained in tab-scoped session storage for the
active session; it is not confined exclusively to WASM memory.

## Hub And Google Identity

Google authentication establishes the account session used by the hosted
service. Hub administrators decide which accounts may use that service.

An account is bound to the sign-in method that created it, and to that
provider's stable account id (Google's `sub`). Accounts are never linked: the
same email arriving through a different sign-in method, or through a different
Google account, is refused rather than merged into the existing account.
Neither Google nor the hub account session replaces vault signatures or sealed
device grants.

A `did:web` identity trusts its named hub to publish the correct key roster.
The roster is intentionally minimal and does not claim the complete semantics
of W3C DID Core.

## Mobile Sign-In Handoff

The iOS app is a hosted device like the browser: the same account session, the
same escrowed browser key, the same passphrase unlock. It has no device key of
its own. Google refuses sign-in inside embedded webviews, so the app runs the
sign-in in the system web-auth sheet and hands the result back:

1. The app keeps a random verifier and sends its SHA-256 (`mobile_challenge`)
   when it starts the provider's sign-in in the sheet.
2. After the normal handshake the hub issues a one-time token (random, stored
   only as a hash, valid about 60 seconds) and redirects the sheet to
   `zim-auth://callback?token=…`. No cookie is set in the system browser.
3. The app's webview loads `/auth/mobile/complete?token=…&verifier=…`. The hub
   deletes the token, checks the verifier against the challenge, and only then
   sets the ordinary session cookie in the webview and lands on the SPA, which
   continues to the passphrase unlock.

Another app can claim the `zim-auth` scheme and read the token. It cannot
redeem it without the verifier, which never leaves the app, and a wrong attempt
still burns the token. Failures hand `zim-auth://callback?error=failed` back so
the sheet closes and the app returns to the sign-in page.

## Bootstrap Token

A web app on another origin cannot send the hub's `SameSite=Lax` session
cookie, and until it holds a web key it cannot sign a web-key JWT. The hub
can issue it a bootstrap token instead: an HS256 JWT signed with the session
secret, with claims `{sub: user_id, email, aud: host_name, scope: "bootstrap",
iat, exp}`, valid for ten minutes, sent as `Authorization: Bearer`. The hub
tells it apart from a web-key JWT by its header: `HS256` and no `kid` (a
web-key JWT is EdDSA and always has one).

A bootstrap token sets up a key and does nothing more. It is accepted only by
`GET /api/v0/me`, escrow list/get/put, and the enroll challenge and
self-enroll — what it takes to create or recover a web key and enroll it.
Every other authenticated route, admin routes included, answers it with `401`
as if no credential were sent. It is minted in code (`mint_bootstrap`); no
sign-in flow issues one yet.
