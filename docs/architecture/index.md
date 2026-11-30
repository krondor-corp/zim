# Architecture

How Zim's implementation is divided and how its subsystems compose. Product
meaning and guarantees live in [`product/`](../product/index.md); reusable
engineering rules live in [`patterns/`](../patterns/index.md).

## Layers

Dependencies point inward:

```text
zim-hub/web -> zim-web, zim-hub/wasm
zim-web     -> zim-api, zim-core, zim-crypto
zim-hub/wasm -> zim-api, zim-core, zim-crypto, zim-did

zim-hub -> zim-peer, zim-api, zim-core, zim-crypto, zim-did
zim     -> zim-peer, zim-api, zim-core, zim-crypto, zim-did

zim-peer -> zim-core, zim-crypto, zim-did
zim-core -> zim-crypto, zim-did
zim-did  -> zim-crypto
```

- `zim-crypto` and `zim-did` own cryptographic and identity primitives.
- `zim-core` owns transport-independent vault and filesystem behavior.
- `zim-api` owns shared HTTP contracts and typed clients.
- `zim-peer` owns native storage, iroh transport, synchronization, and service
  lifecycle.
- `zim` and `zim-hub` compose those libraries into deployable processes.
- `zim-web` is the vault UI as a library; it reaches vaults only through
  its `Backend` trait, which the host app implements. It never links a
  host's SDK.
- `zim-hub/web` is the hub's app: `zim-web` over a `Backend` built on
  `zim-hub/wasm`. With the SDK, it keeps plaintext vault operations in the
  browser.

## Subsystems

| Module | Purpose |
|---|---|
| [Vaults](vaults/index.md) | Data model, encrypted storage, history, sharing, and synchronization |

Add architecture by subsystem, not by crate. Crate boundaries matter only
where they enforce a dependency or runtime boundary.
