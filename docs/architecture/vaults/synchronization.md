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

`HeadAdvanced` names the vault and the announced head, nothing else. It does
not say who the push is for.

## Announcement And Pull

After a save, the peer announces the new head to every roster member and sync
peer other than itself. The receiver:

1. Applies its inbound acceptance policy.
2. Acknowledges the announcement.
3. Enqueues a pull from the sender when accepted.

A pull requests the remote head and then takes one of three paths:

- **First contact.** The peer has no log for the vault. It downloads the
  chain and tries to open the head. If it opens, the peer adopts it
  (`validate::adopt`, rule 3). If no share opens, the peer is not a member
  and stores the chain without reading it.
- **Member.** The peer downloads the lineage it is missing and judges the
  remote tip against its own head (`validate::judge`, rules 1 and 2). An
  invalid tip is dropped and never enters the log. If its own branch was cut
  by a removal, it prunes the cut entries. Then it fast-forwards, stands pat
  (its own head is already the greater), or merges on top of the remote head
  and announces the merge.
- **Hub.** A peer that cannot open the vault appends what it is sent and
  pins the blobs. It validates only that the chain reaches the claimed
  genesis.

Effects run through a bounded in-memory Tokio channel. They are concurrent and
not durably retried.

## Verification

The member path applies the rules in
[Manifest Format And Validation](manifest.md#validation-rules) before anything
is appended: every manifest above the common ancestor must open, carry a valid
signature, and be authored by a member of the manifest before it; a removal on
one branch cuts the removed member's manifests from the other.

The hub path cannot check authors. It must not be treated as equivalent to
opening the vault as a member; members validate whatever a hub serves them.

## Reconciliation

Periodic reconciliation retries missed announcements and pulls from the
roster's peers. A vault held without membership has no roster to read, so the
sweep only heals its pins. The default interval is five minutes, with the first pass after
15 seconds. This is a repair sweep, not the primary write path.

## Current Limitations

- The hub path keeps only heights above its own, so a hub does not yet hold
  every competing head (stage 4).
- A hub forwards a head written by a browser only to that user's own daemons;
  other members pick it up on their next reconcile sweep.
- A push to a member with no endpoint (a browser key) fails and is not
  retried; such a member reads from the hub.
