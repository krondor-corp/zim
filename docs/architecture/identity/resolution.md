# DID Resolution

This page is the specification for how Zim turns a DID into keys: what is
stored, when the network is asked, and what is refused. The rules in
[Invariants](#invariants) are numbered so code and reviews can cite them.

## The Peer Record

The peer book holds one record per **key**, not per DID.

| Field | Type | Meaning |
|---|---|---|
| `sign_id` | `PublicKey` | The key's Ed25519 identity. The record's key. |
| `kem_pk` | `KemPublicKey` | Its X-Wing public key: what a share is sealed to. |
| `reach` | `Peer` \| `Relay { peer }` | Where a push for it is delivered. |
| `source` | `Peer` \| `Resolved { did: WebDid }` | How this book came to hold it. |
| `trusted` | `bool` | Whether the user trusts it (their own devices, or by choice). |
| `label` | `String` | The user's name for it. |

`sign_id` and `kem_pk` arrive as a `Signed<KemPublicKey>`. The signature is
verified against `sign_id` before the record is written, and the two are
written in the same write. A record without a verified `kem_pk` does not
exist.

**Reach** says how to deliver:

- `Peer`: dial the key directly.
- `Relay { peer }`: the key has no endpoint of its own. Push to `peer`, the
  hub that holds vaults for it.

**Source** says where the record came from:

- `Peer`: the peer handed it to us, by pairing (its pong) or with its signed
  key attached to the pairing.
- `Resolved { did }`: learned by resolving that `did:web`.

Reach is published: every verification method in a DID document carries its
reach, typed and required. Source is local only. It never leaves the book and
no document states it.

An **account** is not a record. It is the set of records whose source is
`Resolved { did }` for one `did:web`.

## Lookup

`keys_for` answers "which keys does this DID name?" for sharing. The store is
read first; the network is asked only for a `did:web` the book holds nothing
for.

```mermaid
flowchart TD
    start([keys_for did]) --> method{DID method}
    method -->|did:key| paired{key in store?}
    paired -->|yes| one[return its record]
    paired -->|no| notpaired[NotPaired]
    method -->|did:web| stored{any record resolved from this DID?}
    stored -->|yes| hit[return those records]
    stored -->|no| fetch[fetch the document over HTTPS]
    fetch --> valid{document valid?}
    valid -->|no| invalid[InvalidDocument]
    valid -->|yes| write[write_account]
    write -->|refused| refused[error, nothing stored]
    write -->|written| fresh[return the written records]
```

A `did:key` is never looked up anywhere but the store. A `did:web` that is in
the store is never fetched again by a lookup.

## Writing An Account

`write_account` is the only path that stores keys resolved from a `did:web`.
First resolution, an explicit re-add, and hub sync all go through it. Every
check runs before the first write.

```mermaid
flowchart TD
    start([write_account did, resolved keys]) --> pinned{relayed key stored for this DID?}
    pinned -->|yes| same{resolved relayed key equals it?}
    same -->|no| changed[WebKeyChanged]
    same -->|yes| held
    pinned -->|no| held{any resolved key already in the book under another source?}
    held -->|resolved from another account| refuse[refuse]
    held -->|paired directly| refuse
    held -->|no| tx[one transaction]
    tx --> drop[remove stored keys the account no longer lists]
    drop --> upsert[upsert every resolved key as Resolved from this DID]
    upsert --> done([written])
```

A refusal leaves the book exactly as it was. The way past `WebKeyChanged` is
to remove the account and add it again.

## Hub Sync

`zim hub peers sync` writes the session's own account from the hub's device
roster. The hub passes keys on; it does not get to vouch for them.

```mermaid
flowchart TD
    start([zim hub peers sync]) --> roster[read the device roster]
    roster --> own{roster account equals the session's account?}
    own -->|no| stop[error, nothing written]
    own -->|yes| each[for each device other than this one]
    each --> signed{KEM key signed by the device?}
    signed -->|no| rejected[list as rejected, leave out]
    signed -->|yes| keep[keep, with the roster's reach]
    rejected --> more{more devices?}
    keep --> more
    more -->|yes| each
    more -->|no| write[write_account, trusted]
    write -->|refused| failed[error, nothing written]
    write -->|written| report([report added, removed, rejected])
```

## Delivery By Reach

A share is sealed to every key the lookup returned. Reach decides only how
each key hears about it.

```mermaid
flowchart TD
    start([share to keys]) --> seal[seal the vault secret to every kem_pk]
    seal --> reach{reach of each key}
    reach -->|Peer| dial[dial the key and push]
    reach -->|Relay peer| sync[add peer to the vault's sync list]
    sync --> invite[leave an invite in the key's inbox at that hub]
```

The hub in a `Relay` reach receives ciphertext and is listed for sync. It is
not sealed to.

## Invariants

1. A `did:key` share target is a paired peer. Its KEM key comes only from
   pairing or ping, never from a hub.
2. A `did:web` account is resolved at most once, then it is store-only. The
   accept policy, unshare, ping, vault sync and vault create all read the
   store.
3. A DID document is valid by construction: a document that parses lists at
   least one key, and every key has a reach and a key agreement key it signed.
4. An account document lists exactly one relayed key. This is enforced on
   every path that builds or reads one.
5. A relayed key's `peer` is the hub that served the document.
6. Documents are fetched over HTTPS only.
7. An account's relayed key is pinned on first resolve and never rotates. A
   change stores nothing and seals nothing.
8. A key held by another account, or paired directly, is never taken over by
   a resolve.
9. Writing an account is all-or-nothing.
10. Hub sync writes only the session's own account.
11. The hub is never a share target.
12. Removing an account drops every key resolved from it. Unshare removes
    every one of its keys.
