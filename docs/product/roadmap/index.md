# Roadmap

Product directions that are intentionally deferred or still need design work.
These pages preserve the rationale, constraints, and intended outcomes; they
are not an execution tracker. Active work, ownership, dependencies, and status
live in Linear.

## Vault Experience

| Direction | Stage | Priority | Dependency |
|---|---|---|---|
| [Vault export](vault-export.md) | Planned | Medium | None |
| [Backup sync targets](backup-sync-targets.md) | Planned | Low | Vault export |
| [POSIX command UX](vault-posix-command-ux.md) | Planned | Low | None |

## Sharing And Access

| Direction | Stage | Priority | Dependency |
|---|---|---|---|
| [Trusted-contact sharing](trusted-contact-auto-share.md) | Planned | Medium | Explicit consent design |
| [Versioned-entrypoint share minting](share-minting-versioned-entrypoints.md) | Design | Low | Revocation and serving design |

## Data Model And Privacy

| Direction | Stage | Priority | Dependency |
|---|---|---|---|
| [Per-node identity and ratchets](per-node-identity-and-ratchets.md) | Design | Medium | None |
| [Metadata privacy and the untrusted-mirror model](metadata-privacy.md) | Design | Medium | Per-node identity and ratchets |

## Platforms

| Direction | Stage | Priority | Dependency |
|---|---|---|---|
| [Native iOS peer](ios-native-peer.md) | Design | Medium | Durable outbox, mirror fork convergence |

## Repository And Release

| Direction | Stage | Priority | Dependency |
|---|---|---|---|
| [Splitting zim from zim-hub](hub-cli-split.md) | Design | Medium | zim-api contract stability |

When roadmap work becomes actionable, create or update the corresponding
Linear issue and link back to the roadmap page for product context.
