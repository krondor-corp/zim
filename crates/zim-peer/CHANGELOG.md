# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.1](https://github.com/krondor-corp/zim/compare/zim-peer-v0.2.0...zim-peer-v0.2.1) - 2026-12-15

### Other

- updated the following local packages: zim-core

## [0.2.0](https://github.com/krondor-corp/zim/compare/zim-peer-v0.1.4...zim-peer-v0.2.0) - 2026-12-10

### Added

- *(hub,e2e)* [**breaking**] reset migrations, web-key e2e actor and bad-head fixture (PQ 5/6) ([#100](https://github.com/krondor-corp/zim/pull/100))
- [**breaking**] the hub holds what it cannot read — tips, global prune, account index and inbox (PQ 4/6) ([#99](https://github.com/krondor-corp/zim/pull/99))
- [**breaking**] manifest v2 — sealed shares, encrypted roster, shared validation (PQ 3/6) ([#98](https://github.com/krondor-corp/zim/pull/98))
- [**breaking**] distribute X-Wing public keys via hub, did:web, peer wire and contacts (PQ 2/6) ([#97](https://github.com/krondor-corp/zim/pull/97))
- *(peer)* [**breaking**] upgrade to iroh 1.6 with post-quantum TLS handshakes ([#95](https://github.com/krondor-corp/zim/pull/95))

### Other

- *(api)* [**breaking**] domain types for identifiers on the hub wire (PQ 6/6) ([#102](https://github.com/krondor-corp/zim/pull/102))

## [0.1.4](https://github.com/krondor-corp/zim/compare/zim-peer-v0.1.3...zim-peer-v0.1.4) - 2026-12-02

### Added

- *(daemon)* version history endpoints — vault log and read-at-height ([#61](https://github.com/krondor-corp/zim/pull/61))

## [0.1.3](https://github.com/krondor-corp/zim/compare/zim-peer-v0.1.2...zim-peer-v0.1.3) - 2026-10-28

### Fixed

- *(log)* head links round-trip with the manifest's CBOR codec (KRO-258) ([#45](https://github.com/krondor-corp/zim/pull/45))

## [0.1.2](https://github.com/krondor-corp/zim/compare/zim-peer-v0.1.1...zim-peer-v0.1.2) - 2026-10-06

### Added

- *(core)* ratchet the root — shares seal ratchet state, saves stop re-minting

### Other

- *(core)* shares are sealed at grant; recovery lives in share.rs with ShareError

## [0.1.1](https://github.com/krondor-corp/zim/compare/zim-peer-v0.1.0...zim-peer-v0.1.1) - 2026-07-27

### Other

- Fix #17: fast-forward adoption + lineage-true merge ancestors ([#19](https://github.com/krondor-corp/zim/pull/19))
- Deep e2e validation + the four sync bugs it flushed out ([#18](https://github.com/krondor-corp/zim/pull/18))
