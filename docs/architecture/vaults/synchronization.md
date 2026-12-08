# Vault Synchronization

Vault synchronization is push-notification followed by pull. Peers announce
that a head advanced; the receiver then queries and downloads the authoritative
state itself.

## Transport

The peer protocol runs bincode request/reply messages over iroh QUIC using ALPN
`/zim-peer/0`. Its vault messages cover head lookup, exponential probes,
ancestor lookup, head advancement, and connectivity pings. The pong to a `Ping`
also carries the responder's X-Wing public key signed by its identity key, which
is how a peer learns it at pairing (see [Sharing](sharing.md#key-agreement-keys)).

Connections are TLS 1.3 over QUIC, mutually authenticated by each endpoint's
Ed25519 key (the peer identity key doubles as the iroh secret key). Every
endpoint is built in `zim_peer::iroh::endpoint_builder`, which makes the hybrid
post-quantum `X25519MLKEM768` key exchange mandatory:

- The rustls provider is pinned to aws-lc-rs with `prefer-post-quantum`, so
  the hybrid group is offered first. The ring provider has no post-quantum
  groups and must not become the endpoint's provider.
- An `after_handshake` endpoint hook closes any connection, inbound or
  outbound and on any ALPN (sync and blobs alike), whose handshake settled on
  another group. There is no classical fallback between peers.

The requirement is a hook rather than a single-group provider because iroh
hands the same provider to its HTTPS clients for relays and pkarr, and the
public n0 relays are still classical-only. Relay links therefore stay
classical; the peer-to-peer QUIC connection carried over them is still
end-to-end encrypted with the hybrid exchange.
`crates/zim-peer/tests/post_quantum_handshake.rs` covers both the negotiated
group and the refusal of a classical-only dialer.

Addresses come from an in-memory lookup fed by `Peer::introduce`, plus the
Mainline DHT (pkarr) lookup when discovery is enabled.

`HeadAdvanced` names the vault, announced head, and intended recipient. The
recipient differs from the dial target for a hosted share: the hub receives the
message on behalf of a browser key.

## Announcement And Pull

After a save, the peer announces the new head to each share's reach target.
The receiver:

1. Applies its inbound acceptance policy.
2. Acknowledges the announcement.
3. Enqueues a pull from the sender when accepted.

A pull requests the remote head, compares local height, probes for common
history, downloads and verifies the missing manifest chain, appends links to
the vault log, downloads pinned blobs, merges operations for a shareholder,
and saves a new local manifest. A relay that cannot recover a vault secret uses
a separate log-only path.

Effects run through a bounded in-memory Tokio channel. They are concurrent and
not durably retried.

## Verification

The shareholder path walks actual `previous` links, verifies manifest
signatures, verifies each author against the preceding share set, and checks
the genesis hash against the claimed `VaultId` when it reaches genesis.

The relay-only path verifies the genesis identity when reached but does not
perform the same per-manifest author verification. It must not be treated as
equivalent to opening the vault as a shareholder.

## Reconciliation

Periodic reconciliation retries missed announcements and pulls from distinct
reach targets. The default interval is five minutes, with the first pass after
15 seconds. This is a repair sweep, not the primary write path.

## Current Limitations

- Fork resolution is one-sided: the peer with the lower head (or, at equal
  height, the smaller link) merges; the other waits for the merge commit.
  A peer strictly ahead never pulls a divergent lower branch, so
  convergence depends on the lower side eventually pulling from it. The
  log-only relay path keeps only heights above its own and does not merge.
- Concrete log appends do not independently validate every height transition.
