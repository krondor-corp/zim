# Native iOS peer

**Stage:** Design (runtime spike done 2026-10-29)
**Priority:** Medium
**Dependency:** Durable announce outbox; fork convergence through a mirror

## Objective

Run a full zim peer on iPhone: a `did:key` device that holds its own
shares, keeps vault state on the device, and syncs with the user's other
peers over iroh, without routing data through a hub. This is distinct from
the hub-backed iOS app (`crates/zim-ios`), which wraps the hub's web app and
is a hosted device like the web client.

The hard part is not the Rust. It is that iOS does not let an app stay
online, so a phone can never act as an always-on peer. This page records
what the spike proved, the execution model we are designing against, and
the changes zim needs.

## Spike results

A throwaway binary linked `zim-peer` directly. It ran one peer inside the
iOS simulator (`xcrun simctl spawn`) and one on the Mac host.

- **It builds unchanged.** `cargo build -p zim-peer` succeeds for both
  `aarch64-apple-ios-sim` and `aarch64-apple-ios`, including iroh,
  iroh-blobs, bundled rusqlite, and `object_store`.
- **It syncs both ways.** The phone side used the persistent stores a real
  app would use (`SqliteVaultLog` plus `BlobsProvider::local`). The host
  created a vault shared to the phone and announced it. The phone accepted
  the announce, bootstrapped the vault by pulling it (real iroh-blobs
  transfer), and read the file. It then wrote its own file and announced,
  and the host pulled it. With addresses swapped directly, the round trip
  took under a second.
- **Discovery by id alone took about 15 seconds.** In this mode the peers
  swapped only node ids and resolved each other through the pkarr DHT. The
  host's first `AnnounceHead` failed (`connect to peer …`) because the
  phone had not yet been published. Nothing retried it until the first
  reconcile pass, which runs 15 seconds after boot. On a phone that only
  gets a few seconds of runtime, both the fire-and-forget announce and the
  timer-driven retry are wrong defaults.
- **Size.** A release build for `aarch64-apple-ios`, stripped, is about
  22 MB before any size tuning. It still links the `object_store` AWS
  client.

What the spike did **not** cover: the app sandbox, suspension and
resumption, real cellular NAT, linking into a Tauri or Swift app, or
Keychain access. `simctl spawn` runs an unsandboxed process with no app
lifecycle.

## The iOS execution model

| App state | What runs | Budget | zim use |
|---|---|---|---|
| Foreground | Everything; sockets live | Unbounded | Full peer: pull on open, push on save, accept inbound |
| Just backgrounded | `beginBackgroundTask` | ~30 s | Flush the announce outbox after a save |
| `BGAppRefreshTask` | System-scheduled from usage patterns | ~30 s, a few times a day, not guaranteed | Opportunistic reconcile |
| `BGProcessingTask` | Usually charging and idle | Minutes | Blob backfill, compaction |
| `BGContinuedProcessingTask` (iOS 26) | User-started, with system progress UI | Until done | First sync of a large vault |
| Silent push / PushKit File Provider push | Wakes the app or extension | ~30 s, throttled; none after a force-quit | Event-driven pull when a head advances |
| Background `URLSession` | The OS transfers HTTP(S) while the app is suspended | Long | The only bulk transfer that keeps going while suspended. Possible only over HTTPS, not iroh QUIC |
| Suspended | Nothing; sockets are reclaimed | — | Unreachable |

## Consequence: the phone is an intermittent peer

Today's sync is "announce, then the receiver pulls"
(`docs/architecture/vaults/synchronization.md`). That assumes the receiver
is reachable when the announce is sent. For a phone it almost never is.
The phone can still:

1. **Push on save.** Announce, and flush any queued announces inside a
   background-task grant.
2. **Pull on wake.** On foreground, refresh, or push, run a reconcile pass
   right away against every distinct reach target.

Anyone else who wants to reach the phone needs a **mailbox**: an always-on
peer that takes the update and holds it until the phone wakes. This is
exactly the "long-lived untrusted peers should swallow your updates"
requirement in [metadata privacy](metadata-privacy.md). By default that
peer is the hub; a user's own always-on daemon can do the same job.

Most of that path exists already:

- A share's `via` field routes announces through a host
  (`Share::reach`, `crates/zim-core/src/fs/share.rs`). A phone share would
  set `via = hub`, so senders hand off to the mirror instead of dialing a
  sleeping phone.
- `HubAcceptPolicy` relays for any **enrolled** recipient, not only
  browsers (`crates/zim-hub/src/accept.rs`). A phone enrolled through the
  device-code flow qualifies.
- `reconcile_pass` pulls from every share's reach target except itself
  (`crates/zim-peer/src/coordinator.rs`). A phone whose own share reaches
  through the hub therefore pulls from the hub on wake, and also pulls
  directly from a laptop daemon if that daemon is up. Peer-to-peer happens
  whenever both sides are online; the mirror covers the rest.

**"No hub" really means "the hub is optional."** iroh relays get
connections through NAT, but they don't store anything. A phone and a
laptop that are rarely awake at the same time need some always-on mirror.
That mirror can be the user's own daemon instead of ours.

## Waking the phone

Every push path needs APNs credentials, and only the app's publisher holds
those. So a **push gateway** is unavoidable on iOS, even for users who run
everything else themselves.

- When a mirror stores a head whose recipient is a phone, it calls the
  gateway with an opaque device token. The payload carries no content: no
  vault id, no head. The phone wakes and reconciles.
- The **PushKit File Provider** push type wakes the File Provider extension
  directly. It is the wake path Apple intends for sync engines, and it
  pairs with the Files-app integration below.
- `BGAppRefreshTask` is the fallback when push is throttled or turned off.
- Metadata cost: the gateway learns the device token and when each wake
  happens. Record this next to the accepted leaks in
  [metadata privacy](metadata-privacy.md).

Blobs can be large. Fetching ciphertext through background `URLSession`
from the hub's blob routes keeps a transfer going after the app is
suspended. Control traffic stays on iroh, bulk backfill can use HTTPS, and
both serve the same content-addressed, already-encrypted bytes.

## Required zim changes

1. **Lifecycle-driven runtime.** `ShutdownHandle::new()` installs
   SIGINT/SIGTERM handlers. On iOS, shutdown comes from the app lifecycle.
   `Peer::spawn` already takes a plain `watch::Receiver`, so only the
   supervisor changes. Expose an on-demand reconcile (`reconcile_pass`
   behind `Peer`) and call `Endpoint::network_change()` on resume, because
   the network has usually changed while the app was suspended.
2. **Durable announce outbox.** Effects run through an in-memory channel.
   The only retry is the periodic reconcile pass, which a briefly-awake
   phone may never reach, and anything queued at suspension is lost.
   Persist pending `AnnounceHead`s in SQLite and drain them on every wake.
   The spike's failed first announce is the cheap version of this bug.
3. **Fork convergence through a mirror.** The shareholder pull already
   resolves divergence, equal height included: the lower side merges.
   Phones that edit offline will fork routinely, and a phone and a laptop
   may only ever meet through a log-only mirror, which keeps only heights
   above its own and never merges. Prove that topology converges with a
   scenario test, and fix whatever it uncovers.
4. **New-vault discovery on wake.** Reconcile only covers vaults already in
   the local log. A vault shared to the phone while it slept is waiting at
   the mirror as an undelivered announce. The phone needs a way to ask its
   mirror "what is pending for me", either a sync message or the hub route
   the browser already uses.
5. **Lazy blobs.** Pulls download every pinned blob. A phone needs fetch on
   read, a per-vault cache budget, and eviction. Manifests and directory
   bodies are always local; file content is local on demand.
6. **Shared container.** Put the log, the blob index, and the objects in an
   App Group container so the File Provider extension can open them. SQLite
   is then used from multiple processes: WAL mode plus `NSFileCoordinator`
   around writers.
7. **Trim the build.** Feature-gate the `object_store` S3 backend in
   `zim-peer`; mobile only needs the local backend.

## Identity and key custody

- A daemon-class `did:key` device, enrolled to the hub through the
  device-code flow (the `/auth/device` page). An existing shareholder still
  has to grant it each vault, as with any new device.
- Keep the key in the Keychain with
  `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`. `WhenUnlocked` would
  make the key unreadable during background wakes while the device is
  locked, which silently breaks background sync. `ThisDeviceOnly` keeps it
  out of iCloud Keychain, which matters because a device key must never
  leave the device.

## App shape

- **v1 shell: Tauri.** The Rust side links `zim-peer` directly; no embedded
  HTTP daemon is needed. The UI talks to it through Tauri commands and
  events. It can reuse `zim-web`, the shared vault UI, by implementing its
  `Backend` trait over those commands, as the desktop app already does
  over its daemon.
- **The native glue is Swift regardless.** BGTaskScheduler, push
  registration, Keychain, and lifecycle notifications live in a Swift Tauri
  plugin.
- **The File Provider extension is a separate target that Tauri doesn't
  manage.** It links the Rust core as a static library on its own and runs
  under tighter memory limits. If the extension becomes the main surface,
  a Rust staticlib with uniffi bindings plus a SwiftUI app may fit better
  than Tauri. Decide that after v1.

## Phasing

1. In zim-peer, platform-independent: durable outbox, on-demand reconcile
   plus `network_change`, a fork-convergence test through a mirror,
   feature-gated S3.
2. Foreground-only app: Tauri shell, Keychain key, device-code enrollment,
   share via the hub, pull on open and push on save. Test on a physical
   device on cellular.
3. Background: outbox flush on background, `BGAppRefreshTask`, push
   gateway plus silent push.
4. Files app: File Provider extension over the App Group container, lazy
   blobs, PushKit File Provider wakes, background `URLSession` backfill.

## Open questions

- Who runs the push gateway, and is it part of the hub or a separate
  service that self-hosted mirrors can call?
- How much battery and data does pkarr DHT publishing and lookup cost on
  cellular? The n0 DNS discovery or relay-assisted dialing may be cheaper
  for a phone.
- Does iroh's portmapper (NAT-PMP/UPnP probing of the gateway) trigger the
  iOS Local Network permission prompt? If so, turn it off on mobile.
- App Store: an export-compliance declaration is needed for bundled
  encryption.
