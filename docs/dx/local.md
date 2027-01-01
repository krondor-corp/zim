# Development

User-facing local development guide (build, run daemon, run hub, hot reload) lives in the site docs: [Local Development](../../web/_docs/local-development.md).

This file covers contributor-specific multi-peer dev tooling that doesn't belong in end-user docs.

## Desktop app (`crates/zim-desktop`)

A Tauri 2 window around `zim-web`, backed by the local daemon instead of a hub. It lives outside the root workspace (its own `Cargo.lock`), so `cargo build` never pulls Tauri. Needs `cargo install tauri-cli --version '^2'` and `trunk`.

```bash
zim daemon run                   # or `zim daemon service install`; the app never starts one
make desktop                     # `cargo tauri dev` in another shell
```

Against the dev stack, `make dev-desktop` does both: it starts `make dev`'s stack in the background (or reuses the running session) and opens the app with `ZIM_HOME=data/alice`. Closing the app leaves the stack running; `make dev-kill` stops it.

The app is a window onto the user's own daemon: it bundles no `zim` binary, never starts a daemon and never runs `zim init`. On launch it probes `$ZIM_HOME/daemon.lock`. If nobody holds the home it says so at once (with the command to start one) and offers Retry. A daemon still booting gets ~10 s to answer `/_status/livez`. Then the app checks the version (below), reads the device identity from `/_status/identity`, and, if no hub session is on disk, offers `zim hub login` (verification URL + code in the window, system browser opened). Skipping is remembered.

- **Version check.** The app compares `/_status/version` with the `zim` crate version it was built from (`crates/zim-desktop/src/compat.rs`). It refuses a daemon that is *older* than the app, since the app may call endpoints it lacks, and one a *major* version ahead. Any other difference (the daemon ahead within the same major) works, with a dismissable "update the app" notice. A daemon that doesn't report a readable version is refused.
- **Ports.** The app uses whatever port the daemon wrote into `daemon.lock`; to point it at a throwaway identity, run the daemon and the app with the same `ZIM_HOME` (and a free `api_port` in that home's `config.toml`).
- **Default home differs by profile.** Debug builds nest the default home under `debug/` (see `paths::home_dir`), so a debug app looks for a debug daemon's home. Use `ZIM_HOME` to point a debug app at a release daemon.
- **Releases.** Tagged `zim-v*` releases carry the desktop bundles too (built by `release-desktop.yml`, version stamped from the tag), so every daemon release has a matching app; see [Release Process](../devops/release.md#desktop-app). macOS builds are unsigned: right-click → Open.
- **The window's app** is `crates/zim-desktop/web`, its own Trunk build: `zim-web` over `DesktopBackend`, which calls the shell through Tauri IPC (`zim-desktop-ipc` types on both ends). It has none of the hub app's surfaces (sign-in, web-key gate, admin, sign-out); its root is the connect screen (`pages/connect.rs`), and its settings page is the node's: identity, daemon/app versions, hub link, peers (`pages/node_settings.rs`), and mounts (`pages/mounts/`: the daemon's `/api/v0/mounts/*` through the `mount_*` commands, a folder from the system picker via `tauri-plugin-dialog`; a daemon without the `fuse` feature answers 501, shown as `CommandError::MountsUnavailable`). History and vault Details read the daemon's `/log`, `/shares`, and `ls`/`cat` with `at`; Details' Publish section calls `/publication`, `/publish` and `/unpublish`. Its `Trunk.toml` bundles the hub's `static/` assets, which the hub would otherwise serve.

## Multi-peer dev environment (`bin/dev`)

`bin/dev` spins up a multi-node P2P network in tmux so you can exercise sync, sharing, mounting, and the hub locally. It builds the workspace's debug binary once (`cargo build -p zim` → `target/debug/zim`) and runs that same binary for every peer — **not** `cargo run`, and **not** an installed `~/.cargo/bin/zim`. Peers are isolated purely by `ZIM_HOME`.

Nodes are defined in `confit.toml`'s `[dev.nodes]`. The key is the peer's nick (`alice`, `bob`), its data dir (`data/<nick>/`), its tmux pane label, and the name of the generated shell function; the value is its daemon port, resolved per worktree (next section).

```toml
[ports.services]
alice = 10
bob   = 20

[dev.nodes]
alice = "{ports.services.alice}"
bob   = "{ports.services.bob}"
```

### Ports and several worktrees at once

`bin/dev` needs [confit](https://confit.krondor.org) (a required tool, like cargo; `bin/dev` exits with the install one-liner if it's missing). At startup it resolves `[env.dev]` from `confit.toml`, which gives this worktree its own ports and names, so several jig worktrees (plus `main`) can each run `./bin/dev --hub` at the same time:

| Resource | Source | `main` (slot 0) | worktree in slot N |
| -- | -- | -- | -- |
| daemon ports | `[dev.nodes]` → `ports.services.<nick>` lane | alice 17110, bob 17120 | 17110+N, 17120+N |
| hub port | `ports.services.hub` | 17190 | 17190+N |
| tmux session | `ports.slug` | `zim-dev` | `zim-dev-<slug>` |
| minio bucket | `ports.slug` | `zim-blobs` | `zim-blobs-<slug>` (capped at 63 chars) |
| minio ports | `ports.infra.*` | 17180 / 17181 | same: one container for everyone |

confit hands out slots per clone: `main` always gets 0, any other branch the lowest free 1–9. The ledger lives at `<git-common-dir>/confit/ports.toml`, so every worktree sees it, and entries for removed worktrees drop off on the next resolve. That caps you at 9 non-`main` worktrees running at once. `./bin/dev ports` prints this worktree's slot, ports, tmux session, hub URL, and bucket; `confit validate` checks the layout (lanes 10 apart, no duplicate ports, nothing already bound on this host).

What each worktree keeps to itself:

- **Daemons and hub** bind their own ports. `./bin/dev kill --force` only frees *this* worktree's listening ports, so it never touches another worktree's processes.
- **Data** is already per worktree (`data/` lives in the checkout), so identities and hub DBs never mix.
- **Buckets.** `hub up` creates the worktree's bucket (`./bin/minio bucket <name>`) and points the hub at it. Each hub keeps its own blob index and may delete objects, so hubs never share a bucket.
- **Browser sessions.** A loopback hub names its session cookie `session-<port>` (production keeps `session`). Browsers scope cookies by host and ignore the port, so with one shared name, signing into one worktree's hub would log you out of another's.

To add a node: add a `ports.services.<nick>` lane (10 from the others) and a `<nick> = "{ports.services.<nick>}"` line under `[dev.nodes]`, both in `confit.toml`. `bin/dev` reads the section once with `confit show dev.nodes` (`nick=port` lines); `zim-e2e` reads only its keys, as plain TOML. iroh endpoints already bind random ports and need no setup. `make e2e` doesn't use confit: it picks free ports at boot.

### Commands

```bash
./bin/dev                       # = run; build + start daemons in tmux (attaches)
./bin/dev run -b|--background   # start detached
./bin/dev run --fuse            # build daemons with the `fuse` feature (zim mount)
./bin/dev run --hub             # full stack: daemons + hub + fixtures + enroll
./bin/dev --hub                 # shorthand for `run --hub`
./bin/dev status                # which daemons answer /_status/livez
./bin/dev ports                 # this worktree's slot, ports, tmux session, bucket
./bin/dev cli <nick> <args...>  # run `zim` against one node (sets its ZIM_HOME)
./bin/dev shell                 # emit `alice`/`bob` shell functions (see below)
./bin/dev logs <nick>           # dump that node's tmux pane
./bin/dev seed                  # create vaults + cross-shares (daemon-only)
./bin/dev hub [up|enroll|did|down]
./bin/dev clean                 # rm -rf each node's data dir
./bin/dev kill [-f|--force]     # kill the tmux session; -f also frees this worktree's ports
```

`make dev` is `./bin/dev --hub` with FUSE on: the whole stack. For anything finer (daemons only, status, a node's CLI), call `./bin/dev` directly.

`make e2e` runs the `zim-e2e` crate: a hermetic one-shot verdict — it spawns its own daemons on free ports picked at boot (bind `127.0.0.1:0`, read the port, release it), with fresh homes under `data/e2e/`, so it never touches the interactive dev env and runs in several worktrees at once, wires peers with direct NodeAddrs (`/api/v0/peers/{addr,introduce}`, no DHT), applies `bin/dev_/fixtures.toml` through the real CLI, and polls cross-node convergence to a deadline (`--deadline`, default 60s). Its last stage boots a hub (`zim-hub` built with `dev-login`, dev-trust sign-in, filesystem blob store) and a third daemon, mallory, and runs the "web key resolves and corrects a bad head" story through `zim_api::hub::web_key`, the client the browser SDK uses. `--keep` leaves the throwaway env running; `--skip-fuse` forces the FUSE block off. Exit code is the verdict. The harness is a crate (not a script) so the hub repo can reuse it against released `zim-cli` binaries after the split.

### Per-peer shells

`./bin/dev shell` prints one function per node that wraps the binary with the right `ZIM_HOME`:

```bash
eval "$(./bin/dev shell)"
alice vault list
bob vault cat demo /readme.md
```

### Tmux layout

The session (`zim-dev` on `main`, `zim-dev-<slug>` in other worktrees; see `./bin/dev ports`) has:

- **Window 0 `nodes`** — one **pane per node**, each running `zim daemon run --port <port>` with `ZIM_HOME=data/<nick>`.
- **Window 1 `cli`** — one **pane per node**, each with `ZIM_HOME` pinned (so a bare `zim …` targets that peer) and the `alice`/`bob` functions sourced (so you can reach the others). A header line names the pane's peer.
- **Window `hub`** — added by `hub up` / `--hub`; runs `zim-hub`.

```bash
Ctrl+b 0/1          # switch windows
Ctrl+b ↑/↓          # switch panes
Ctrl+b [            # scroll mode (q to exit)
Ctrl+b d            # detach (session keeps running)
./bin/dev attach    # = tmux attach -t <this worktree's session>
./bin/dev kill      # = tmux kill-session -t <this worktree's session>
```

### Seeding fixtures (`./bin/dev seed`)

Daemon-only (no docker/hub). Cross-adds every peer to every other's address book, then the owner (`alice`) creates `demo` + `notes` vaults with content and shares `demo` with the other peers. Idempotent. Verify sync propagated:

```bash
./bin/dev cli bob vault list
./bin/dev cli bob vault cat demo /readme.md
```

P2P discovery takes a few seconds; the seed step waits for dialability before sharing, and re-running picks up anything that hadn't converged.

## Hub in dev (`./bin/dev hub`)

The hub embeds a peer (`zim::ServiceState`) and serves the web mirror. In dev it needs a container runtime, docker or podman, for the S3 blob store (via `bin/minio`).

```bash
./bin/dev hub up       # minio + web SPA build + zim-hub in the `hub` tmux window
./bin/dev hub enroll   # seed the hub user + enroll all dev daemons (see below)
./bin/dev hub did      # print the hub's did:web (off /.well-known/did.json)
./bin/dev hub down     # kill the hub window
```

**The web UI** is two crates, each its own cargo workspace, so the root `cargo` commands don't cover them. `crates/zim-web` is the vault UI as a library (tree, editor, history, palette); it reaches vaults only through its `backend::Backend` trait, read from Yew context, and never links a host's SDK. `crates/zim-hub/web` is the hub's app, built for `wasm32` by Trunk (`make build-web`): sign-in, the web-key gate, settings, devices and admin, plus `HubBackend`, which implements `Backend` over the SDK (`WasmFs`/`WasmVersion`). Lint each with `cargo clippy --target wasm32-unknown-unknown -- -D warnings` from its directory; `cargo test --lib` in `crates/zim-web` runs natively. The vault page holds a `backend::VaultBackend`, the open vault shared by user actions, autosave and the follow loop. Backends speak domain types (`VaultId`, and `zim-core`'s `VaultInfo` and `VersionSummary`; listings as `(name, EntryKind)` pairs), never JSON. Listings become `backend::Row`s through one `rows()`, the single directories-first order. The page owns saving: editors emit text changes, and the page batches them into one write at most every 30s (the first unsaved edit arms the timer), one write at a time, flushing early on file switch, History, vault switch, tab hide, tab close (with a leave-site prompt while a draft is still unwritten), and Cmd/Ctrl+S. Cmd/Ctrl+K (or the header's search button) opens the command palette (`pages/vault_palette.rs`): one list of every file in the vault (walked via `backend.ls`) and the page's actions, filtered by `fuzzy.rs`'s subsequence scorer; choosing runs the same callbacks as the tree and header. Renaming goes through one move routine (`move_path` in `pages/vault.rs`, shared with drag & drop): the open note's title is an inline field (Enter or blur renames, Escape reverts, the extension is kept), and the tree's context menu and the palette offer "Rename" too. `rename.rs` (lib side) checks the typed name and works out where the open file lands when it, or a folder above it, moves. Touch browsers don't fire `contextmenu` (iOS never does), so the tree opens the same menu on a long-press: `long_press.rs` (lib side) is the hold/drift/cancel state machine, `components/long_press.rs` wires it to touch events, and `pages/vault_tree.rs` finds the row from its `data-path`. On touch screens (`pointer: coarse`) rows aren't draggable, so the hold is never a drag.

**The `.md` editor.** `.md` notes open in Milkdown (Crepe, WYSIWYG, `pages/markdown_editor.rs`); every other text file stays a textarea. Both honor the same contract (`EditorProps`: the file + `on_change`). The Crepe bundle is a vendored static asset (`crates/zim-hub/static/milkdown/`: `milkdown.js`, `milkdown.css`, KaTeX woff2 fonts), imported dynamically on the first `.md` open so the SPA's initial load doesn't carry it; it runs under the existing CSP (no `unsafe-eval`). Rebuild it with `crates/zim-web/vendor/milkdown/build.sh` (node + npm; Crepe and esbuild are pinned in its `package.json`) and commit the output. Milkdown re-serializes markdown on load (list markers, escaping), so `getMarkdown()` right after mount is the baseline and `on_change` fires only for text that differs from it (`markdown::is_edit`); opening a note never autosaves. If you hand-write markdown in a non-canonical style, the first real edit will normalize the whole file to Milkdown's style. Milkdown has no frontmatter support, so a leading YAML block (a `---` line on line 1 up to the next `---` line; `markdown::split_frontmatter`) is split off first and edited as plain text in a textarea above the body; every edit emits the rejoined full note (`join_frontmatter`, byte for byte), and YAML edits never pass through Milkdown.

**Login.** The hub's login providers are a list in `ZIM_HUB_AUTH` (unset means `google`). Sign-in is separate from the wasm app: the hub only serves the app to signed-in, approved users and sends everyone else to the server-rendered `/auth/login` (or `/auth/pending`), a chooser with one button per enabled provider (even if there's only one) that returns you to the page you asked for (`?next=`, carried through Google's round trip in the OAuth `state` param). `hub up` builds with `--features dev-login` and defaults the list to `dev-trust`: open the hub URL from `./bin/dev ports` (`http://127.0.0.1:17190` on `main`), type any email, and you're signed in as an admin. No Google account, OAuth client, or credential store needed. Type `$ZIM_DEV_SEED_EMAIL` (default `dev@example.com`) to land on the account `hub enroll` seeds. Accounts are bound to the provider that created them and never linked, so the seeded (dev-trust) account can't be signed into through Google, and an email first used with Google can't be signed into through dev-trust. Browser page loads on any other hostname (e.g. `localhost:17190`) are redirected to `HOST_NAME` (`127.0.0.1:17190`): the hub's `did:web` identity is fixed at startup and the browser builds DIDs from the address bar, so the two must agree. Dev-trust is refused unless `HOST_NAME` is loopback or a `.local` (mDNS) name, and builds without the feature (release/Docker) refuse to start if it's listed. To exercise real Google OAuth too, list both; the sign-in page then offers both:

```bash
ZIM_HUB_AUTH=dev-trust,google GOOGLE_O_AUTH_CLIENT_ID=… GOOGLE_O_AUTH_CLIENT_SECRET=… ./bin/dev hub up
```

Every provider mints sessions through the same code (`http/auth/session.rs`); only who asserts the email differs.

The server-rendered `/auth/*` pages (sign-in chooser, dev login, pending, device approval) are askama templates in `crates/zim-hub/templates/auth/`. Each extends `base.html`, which mirrors the SPA's onboarding shell so both share `style.css`. Add new hub pages there; askama autoescapes, so don't hand-build HTML with `format!`.

**Hub coupling is opt-in.** All hub commands live under `zim hub` (`zim hub login`, `zim hub peers sync`, `zim hub peers ls`). A daemon that only syncs with your own devices over p2p never needs any of them — the base `zim peers add|list|rm|ping` manage the address book directly with no hub involved. The hub is, at this point, mostly device management: it tracks your account's device roster (a `did:web` document at `/u/<user>/did.json`, one verification method per enrolled key), and `zim hub peers sync` folds that roster into the local `peers.toml` so all your devices know each other without manual cross-adds.

**Device-code approval.** `zim hub login` prints the hub's `verification_url`, `/auth/device?code=…`: a server-rendered page (`http/auth/device.rs`), not part of the wasm app, so approving a daemon never asks for a web key or passphrase. Signed-out visitors go through `/auth/login?next=…` and come back. Approve POSTs `/auth/device/approve` (a same-origin form; the `SameSite=Lax` session cookie keeps other sites from submitting it), and the daemon's next signed poll enrolls it. The daemon side is a library flow (`zim::hub::login`: `start` → `PendingLogin::complete`, wire types in `zim_api::hub::auth::device_code`, shared with the hub handler) that never prints, so a desktop app sharing `$ZIM_HOME` can drive the same login with its own UI; the CLI op only renders the pairing instructions between the two calls. `/device?code=…`, the URL older hubs minted, redirects to `/auth/device`. To try it by hand against the dev hub: `./bin/dev cli alice hub login --hub <hub url>` and open the printed link.

**Enrollment without the device-code dance.** A daemon normally pairs via `zim hub login` (browser device-code approval). For dev, `hub enroll` skips that: it calls the `zim-hub-devseed` binary to write the rows a successful login would have produced directly into the hub DB (`$ZIM_HUB_HOME/state/hub.db`):

- one admin+authorized `User` for `$ZIM_DEV_SEED_EMAIL`
- one `Daemon`-kind `UserPeer` row per dev node (keyed by its `zim id` pubkey)

then writes a `hub-session.json` into each node's home and runs `zim hub peers sync` on it, so the daemons' address books federate off the hub roster — the same path a real login would take. It does **not** mint a browser web key — that's a browser-resident keypair you still onboard manually in the web UI (the workspace gates on it). Run the seeder standalone too:

```bash
ZIM_HUB_HOME=data/zim-hub ZIM_DEV_SEED_EMAIL=dev@example.com \
  ./target/debug/zim-hub-devseed alice=<pubkey-hex>,<kem-key> bob=<pubkey-hex>,<kem-key>
```

Each argument is `[LABEL=]PUBKEY,KEMKEY[,web]`. The KEM key is the device's signed X-Wing key as `/_status/identity` reports it (`kem_key`). A trailing `,web` enrolls the key as the account's web key instead of a daemon; `make e2e` uses that to give its web-key actor an account without a browser.

**The hub schema is a clean slate.** The migrations are one `CREATE TABLE` per table with no upgrade path from earlier layouts, and manifests moved to format version 2. A hub database or daemon home from before that does not open: run `make dev-clean` (wipes `./data` and the minio bucket) and re-seed.

**Dev-only peer wiring.** A hub built with `dev-login` serves `GET /_dev/peer/addr` (its iroh node id and direct addresses) and `POST /_dev/peer/introduce` (`{node_id, direct_addresses}`), so `zim-e2e` can connect daemons and the hub over loopback without discovery. They do not exist in a release build.

**One-shot.** `./bin/dev --hub` runs the whole sequence: start daemons → wait for them → `hub up` → wait for the hub → `seed` (p2p cross-add, so alice & bob know each other even without the hub) → `hub enroll` (hub rows + `hub peers sync`), then drops you in tmux. Finish by signing into the web view as the seed email and minting your web key.

### S3 blob store (RustFS, MinIO-compatible)

```bash
./bin/minio up             # container `zim-minio`, API :17180, console :17181 (confit `ports.infra`)
./bin/minio bucket <name>  # create a bucket (`hub up` makes this worktree's)
./bin/minio ls [bucket]    # objects a hub has mirrored (default `zim-blobs`, main's bucket)
./bin/minio down
./bin/minio status
```

Runs `docker.io/rustfs/rustfs` (MinIO pulled its public images; RustFS speaks the same S3 API on the same ports). Credentials `minioadmin:minioadmin`. One container serves every worktree; each worktree's hub gets its own bucket (`zim-blobs` on `main`, `zim-blobs-<slug>` elsewhere). Works with podman or docker: prefers whichever is running, podman first; force with `ZIM_CONTAINER_RUNTIME`. Bucket setup is a SigV4 `curl` from the host, so nothing is exec'd inside the container.

## iOS app (`crates/zim-ios`)

A Tauri 2 shell that loads the hub in a webview — a hosted device like the
browser tab, same Google sign-in and passphrase-unlocked browser key. It is
its own Cargo workspace (excluded from the root `cargo build`) and needs Xcode
plus `rustup target add aarch64-apple-ios-sim` and `cargo install tauri-cli`.

```bash
make ios                                  # this worktree's hub + the app in the simulator
make ios SIM="iPhone Air"                 # another simulator (xcrun simctl list devices)
```

`make ios` starts the hub (`make hub`) if it isn't running and points the
app at it. iOS builds are large (~10GB); set `CARGO_TARGET_DIR` to a
directory you can delete.

**On a phone (sideloading).** Install Zim Dev once, then point any worktree at
it. `make dev IPA=1` (or `make hub IPA=1`) builds `~/Downloads/Zim-dev.ipa`
and starts the stack in LAN mode; install the IPA with SideStore/iloader.
LAN mode (`LAN=1`, or `./bin/dev hub up --lan`) serves the hub on one fixed
port for every worktree (`LAN_HUB_PORT`, 17189, in `confit.toml`'s infra band)
on every interface, as this Mac's Bonjour name: `http://<localhostname>.local:17189`
is the hub's public URL *and* its `did:web` (the app derives the hub's DID from
the address it loads, so the two must agree). That address is what the dev IPA
has baked in, so the same install reaches whichever worktree is serving — one
at a time; a second LAN hub refuses to start. Users, keys and shares embed the
DID, so a dev env is LAN or not for its lifetime: `data/.lan` marks it (later
`make hub` / `hub enroll` stay on the LAN port), and switching needs
`make dev-clean`. iOS asks once for Local Network access. Anyone on the same
network can reach the dev-trust login while it's on. Dev IPAs ("Zim Dev",
`org.krondor.zim.dev`, amber `AppIcon-Dev` icon) install beside the release app
and are Web-Inspector-enabled: Safari → Develop → your iPhone → Zim Dev shows
the webview's console and network. Reinstall only when the app shell
(`crates/zim-ios`) changes: the app loads the SPA from the hub, so web changes
need only a reload; `make ios-ipa-dev` rebuilds just the IPA.

`make ios-ipa` (`VERSION=…`) builds an unsigned `target/ios/Zim.ipa` for
SideStore/AltStore against the production hub (what releases ship; `HUB_URL=…`
picks another hub; the version defaults to `crates/zim-ios/Cargo.toml`'s). The app has its own release train (its own release-plz PR, `zim-ios-v*` tags): see `docs/devops/release.md`. `bin/ios-ipa` drives
`cargo tauri ios build` through an `xcodebuild` shim that turns signing off,
then zips the archive's `Zim.app` — the signed export step is expected to
fail and is ignored.

The hub URL comes from `plugins.zim-hub.url`; default is the production hub
in release builds and `http://127.0.0.1:17190` in debug. The simulator shares
the host's loopback, so a local hub works; debug sign-in goes through the
dev-trust form in the system sheet, exercising the same handoff as Google.
Tap "Sign in" in the app, finish in the sheet, and the webview lands on the
passphrase unlock screen.

Checks for the crate (not in CI): from `crates/zim-ios`, `cargo clippy -- -D
warnings`, `cargo fmt -- --check`, `cargo test`.

Physical device: set `bundle.iOS.developmentTeam` in `tauri.conf.json` (or
`APPLE_DEVELOPMENT_TEAM`) to your Apple team id, keep bundle id
`org.krondor.zim` (or change `identifier`), and let Xcode provision it. No
signing is configured in the repo.

## FUSE mounting

FUSE is always on under `make dev`; with `./bin/dev` directly it's opt-in. `./bin/dev run --fuse` (or `export ZIM_DEV_FUSE=1`) builds the daemon with the `fuse` feature so `zim mount` works; without it the daemons build plain and `zim mount` 404s. The flag errors loudly if FUSE is not installed (install macFUSE on macOS, `fuse3` on Linux).

FUSE correctness is exercised by the fixture system: `./bin/dev seed` (or `./bin/dev fixtures apply`) runs the declarative `fuse_*` fixtures in `bin/dev_/fixtures.toml` — mount, read/write/mv/rm through the mountpoint, each write cross-checked against the vault via `vault_read` — and auto-skips them when FUSE is unavailable (`./bin/dev fuse-check` reports which). Fixture failures are real failures; skips are not.

## Inspecting node state

Each node's home (`data/<nick>/`) holds everything for that peer:

```
data/alice/
├── config.toml      # api_port (seeded by bin/dev)
├── identity.key     # Ed25519 secret, hex
├── log.sqlite       # SqliteVaultLog — every known vault head
├── peers.toml       # address book (TomlPeerStore)
├── blobs/           # content store
├── daemon.lock      # held while the daemon runs; {pid, api_port, started_at}
└── state/daemon.log
```

Inspect the vault log directly:

```bash
sqlite3 data/alice/log.sqlite '.tables'
sqlite3 data/alice/log.sqlite 'SELECT * FROM vault_log ORDER BY height DESC LIMIT 10;'
```

The hub's app state (users, devices, escrow) is separate, at `data/zim-hub/state/hub.db`.

## Checking the SPA on a phone

The hub SPA has one narrow-screen breakpoint: `@media (max-width: 700px)` at the end of `crates/zim-hub/static/style.css`. Everything above it is the desktop layout and must not change. Below it the vault page is list → detail: the tree fills the screen until a file opens, then the editor does, with a back arrow in the header (state in `VaultTree`, class `editor-layout--detail`; the pure rule is `nav::shows_detail`). History is nested pages the same way: the version list, then that version's folder (`history-layout--folder`), then the file viewer (`editor-layout--detail`), the header arrow stepping back one page and the banner's "Back to live" leaving History from any of them (the pure rule is `nav::HistoryPage`; `HistoryView` hands the header its back step through `on_nav`). Safe-area insets (`viewport-fit=cover` in `index.html`) keep the header and bottom docks clear of the notch and home indicator.

To check it without a device, run `make hub`, open the hub URL in Chrome DevTools device mode (iPhone, 390×844, touch), and walk: gate → workspace → vault tree → open a `.md` note → type → back → History → a version → a file → back → back. Or drive headless Chrome with the same emulation (390×844, DPR 3, `isMobile`, iPhone user agent). Compare against a 1440px-wide screenshot to confirm desktop is unchanged.

Icons are inline SVG (`components/icon.rs`, `layouts::menu_icon`), never text glyphs: iOS system fonts lack ☰ ⓘ ⧉ and render a missing-glyph box.

## Cleanup

```bash
./bin/dev clean        # remove each node's data dir
./bin/dev kill         # kill the tmux session
./bin/dev kill --force # also kill orphaned processes on dev ports
make dev-kill          # kill the session + free its ports
make dev-clean         # dev-kill + wipe dev data (./data) + minio
make rust-clean        # cargo clean
make clean             # everything: dev-clean + rust-clean + site build artifacts
```
