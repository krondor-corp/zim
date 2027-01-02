# The Hub

This is the specification for how a hub holds vaults once manifests hide their
membership (see [Manifest Format And Validation](manifest.md)). It covers what
the hub stores and serves, how a web key picks a head out of what the hub
serves, how a web key learns which vaults it has, and how publishing works.

The starting point: a hub cannot open a roster. It cannot tell who a vault's
members are, who wrote a manifest, or whether a manifest is valid. Everything
below follows from not pretending otherwise.

## What The Hub Is

- The hub runs the same `Peer` as a daemon, on the path for a peer that is not a member: it walks
  the plaintext `previous` links of what it is pushed, appends every manifest
  to its log and pins the blobs.
- The hub is never a roster member. Members list it in the roster's `sync`
  list so daemons push to it; the hub does not see that list.
- The hub keeps no per-vault member list and no per-vault forward list.

## Accepting Pushes

A push (`HeadAdvanced`) is accepted when the sender is an enrolled device. The
hub does not ask whether the sender is a member; it cannot.

One service-level carve-out stays: the hub also accepts pushes for a published
vault from the devices of the account that published it (`published_by`), and
pulls such a vault from that account's daemons. That is a policy of the
gateway service. It does not make the hub a member or a validator.

## The Log Keeps Every Head

The hub path used to drop any chain that was not higher than its own head.
It now appends every chain it is pushed, so the hub's log can hold several
competing branches of one vault.

A **tip** is a log entry that no other log entry names as `previous`.
`VaultLog::tips(id, hidden)` returns them; entries in `hidden` are treated as
absent, so hiding a junk tip uncovers the entry below it.

Two things come out of a hub's log:

- The peer wire: `HeadReply` carries `tips: Vec<Head>` instead of one head. A
  member that pulls from any peer judges each tip it does not hold
  (`validate::judge`), in descending order. A daemon answers with its own
  log's tips, normally one.
- `GET /api/v0/vaults/:id/heads`: the tips, for the web key.

`GET /api/v0/vaults/:id/head` and `GET /api/v0/vaults/:id/log` are removed.
"The hub's head" is not a meaningful value: the greatest tip may be junk. The
same goes for "the entry at height N": it may be a removed member's fork. A
web key lists history by walking `previous` links down from the head it
validated.

### Known gap: merged branches stay tips

A merge manifest has one `previous`. The branch that was merged in keeps a tip
that no entry points at, so tips accumulate at the hub with every merge. They
are valid, lower than the head, and harmless: members judge them and move on.
A manifest that named both parents would let a hub retire the merged tip.
**Proposed follow-up, not in this stage.**

## Read Access

Any signed-in account on the hub can fetch a blob by hash, and the tips of a
vault by id. The hub cannot restrict reads to members, because it does
not know them. What it serves is ciphertext and the plaintext half of
manifests (chain shape, pins, number of shares).

**Flag for review:** this is weaker than before, when the hub checked the
caller against the manifest's shareholder list. A vault id or blob hash is now
a capability for ciphertext among the hub's accounts. Ids are 256-bit hashes
and are not listed anywhere by the hub.

## Head Writes From A Web Key

`POST /api/v0/vaults/:id/head` takes the hash of a manifest already uploaded.
The hub checks the plaintext chain only: a genesis must hash to the vault id;
anything else must name a `previous` that the log holds one height below. It
appends the manifest and pins what it pins.

Propagation without a forward list:

- The hub announces the new head to the **writer's own daemons** (it knows the
  writer's account, not the vault's members).
- A member daemon that fast-forwards, or adopts a vault for the first time,
  re-announces the head to its roster peers other than the one it pulled from
  (**gossip on fast-forward**). A peer that already holds the head does
  nothing, so this terminates.
- Everyone else learns from their reconcile sweep, which pulls from the hub
  because the hub is in the roster's `sync` list.

## How A Web Key Opens A Vault

The web key runs the same code as the daemon for every decision:
`zim_core::vault::validate` and `zim_core::vault::resolved`. The flow around
them is `zim_api::hub::web_key::WebKey`, written once over a `Transport`. The
browser SDK supplies `fetch` with a JWT minted per call; the e2e harness
supplies a native bearer transport. The browser SDK holds one web key per
hub, keyed by the hub's origin (`scheme://host[:port]`): every call names its
hub, the JWT is signed by that hub's key with that hub as `aud`, and a hub with
no key loaded is locked, so the call errors instead of signing with another
hub's key. The stores under it (`HubBlobStore`,
`HubVaultLog`, `HubAccountStore`) are the hub's routes and nothing else.

`HubVaultLog` has tips and no head: `VaultLog::head` on it is an error, so no
code path can open the greatest tip unvalidated.

1. Fetch the tips.
2. If the account index (below) holds a trust anchor for the vault: run
   `validate::resolve(anchor, tips)`.
3. If not (first contact): `validate::adopt` the tips in descending order
   until one adopts, then `resolve` the rest against it. This is rule 3: a
   reader with no history trusts a head that opens for it and chains to the
   vault id. Rule 2 still applies across the tips, so a removed member's fork
   loses to the branch that removed them no matter which is tried first.
4. Open the vault at the resolved head.
5. If a valid tip authored by this key is not an ancestor of the head, it is
   an orphaned write (the web key and a daemon wrote at the same time). Merge
   it onto the head with the same operation-log merge the daemon uses
   (`zim_core::vault::chain::merge`), save, and prune the orphaned tip.
6. Submit a prune for every tip `resolve` found invalid. The prune names the
   whole invalid part of the branch, from the tip down to the last manifest
   that is still valid; pruning only the tip would uncover the invalid
   manifest under it as the next tip.
7. Store the resolved head as the new trust anchor.

A tip that could not be judged because a blob was missing is neither used nor
pruned.

An open handle follows the hub by re-reading the tips. When they are exactly
the head it is at, nothing happened. Otherwise it runs the steps above again
with its current head as the anchor (`WebKey::refresh`).

## Prune

`POST /api/v0/vaults/:id/prune` with `{ "links": [...] }` (at most 1024).

**A prune is global.** The hub removes the named entries from the vault's log,
for everyone: they are no longer tips, for any account's web key, for the
gateway, or for a daemon that pulls. The web key sends one for the tips it
could not validate: junk, and branches it cannot traverse.

The hub removes log entries only. It does not delete blobs. A pruned branch
may share blobs with a valid one, and the web key's trust anchor may sit on an
entry someone else pruned; with the blobs kept, both still resolve.

The hub keeps no record of what it pruned. A daemon that still holds a pruned
branch announces it again on its next reconcile sweep, and the hub takes it
back like any other push. That is what heals a wrongly pruned head (below); it
also means a removed member's daemon can keep putting its fork back, and each
web key that opens the vault prunes it again. Remembering prunes would stop
that and would also stop the healing, so the hub does neither.

**Follow-up, out of scope for this stack:** reclaiming the storage of pruned
branches. That belongs with a per-account storage quota, which decides whose
blobs they are.

### Accepted risk: an account can prune a valid head

The hub cannot check a prune, and any signed-in account that knows a vault id
can send one. So an account can prune the valid head.

- It heals itself. A member daemon announces its head to the hub on every
  reconcile sweep; the hub no longer holds the entry, pulls the chain and has
  the head back.
- A reader that has opened the vault before is not moved by it. Its anchor is
  the head it validated; with that head pruned, the remaining tips are judged
  against the anchor and lose. It sees a stale vault until the head returns,
  not a wrong one. The gateway's anchor works the same way.
- A web key with no anchor (first contact) that arrives while the valid head
  is pruned can adopt a removed member's fork if that is all the hub holds.
  Rule 2 corrects it at the next open after the head returns.
- Until the head returns, a web key cannot write: the hub takes a new head
  only on top of an entry it holds. If every entry was pruned the web key
  cannot open the vault at all (the hub answers that it holds nothing).
- A vault whose members are all web keys has no daemon to push the head back,
  so for such a vault a prune of the valid head is not undone. A web key
  could restore it by posting its anchor's chain again from genesis. **Not
  built; open item.**

We expect prunes to be rare.

**For review:** one case is not rare. A member that was removed and still
opens the vault with its web key cannot traverse the branch that removed it,
so its client prunes that branch every time it opens the vault. No malice is
needed. The daemons put it back at their next sweep. The web key could stop
pruning branches it merely cannot read and prune only what is malformed; that
is a change to the decision above, so it is not made here.

Daemons do not prune at the hub. They judge a junk tip when they pull it and
drop it.

## Finding Vaults: The Account Index And The Inbox

The hub serves no vault list. A web key learns its vaults from two things the
hub stores for the account without being able to read them.

### Account index

One encrypted blob per account: `GET /api/v0/index`, `PUT /api/v0/index`.

- Plaintext is DAG-CBOR: `{ vaults: { <vault id>: { label, anchor } } }`.
  `label` is the web key's name for the vault. `anchor` is the last head the
  web key validated (`{ link, height }`), absent until first contact.
- Encrypted with ChaCha20-Poly1305 under
  `HKDF-SHA256(web key seed, "zim/account-index/v1")`.
- The hub stores `(version, blob)`. A `PUT` names the version it replaces and
  fails with 409 if the stored one differs; the client reloads, reapplies its
  change and retries.

The hub sees the blob's size and when it changes.

### Inbox

A member that adds a web key to a vault drops an invite in the web key
account's inbox: `POST /api/v0/inbox/:pubkey`, where `:pubkey` is the web key.

- The invite is `{ vault_id, label }`, sealed with X-Wing to the web key's key
  agreement key (`SealedBox`, HKDF label `zim/sealed-box/v1`, context
  `zim/invite/v1`). `label` is the sender's name for the vault, offered as a
  starting label.
- The hub accepts an invite from any enrolled device, for a recipient that is
  an enrolled web key. It stores the ciphertext and a timestamp, not the
  sender. Invites are capped in size (4 KiB) and count (256 per account).
- The web key reads `GET /api/v0/inbox`, opens what it can, adds unknown vault
  ids to its index, and deletes the invites (`DELETE /api/v0/inbox/:id`).

An invite is a hint, not a grant. It carries no key material for the vault.
The web key still has to `adopt` a head that opens with its own share, so a
forged invite can at most make it list a vault id and find nothing it can
open.

An entry that does not open stays in the index. The web key cannot tell a
forged invite from a real one that arrived before the version that adds it
reached the hub, and dropping the second kind would lose the vault for good
(the invite is already deleted). **For review:** any enrolled device that
knows a web key's public key can therefore add dead entries to that account's
vault list. The client has no way to remove an entry yet.

Who sends invites: the daemon, when `zim vault create` seals to an account
roster that has a web key, and when `zim vault shares add` adds a member whose
DID resolves through this daemon's own hub. A web key that creates a vault
writes its index directly.

**Limits, for review:**

- The hub sees that an enrolled device posted to an account's inbox, and when.
  It does not see which vault. It can still correlate accounts by which vault
  ids they fetch.
- Sharing to a web key on a different hub is not supported: the sender is not
  enrolled there, so neither its invite nor its pushes are accepted.

## Publishing

Publishing is out of band of the sync protocol. The hub is never a roster
member.

- A member seals a detached share (`Vault::detached_share`) with X-Wing to the
  hub's key agreement key and hands it over (`PUT /api/v0/vaults/:id/mirror`).
  It is stored in `vault_mirrors.share` and never appears in a manifest.
- The hub uses the share only to serve the gateway (`/gw/<vault id>/…`).

### Resolving the head to serve

The gateway applies the same validation rules as the web key, with the
detached share in place of a member's key (`validate::Reader`):

1. Take the vault's tips, the same set every reader is served.
2. First use: `adopt` the highest tip that opens with the share. Afterwards:
   `resolve` the tips against the anchor stored with the grant
   (`vault_mirrors.anchor`), and store the new head as the anchor.
3. Check that one of the publishing account's enrolled keys is a member in the
   resolved head's decrypted roster. If not, the vault reads as unpublished.

### Fail closed on a tip it cannot validate

The gateway sorts the tips it cannot use into two kinds:

- **Foreign.** The tip does not decode as a manifest, does not chain to the
  vault, or forks from history the share never opened
  (`Rejection::Undecodable`, `Unchained`, `ForkUnreadable`). It was not built
  on anything the grant reads. The gateway ignores it.
- **Everything else** (`Unreadable`, `AuthorNotMember`): the tip sits on
  history the grant reads and does not validate. The vault reads as
  unpublished (404).

A tip whose blobs the hub does not hold is neither used nor counted.

A removal re-seeds the root lineage, so the head after a removal does not open
with the old share. The hub cannot tell that head from junk. If it ignored
unreadable tips, a removed member, who can still extend the old lineage with
manifests the old share opens, would control what the published link serves.
So an unreadable tip closes the gateway.

- After a removal the publisher republishes, which seals a fresh share. This
  is the behaviour before this change too.
- A tip that extends readable history with a manifest the share does not open
  also closes the gateway, whoever pushed it. Any member's web key prunes it
  the next time it opens the vault, and the link works again. **This is a
  denial-of-service lever** for any enrolled device that knows the vault id
  and can fetch its head. The alternative is the hijack above.
- Only a web key prunes. A vault whose members are all daemons has no one to
  clear such a tip. **Open item.**

## What The Hub Learns

- Which enrolled device pushed which vault id, and when.
- Which account fetched or wrote which vault id.
- Chain shape, pins, sizes, and the number of shares per manifest.
- That a device posted an invite to an account, and when.
- For a published vault: everything, by design.

It does not learn member identities, key agreement keys, sync peers, authors,
or vault names.
