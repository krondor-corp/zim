# Vault Data Model

This page documents durable relationships and invariants. Exact Rust fields,
serde compatibility, and constructor signatures remain in source-level
Rustdoc.

## Identity

`VaultId` is the BLAKE3 hash of the genesis manifest blob. It is derived rather
than declared: manifests contain no vault ID field. Genesis includes a random
nonce so vaults created from identical content still have distinct IDs.

A claimed chain belongs to a vault only when walking its `previous` links to
genesis yields the claimed hash.

## Manifest

A manifest is a DAG-CBOR-encoded, content-addressed record with a plaintext
body and an encrypted roster. The full layout is in
[Manifest Format And Validation](manifest.md).

Conceptually, it binds:

- a format version and the vault's genesis nonce,
- a height and link to the previous manifest,
- one sealed share per member (unaddressed),
- the encrypted root directory and inline directory metadata,
- pinned external blob hashes,
- an encrypted operations-log link,
- and, inside the encrypted roster: the members, the sync peers, the Lamport
  clock, the author and the signature.

The signature covers the body and the roster contents. Genesis must be signed
by one of its members. Later manifests must be signed by a member of the
preceding manifest. Only a member can check either.

The manifest carries no vault name; names are local labels (see
[Sharing](sharing.md#vault-names)).

## Working Tree

`Vault<B, L>` combines a manifest and its link, the local private key, a
decrypted `Fs<B>` working tree, and a `VaultLog` implementation.

The filesystem is a directory tree. Each directory maps a child name to either:

- a file entry containing a ciphertext link, per-file secret, and optional
  MIME, linked-data, and plaintext-hash metadata; or
- a directory entry containing an encrypted directory-body link and
  per-directory secret.

The working tree accumulates path operations in memory. It is not independently
versioned; a save commits the filesystem and operations into a new manifest.

## Save Lifecycle

Saving a vault:

1. Advances the root ratchet one step, or mints a fresh root lineage when a
   member was removed.
2. Saves changed directory bodies and file references.
3. Carries the sealed shares forward, sealing one for each member added; after
   a removal, re-seals the new lineage to every remaining member.
4. Stores pending operations under the new root state.
5. Updates the root, inline metadata, pins, operation clock, previous link, and
   height.
6. Signs and stores the manifest.
7. Appends its link to the vault log.

Existing file ciphertext is not re-encrypted merely because the vault is
saved. Rewritten directory ancestors receive fresh secrets; the root uses the
new root state.

## Source Of Truth

The current definitions live under `crates/zim-core/src/vault/` and
`crates/zim-core/src/fs/`. When a private field or serialized shape matters,
read those definitions rather than extending this page with a copied struct.
