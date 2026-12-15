# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.1](https://github.com/krondor-corp/zim/compare/zim-core-v0.4.0...zim-core-v0.4.1) - 2026-12-15

### Added

- web app wizard to share existing vaults with a newly enrolled device (KRO-355) ([#103](https://github.com/krondor-corp/zim/pull/103))

## [0.4.0](https://github.com/krondor-corp/zim/compare/zim-core-v0.3.1...zim-core-v0.4.0) - 2026-12-10

### Added

- [**breaking**] the hub holds what it cannot read — tips, global prune, account index and inbox (PQ 4/6) ([#99](https://github.com/krondor-corp/zim/pull/99))
- [**breaking**] manifest v2 — sealed shares, encrypted roster, shared validation (PQ 3/6) ([#98](https://github.com/krondor-corp/zim/pull/98))

### Other

- *(api)* [**breaking**] domain types for identifiers on the hub wire (PQ 6/6) ([#102](https://github.com/krondor-corp/zim/pull/102))

## [0.3.1](https://github.com/krondor-corp/zim/compare/zim-core-v0.3.0...zim-core-v0.3.1) - 2026-12-02

### Added

- *(hub)* publish a vault through the hub's public gateway ([#89](https://github.com/krondor-corp/zim/pull/89))
- *(desktop)* Tauri app over the user's running zim daemon ([#87](https://github.com/krondor-corp/zim/pull/87))

### Other

- *(core)* the SDK's view types live next to their core types ([#85](https://github.com/krondor-corp/zim/pull/85))
- one EntryKind, owned by Entry; each surface owns its listing row ([#83](https://github.com/krondor-corp/zim/pull/83))

## [0.3.0](https://github.com/krondor-corp/zim/compare/zim-core-v0.2.0...zim-core-v0.3.0) - 2026-10-28

### Added

- *(hub)* version history view with per-file restore (KRO-209) ([#53](https://github.com/krondor-corp/zim/pull/53))
- *(core)* genesis shares carry their own reach

### Fixed

- *(log)* head links round-trip with the manifest's CBOR codec (KRO-258) ([#45](https://github.com/krondor-corp/zim/pull/45))
- refuse sealing a vault to the hub; hide the hub from peers list (KRO-229) ([#41](https://github.com/krondor-corp/zim/pull/41))
- *(hub)* browser blob store tells a 404 apart from other failures

## [0.2.0](https://github.com/krondor-corp/zim/compare/zim-core-v0.1.1...zim-core-v0.2.0) - 2026-10-06

### Added

- *(core)* rename-aware merge — an edit follows a concurrent rename
- *(core)* ratchet the root — shares seal ratchet state, saves stop re-minting
- *(core)* per-entry skip ratchets, stable entity identity, previous links

### Fixed

- *(core)* drop the dead same-hash guard on overwrite unpin
- *(core)* rm unpins removed content; a version pins exactly what it needs
- *(core)* a version pins only what it references; old ops logs no longer accumulate
- *(core)* an unsaved rewrite keeps its ratchet; one key per saved revision
- *(ci)* green on current stable clippy (1.99) — two new lint classes

### Other

- *(core)* put_metadata -> put_dir; it writes a dir body, not metadata
- *(core)* ContentStore reads by (link, key); no Entry-typed getters
- *(core)* previous = prior SAVED revision; the root has no Entry
- *(core)* shares are sealed at grant; recovery lives in share.rs with ShareError
- *(core)* hoist imports; explicit share-height invariant; SharePending error
- *(core)* Entry::file / Entry::dir take every field; no placeholder constructors
- *(core)* AddFile.previous is a plain Link; allow the enum-size lint on OpKind
- *(core)* AddFile.previous is the same null-link sentinel, boxed
- *(core)* Entry.previous is a null-link sentinel, like Manifest.previous
- *(core)* Entry carries no key and nothing optional for identity
- *(core)* a conflict sidecar is a fork of the losing entity
- *(core)* entity identity derives from the ratchet; ops carry only the ratchet

## [0.1.1](https://github.com/krondor-corp/zim/compare/zim-core-v0.1.0...zim-core-v0.1.1) - 2026-07-27

### Other

- Fix #17: fast-forward adoption + lineage-true merge ancestors ([#19](https://github.com/krondor-corp/zim/pull/19))
