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

zim-desktop -> zim (lib: typed daemon client, hub login), zim-api, zim-core, zim-crypto, zim-did; talks to the user's running daemon
zim-desktop/web (webview) -> zim-web, zim-desktop-ipc (its Backend over Tauri invoke)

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
  browser. Its own routes ahead of `zim-web`'s are `/admin` and
  `/devices/share?device=<key>`, the wizard that shares existing vaults with
  a newly enrolled device ([sharing](vaults/sharing.md#sharing-with-a-newly-enrolled-device-browser));
  a sign-in notice offers that wizard while any daemon is missing vaults.
  Account-level features like these live in the hub app, not behind the
  `Backend` seam, so the desktop app carries no stub for them.
- `zim-desktop-ipc` is the contract between the desktop shell and its web app (typed arguments, results and one error enum), compiled by both ends. It is its own crate because `zim-api` is only the network (HTTP) contract.
- `zim-desktop` is a Tauri shell, outside the root workspace. It neither
  bundles nor starts a daemon: it connects to the user's running `zim` daemon for
  `$ZIM_HOME`, refuses versions it can't work with, and proxies vault
  operations to its HTTP API, so the app and the CLI share one device
  identity. `zim-desktop/web` is its app: `zim-web` over a `Backend` that
  calls the shell through Tauri IPC.

## Subsystems

| Module | Purpose |
|---|---|
| [Vaults](vaults/index.md) | Data model, encrypted storage, history, sharing, and synchronization |
| [Identity](identity/index.md) | DID resolution: the per-key peer book, lookup, account writes, and delivery by reach |

Add architecture by subsystem, not by crate. Crate boundaries matter only
where they enforce a dependency or runtime boundary.
