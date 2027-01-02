# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.5.0](https://github.com/krondor-corp/zim/compare/zim-api-v0.4.1...zim-api-v0.5.0) - 2027-01-02

### Added

- *(api)* [**breaking**] VaultItem carries an optional hub, shown in the vault list (ZIM-4) ([#108](https://github.com/krondor-corp/zim/pull/108))

## [0.4.1](https://github.com/krondor-corp/zim/compare/zim-api-v0.4.0...zim-api-v0.4.1) - 2026-12-15

### Other

- updated the following local packages: zim-core

## [0.4.0](https://github.com/krondor-corp/zim/compare/zim-api-v0.3.0...zim-api-v0.4.0) - 2026-12-10

### Added

- [**breaking**] the hub holds what it cannot read — tips, global prune, account index and inbox (PQ 4/6) ([#99](https://github.com/krondor-corp/zim/pull/99))
- [**breaking**] manifest v2 — sealed shares, encrypted roster, shared validation (PQ 3/6) ([#98](https://github.com/krondor-corp/zim/pull/98))
- [**breaking**] distribute X-Wing public keys via hub, did:web, peer wire and contacts (PQ 2/6) ([#97](https://github.com/krondor-corp/zim/pull/97))

### Other

- *(api)* [**breaking**] domain types for identifiers on the hub wire (PQ 6/6) ([#102](https://github.com/krondor-corp/zim/pull/102))

## [0.3.0](https://github.com/krondor-corp/zim/compare/zim-api-v0.2.0...zim-api-v0.3.0) - 2026-12-02

### Added

- *(hub)* publish a vault through the hub's public gateway ([#89](https://github.com/krondor-corp/zim/pull/89))

### Other

- *(api)* type the hub wire (Device, VaultItem) with domain types ([#65](https://github.com/krondor-corp/zim/pull/65))
- *(hub)* extract device-code login into a non-printing library flow ([#57](https://github.com/krondor-corp/zim/pull/57))

## [0.2.0](https://github.com/krondor-corp/zim/compare/zim-api-v0.1.2...zim-api-v0.2.0) - 2026-10-28

### Added

- *(hub)* approve daemon device codes on a server-rendered /auth/device page (KRO-254) ([#51](https://github.com/krondor-corp/zim/pull/51))

## [0.1.2](https://github.com/krondor-corp/zim/compare/zim-api-v0.1.1...zim-api-v0.1.2) - 2026-10-06

### Other

- updated the following local packages: zim-crypto, zim-core, zim-did

## [0.1.1](https://github.com/krondor-corp/zim/compare/zim-api-v0.1.0...zim-api-v0.1.1) - 2026-07-27

### Other

- updated the following local packages: zim-core
