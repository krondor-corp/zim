# Identity Architecture

How a DID becomes the keys a vault is sealed to and delivered to. What an
identity means to a user, and what the hub is trusted for, is in
[product/identity](../../product/identity.md).

## Boundaries

- `zim-crypto` defines the keys: the Ed25519 identity key, the X-Wing key
  agreement key, and `Signed<KemPublicKey>`, which binds the second to the
  first.
- `zim-did` defines `Did`, `WebDid`, the DID document and its validation, and
  resolution of a `did:web` to the keys it lists.
- `zim-peer` owns the peer book: the stored keys, the lookup that reads them,
  and the one write path for an account.
- `zim` and `zim-hub` call those from pairing, sharing, hub sync, and the
  accept policy. The hub also serves the documents.

## Topics

| Document | Scope |
|---|---|
| [Resolution](resolution.md) | The per-key peer record, lookup, writing an account, hub sync, delivery by reach, and the rules they keep |
