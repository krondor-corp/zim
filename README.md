# Zim

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**End-to-end encrypted peer-to-peer storage.** Built on iroh-blobs with ChaCha20-Poly1305 content encryption and post-quantum (X-Wing) secret sharing.

> **SECURITY DISCLAIMER**
>
> This software has NOT been audited by security professionals and is NOT production-ready. The cryptographic implementation and protocol design have not undergone formal security review. Do not use this software to protect sensitive, confidential, or production data. Use at your own risk.

> **STABILITY DISCLAIMER**
>
> The published crates (`zim-cli`, `zim-peer`, `zim-core`, `zim-api`, `zim-did`, `zim-crypto`) are pre-1.0 and **not API-stable**: breaking changes land without deprecation cycles while the protocol settles, and published releases are **liable to be yanked** at a later date. Pin exact versions if you build against them, and expect churn.

## Overview

Zim organizes data into **vaults**: encrypted, versioned filesystems that synchronize between authorized devices. Hubs can retain and serve ciphertext without becoming vault members.

## Install

```bash
# From crates.io
cargo install zim-cli

# Or via the install script
curl -fsSL https://raw.githubusercontent.com/krondor-corp/zim/main/install.sh | sh
```

See [source installation](docs/dx/install.md) for system-package and source builds.

### Desktop

A window onto your running daemon: install the CLI above and start it
(`zim daemon service install`) first.

- **[macOS (Apple Silicon)](https://github.com/krondor-corp/zim/releases/latest/download/zim-desktop_aarch64.dmg)**
- **[Linux (.deb)](https://github.com/krondor-corp/zim/releases/latest/download/zim-desktop_amd64.deb)**
- **[Linux (.AppImage)](https://github.com/krondor-corp/zim/releases/latest/download/zim-desktop_amd64.AppImage)**

```bash
curl -fLO https://github.com/krondor-corp/zim/releases/latest/download/zim-desktop_aarch64.dmg
```

The macOS app isn't signed by Apple yet, so macOS says it "is damaged and
can't be opened". Drag it to Applications, then clear the quarantine flag
once:

```bash
xattr -cr /Applications/zim.app
```

### iOS

The iOS app isn't on the App Store yet; it installs as an unsigned IPA that
your sideloading tool signs with your own Apple ID.

```bash
# Newest release (+ checksum)
curl -fsSLO https://zim.krondor.org/ios/Zim.ipa
curl -fsSL https://zim.krondor.org/ios/Zim.ipa.sha256 | shasum -a 256 -c
```

Install it with [iloader](https://github.com/nab138/iloader) (or AltServer /
Sideloadly) from a Mac, or open it in [SideStore](https://sidestore.io) on the
phone. With SideStore you can instead add the source
`https://zim.krondor.org/ios/sidestore.json` once and get each new release
there.

## Quick start

```bash
zim init                           # one-time: generate identity + state dir
zim daemon run                     # foreground; ctrl-c to stop
zim vault create my-vault          # in another shell
zim vault my-vault add /file.txt < ./file.txt
zim vault my-vault ls /
```

## Workspace layout

| Crate | Description |
|-------|-------------|
| [`zim-crypto`](crates/zim-crypto/) | Ed25519 + X-Wing keys, ChaCha20-Poly1305, sealed shares |
| [`zim-did`](crates/zim-did/) | `did:key` and `did:web` identities and resolution |
| [`zim-core`](crates/zim-core/) | Vault data model, filesystem, and linked data |
| [`zim-api`](crates/zim-api/) | Shared HTTP contracts and typed clients |
| [`zim-peer`](crates/zim-peer/) | Peer sync, storage, iroh transport, and runtime |
| [`zim`](crates/zim/) | Daemon, CLI, HTTP API, and FUSE mounts |
| [`zim-hub`](crates/zim-hub/) | Ciphertext mirror, web gateway, browser SDK, and web app |

See [architecture](docs/architecture/index.md) for dependency direction and subsystem boundaries.

## Documentation

- **Users** — [web/](web/) (Jekyll-built; serve locally with `make -C web dev`).
- **Contributors** — [docs/](docs/):
  - [Documentation index](docs/index.md) — contributor documentation map
  - [Product](docs/product/) — vault capabilities, cryptography, access, identity, and security
  - [Architecture](docs/architecture/) — subsystem boundaries, data relationships, and flows
  - [Patterns](docs/patterns/) — Rust conventions, CLI boundaries, and HTTP contracts
  - [Developer experience](docs/dx/) — setup, local development, and contribution
  - [UI](docs/ui/) — browser and WASM architecture
  - [DevOps](docs/devops/) — release and operational workflows

## License

MIT — see [LICENSE](LICENSE).

## Built with

- [iroh](https://iroh.computer/) — P2P networking
- [Rust](https://www.rust-lang.org/) — systems programming
- [DAG-CBOR](https://ipld.io/) — content-addressed serialization
