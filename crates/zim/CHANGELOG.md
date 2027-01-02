# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.2](https://github.com/krondor-corp/zim/compare/zim-v0.2.1...zim-v0.2.2) - 2027-01-02

### Other

- updated the following local packages: zim-api

## [0.2.1](https://github.com/krondor-corp/zim/compare/zim-v0.2.0...zim-v0.2.1) - 2026-12-15

### Fixed

- *(fuse)* pure-Rust Linux FUSE backend and Ubuntu 24.04 compatibility (KRO-368) ([#105](https://github.com/krondor-corp/zim/pull/105))

## [0.2.0](https://github.com/krondor-corp/zim/compare/zim-v0.1.5...zim-v0.2.0) - 2026-12-10

### Added

- *(hub,e2e)* [**breaking**] reset migrations, web-key e2e actor and bad-head fixture (PQ 5/6) ([#100](https://github.com/krondor-corp/zim/pull/100))
- [**breaking**] the hub holds what it cannot read — tips, global prune, account index and inbox (PQ 4/6) ([#99](https://github.com/krondor-corp/zim/pull/99))
- [**breaking**] manifest v2 — sealed shares, encrypted roster, shared validation (PQ 3/6) ([#98](https://github.com/krondor-corp/zim/pull/98))
- [**breaking**] distribute X-Wing public keys via hub, did:web, peer wire and contacts (PQ 2/6) ([#97](https://github.com/krondor-corp/zim/pull/97))
- *(peer)* [**breaking**] upgrade to iroh 1.6 with post-quantum TLS handshakes ([#95](https://github.com/krondor-corp/zim/pull/95))

### Fixed

- *(daemon)* service install after uninstall

### Other

- *(api)* [**breaking**] domain types for identifiers on the hub wire (PQ 6/6) ([#102](https://github.com/krondor-corp/zim/pull/102))

## [0.1.5](https://github.com/krondor-corp/zim/compare/zim-v0.1.4...zim-v0.1.5) - 2026-12-02

### Added

- *(hub)* publish a vault through the hub's public gateway ([#89](https://github.com/krondor-corp/zim/pull/89))
- *(desktop)* Tauri app over the user's running zim daemon ([#87](https://github.com/krondor-corp/zim/pull/87))
- *(daemon)* version history endpoints — vault log and read-at-height ([#61](https://github.com/krondor-corp/zim/pull/61))
- *(daemon)* exclusive $ZIM_HOME/daemon.lock with discoverable port ([#56](https://github.com/krondor-corp/zim/pull/56))

### Fixed

- *(daemon)* uploads over 2 MB no longer fail with 413 ([#82](https://github.com/krondor-corp/zim/pull/82))
- *(daemon)* drive launchd with modern launchctl verbs on macOS ([#80](https://github.com/krondor-corp/zim/pull/80))

### Other

- one EntryKind, owned by Entry; each surface owns its listing row ([#83](https://github.com/krondor-corp/zim/pull/83))
- *(api)* type the hub wire (Device, VaultItem) with domain types ([#65](https://github.com/krondor-corp/zim/pull/65))
- *(hub)* extract device-code login into a non-printing library flow ([#57](https://github.com/krondor-corp/zim/pull/57))

## [0.1.4](https://github.com/krondor-corp/zim/compare/zim-v0.1.3...zim-v0.1.4) - 2026-10-28

### Added

- *(mount)* zim mount start re-mounts a stopped registration (KRO-232) ([#50](https://github.com/krondor-corp/zim/pull/50))
- *(daemon)* vault create seals to every device on the paired account
- *(core)* genesis shares carry their own reach

### Fixed

- *(mount)* refuse re-adding a registered mountpoint (KRO-233) ([#52](https://github.com/krondor-corp/zim/pull/52))
- *(mount)* make mount stop idempotent and clear ghost volumes ([#49](https://github.com/krondor-corp/zim/pull/49))
- *(daemon)* make service stop stick under launchd; add restart (KRO-208) ([#48](https://github.com/krondor-corp/zim/pull/48))
- *(mount)* commit staged FUSE writes before mount stop/remove ([#46](https://github.com/krondor-corp/zim/pull/46))
- *(cli)* zim mount set accepts bare --auto/--read-only and --ro alias ([#47](https://github.com/krondor-corp/zim/pull/47))
- *(log)* head links round-trip with the manifest's CBOR codec (KRO-258) ([#45](https://github.com/krondor-corp/zim/pull/45))
- *(fuse)* enable macfuse-4-compat only on macOS ([#44](https://github.com/krondor-corp/zim/pull/44))
- *(fuse)* coalesce an editor's save burst into one debounced commit ([#42](https://github.com/krondor-corp/zim/pull/42))
- refuse sealing a vault to the hub; hide the hub from peers list (KRO-229) ([#41](https://github.com/krondor-corp/zim/pull/41))

## [0.1.3](https://github.com/krondor-corp/zim/compare/zim-v0.1.2...zim-v0.1.3) - 2026-10-06

### Other

- *(core)* shares are sealed at grant; recovery lives in share.rs with ShareError
- *(core)* hoist imports; explicit share-height invariant; SharePending error

## [0.1.2](https://github.com/krondor-corp/zim/compare/zim-v0.1.1...zim-v0.1.2) - 2026-07-28

### Other

- Pack-aligned redesign: one-product site + pack UI for the hub app ([#24](https://github.com/krondor-corp/zim/pull/24))

## [0.1.1](https://github.com/krondor-corp/zim/compare/zim-v0.1.0...zim-v0.1.1) - 2026-07-27

### Other

- Deep e2e validation + the four sync bugs it flushed out ([#18](https://github.com/krondor-corp/zim/pull/18))
