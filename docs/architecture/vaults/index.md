# Vault Architecture

A vault is an immutable manifest history plus encrypted filesystem content.
Opening one combines the current manifest, the local member key, a
decrypted working tree, blob storage, and a history index.

## Boundaries

- `zim-core` defines `Vault<B, L>` over the `BlobStore` and `VaultLog` traits,
  along with manifests, filesystem entries, shares, rosters, pins, operations,
  and the validation rules every member applies (`vault::validate`).
- `zim-peer` supplies native blob and log implementations, iroh transport, and
  synchronization coordination.
- `zim` supplies daemon orchestration, DID resolution, HTTP operations, and
  optional long-lived FUSE writers.
- `zim-hub` mirrors manifests and ciphertext without opening vaults. It cannot
  read a manifest's roster, so it cannot tell who the members are or check an
  author. The exception is a vault a member publishes through the hub's
  gateway (see [Sharing](sharing.md#publishing-through-the-hub)).

`zim-peer::Vault<L>` is only an alias for
`zim_core::vault::Vault<BlobsProvider, L>`; there is one vault abstraction.

## Lifecycle

1. Load the canonical manifest link from `VaultLog`. (A web key has no log of
   its own: it resolves the head among the hub's tips, see [hub.md](hub.md).)
2. Open the manifest: trial-decrypt the shares with the local key, decrypt the
   roster, and check the signature.
3. Decrypt the filesystem into a mutable working tree.
4. Apply filesystem operations in memory.
5. Save encrypted content and a newly signed manifest.
6. Append its link to `VaultLog` and announce the new head to every roster
   member and sync peer.

Ordinary HTTP operations reopen the canonical head per request. A FUSE mount
retains an `Arc<RwLock<Vault<...>>>` so mounted writes share one writer.
Mounted writes apply step 4 in memory immediately (reads through the mount
see them) and run steps 5–6 once the mount has been quiet for ~500 ms (capped
at 5 s), so an editor's multi-syscall atomic save — probe file, backup rename,
empty create, write, unlink — becomes one version rather than a burst of
announced intermediate states. The mount manager commits staged work before
it reloads the handle to a remote head or unmounts (`mount stop`, `mount
remove`, daemon shutdown) — otherwise the debounce timer would commit later on
an orphaned handle and fork the head — and an HTTP write routed
through a mounted handle sweeps it into its own save.

## Reading Order

| Document | Purpose |
|---|---|
| [Data Model](data-model.md) | Vault identity, manifests, working trees, and save lifecycle |
| [Storage](storage.md) | Blob abstraction, encrypted content, metadata packs, and pins |
| [Manifest Format And Validation](manifest.md) | Manifest v2 layout, sealed shares, the encrypted roster, and the validation rules |
| [History](history.md) | Manifest chains, heads, forks, operations, and conflict handling |
| [Sharing](sharing.md) | Members, sync peers, revocation, and acceptance policies |
| [The Hub As A Blind Relay](hub.md) | What a hub stores and serves, head resolution by the web key, prune, the account index and inbox, publishing |
| [Synchronization](synchronization.md) | Announcements, pulls, chain verification, and reconciliation |
