# Manifest Format And Validation

This is the specification for manifest format version 2: post-quantum shares,
an encrypted roster, and the validation rules every member applies. It replaces
the format in which the manifest listed shareholders, routing (`via`) and the
vault name in the clear.

Two goals:

1. Nothing stored or sent from now on is decryptable unless ML-KEM is broken.
2. Someone holding only manifest bytes cannot see who the members are or which
   peers and hubs hold the vault.

Identity stays Ed25519 (peer ids, `did:key`, JWTs, manifest signatures).

## Layout

A manifest is one DAG-CBOR block. Its hash is the head link, and the genesis
manifest's hash is the vault id, as before.

### Plaintext

A manifest has two top-level fields: `body` and `roster`.

`body`:

| Field | Meaning |
| --- | --- |
| `version` | Format version. Must be `2`; any other value is rejected on open. |
| `nonce` | 16 random bytes minted at genesis, carried forward unchanged. |
| `height` | Position in the chain, 0 at genesis. |
| `previous` | Link to the previous manifest; default at genesis. |
| `root` | Link to the root directory body. |
| `ops` | Link to this version's encrypted operation log. |
| `pins` | Hashes of every blob this version needs. |
| `metadata` | Directory bodies, packed inline. Already ciphertext. |
| `shares` | List of opaque sealed shares. |

`roster` is the encrypted roster (below).

Links and pins stay plaintext. They are hashes of ciphertext, and a peer that
is not a member (a hub, a mirror) has to follow them to fetch and serve blobs.

The vault name is gone. A name is a local label each peer keeps for itself:
`VaultLog::label` / `set_label`. The daemon stores it in the `vault_labels`
table of its log database and renames with `zim vault rename`; the browser
keeps its labels in its encrypted account index on the hub ([hub.md](hub.md)). A vault that arrives by sync gets the
label `vault-<first 8 hex of the id>` (`zim_core::vault::default_label`) until
the user renames it.

### Shares

`shares` is a list of `SealedShare` values (see `zim-crypto`). Each one is the
root ratchet state plus its `sealed_at` height, sealed with X-Wing to one
member's key agreement key. The HKDF context is the manifest `nonce`, so a
share copied into another vault's manifest does not open.

Shares are unaddressed and all the same size. A member finds its own by trial
decryption: try each share until one opens. The list is sorted by byte value
so its order carries no information. The count is visible.

### Encrypted roster

`roster` is `ChaCha20-Poly1305` ciphertext under
`EntryRatchet::roster_key()` of the root ratchet at this manifest's height
(domain `zim/roster/v1`). The plaintext is DAG-CBOR:

| Field | Meaning |
| --- | --- |
| `members` | `[{ sign_id, kem_pk }]`: each member's Ed25519 identity and X-Wing key, sorted by `sign_id`. |
| `sync` | `[node_id]`: peers that hold the vault without being members (hubs, mirrors). Members push to and pull from them. |
| `ops_clock` | Lamport clock at save time. |
| `author` | Ed25519 identity of the member who wrote this manifest. |
| `signature` | Ed25519 signature by `author`. |

There is no `via`. A hub is just an entry in `sync`. Whether a member is a
daemon or a web key is not recorded; peers push to every member and every
`sync` entry, and a push to a key with no endpoint simply fails.

### Signature

The signature covers `"zim/manifest/v2"` followed by the DAG-CBOR of one
value, `{ body, roster, ops_clock, author }`, where `roster` here is the
plaintext members and sync list. It therefore binds the shares, the links and
the roster contents together. It cannot be checked without the roster key.

## Opening A Manifest

1. Decode and check `version`.
2. Trial-decrypt `shares` with the reader's X-Wing key and the `nonce` as
   context. No share opens: the reader is not a member at this height.
3. Advance the recovered ratchet by `height - sealed_at`. A share with
   `sealed_at > height` is invalid.
4. Derive the roster key, decrypt the roster, check the signature.

Each manifest is self-contained: a member at height `h` can open manifest `h`
without any other manifest.

## Validation Rules

Every member applies the same rules before it accepts a manifest into its
chain. The code is shared (`zim_core::vault::validate`) between the daemon and
the web key. A peer that is not a member cannot validate at all; it stores
what enrolled devices send it and leaves the judgement to members.

### Rule 1: the author was a member

A manifest at height `h > 0` is valid only if:

- it opens for the reader and its signature verifies, and
- `author` is in the `members` of the manifest at `previous`.

Genesis is valid if it opens, its signature verifies, `author` is in its own
`members`, and its hash is the vault id.

A manifest the reader cannot open is never accepted on top of history the
reader holds. This covers junk, a manifest written for other people, and the
case where the reader was removed: a removed member stays on the last head it
could read.

### Rule 2: removal overrides concurrent branches

Two branches fork at manifest `F`. If branch A contains a manifest that removes
member `X` (X is in the previous manifest's `members` and not in its own),
then every manifest on branch B authored by `X` after `F` is rejected, along
with everything built on it. Branch B is cut back to the last manifest before
X's first one.

Without this rule a removed member could fork from a point before their
removal, author new manifests there (rule 1 alone accepts them, because X was a
member at the fork point), and have a later merge replay their operations.

The rule is symmetric: it is applied to both branches before any merge.
Operations are merged only from the surviving prefixes.

If each branch removes the other branch's author, both would be cut. The tie
is broken deterministically: the removal authored by the member with the
smaller `sign_id` stands, and the other branch is cut. Every member computes
the same answer. An earlier draft compared manifest hashes; that lets a member
grind a manifest until its hash wins, so the comparison uses a value neither
side can choose after the fact. The outcome is still arbitrary (it does not
say who was "right"). **This tie-break is a proposal for review.**

### Rule 3: history before joining is trusted by hash

A new member receives a share sealed at its join height. It cannot open any
earlier manifest, so it cannot check rules 1 and 2 for earlier history. It
accepts that history because the head it was given links to it by hash.

Concretely, when a peer first learns a vault, validation walks back from the
head while manifests open, and stops at the first one that does not. That
manifest and everything before it are trusted as the chain the inviter stood
on. A peer that already holds the vault never takes this path: for it, every
manifest above the common ancestor must open and pass rules 1 and 2.

The consequence is that a new member trusts whoever added them for the state
of the vault at that point. That is inherent: the inviter chose what to share.

## Resolving A Head

Given a set of candidate tips (a daemon's log after a pull, or every tip a hub
serves the web key):

1. For each tip, find the longest valid chain ending at or below it under
   rule 1 (and rule 3 on first contact).
2. Apply rule 2 across the resulting branches and cut them.
3. Among the surviving tips take the greatest height, then the greatest link,
   as the head. Tips that did not survive are invalid.

Members merge surviving concurrent branches by replaying operation logs from
the fork point. The merge manifest is written on top of the higher surviving
head, and its roster is a three-way merge against the fork point: a removal on
either side wins (and re-seeds the root lineage), additions from both sides
are kept. A member that finds invalid tips on a hub asks the hub to prune them
(stage 4).

The entry points are `validate::adopt` (first contact, rule 3),
`validate::judge` (one tip against the anchor a member already holds) and
`validate::resolve` (a set of tips). A rejected tip is dropped from the
member's own log with `VaultLog::prune`.

## Membership Changes

- **Add.** Seal the current root state to the new member's verified key
  agreement key, append the share, add the member to `members`.
- **Remove.** Drop the member from `members`, mint a fresh root lineage, and
  re-seal it to every remaining member from the `kem_pk` values in the roster.
  The removed member's old state cannot derive the new keys. Data the member
  already read is not recalled.
- **Publishing** does not change the roster. The hub is never a member; it
  receives a detached share out of band (stage 4).

## Announcements

`HeadAdvanced` is `{ vault_id, head }`. It no longer names a recipient. After
a save a peer pushes to every `sync` entry and every member other than itself.

## What A Manifest Holder Learns

- The chain shape: heights, links, which blobs belong to which version.
- The number of shares, hence roughly the number of members.
- Sizes.

It does not learn member identities, key agreement keys, sync peers, the
author, or the vault name.
