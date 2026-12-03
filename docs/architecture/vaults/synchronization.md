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

A pull requests the remote's tips (`HeadReply.tips`: every log entry no other
entry names as `previous`; one for a member, one per branch for a relay) and
handles each in descending order. A failure on one tip does not stop the
others. Each tip takes one of three paths:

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
- **Relay.** A peer that cannot open the vault appends what it is sent and
  pins the blobs, at any height: a branch that forks below its highest entry
  is stored like any other. It checks only that a chain that reaches a
  genesis reaches the claimed one. See [The Hub As A Blind Relay](hub.md).

A member that fast-forwards to a head, or adopts a vault for the first time,
re-announces that head to its roster peers other than the one it pulled from.
A peer that already holds the head does nothing, so this stops. It is how a
head a web key wrote through the hub reaches members the hub cannot name.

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

- A merge manifest names one `previous`, so the branch that was merged in
  stays a tip at a relay forever. Such tips are valid and lower than the head;
  members judge them and move on.
- A hub forwards a head written by a browser only to that user's own daemons.
  Other members get it from those daemons' re-announcement, or on their next
  reconcile sweep.
- A push to a member with no endpoint (a browser key) fails and is not
  retried; such a member reads from the hub.
