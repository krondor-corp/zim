# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0](https://github.com/krondor-corp/zim/compare/zim-crypto-v0.1.1...zim-crypto-v0.2.0) - 2026-12-10

### Added

- [**breaking**] the hub holds what it cannot read — tips, global prune, account index and inbox (PQ 4/6) ([#99](https://github.com/krondor-corp/zim/pull/99))
- [**breaking**] manifest v2 — sealed shares, encrypted roster, shared validation (PQ 3/6) ([#98](https://github.com/krondor-corp/zim/pull/98))
- [**breaking**] distribute X-Wing public keys via hub, did:web, peer wire and contacts (PQ 2/6) ([#97](https://github.com/krondor-corp/zim/pull/97))
- *(crypto)* [**breaking**] X-Wing KEM keys, unaddressed sealed shares, roster key (PQ 1/6) ([#96](https://github.com/krondor-corp/zim/pull/96))

## [0.1.1](https://github.com/krondor-corp/zim/compare/zim-crypto-v0.1.0...zim-crypto-v0.1.1) - 2026-10-06

### Added

- *(core)* ratchet the root — shares seal ratchet state, saves stop re-minting
- *(core)* per-entry skip ratchets, stable entity identity, previous links

### Fixed

- *(zim-crypto)* drop unused rand 0.9 — crate was not self-sufficiently wasm-clean

### Other

- *(core)* entity identity derives from the ratchet; ops carry only the ratchet
- *(zim-crypto)* pin skip_ratchet =0.3.0 for the per-entry key schedule
