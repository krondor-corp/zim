---
description: Run end-to-end dev environment tests (fixtures, cross-node sync, FUSE, hub/web)
allowed-tools:
  - Bash(./bin/dev)
  - Bash(./bin/dev *)
  - Bash(./bin/minio *)
  - Bash(curl *)
  - Bash(confit *)
  - Bash(tmux capture-pane *)
  - Bash(tmux has-session *)
  - Bash(tmux list-windows *)
  - Bash(sleep *)
  - Bash(echo *)
  - Read
  - Grep
  - Glob
---

Run end-to-end tests of the dev environment to verify fixtures, cross-node
sync, FUSE, and (optionally) web↔local sync through the hub. See
`docs/dx/local.md` for the full `bin/dev` reference.

Dev nodes are **`alice`** and **`bob`** (from `confit.toml` `[dev.nodes]`), each a
`zim` daemon with its own `$ZIM_HOME` under `data/<nick>/`.

**Ports are per worktree, never hardcoded.** `bin/dev` needs
[confit](https://confit.krondor.org) >= 0.5 (it exits with the install
one-liner if missing) and resolves this worktree's slot from `confit.toml`.
Run `./bin/dev ports` first and use the ports, hub URL, tmux session, and
minio bucket it prints wherever this skill says `<alice port>`, `<hub url>`,
`<session>`, or `<bucket>`. Other worktrees may be running their own dev
envs at the same time; only touch this worktree's (`./bin/dev kill --force`
is already scoped to it).

**Expected end state is documented in `bin/dev_/fixtures.toml`** — see the
"EXPECTED END STATE" comment at the end of that file for what to verify.

## IMPORTANT: Sync Timing

**Be patient with sync.** P2P discovery and sync take time in local dev:
- "No addressing information available" is **transient** (discovery in
  progress), not a failure.
- Cross-node reads may lag the fixture apply by seconds to ~a minute; the
  reconcile sweep re-announces, so re-check before declaring failure.
- For web↔local: daemon address books settle via `zim hub peers sync` (run by
  `./bin/dev hub enroll`), NOT instantly at login. If web↔local looks stuck,
  re-run enroll and wait.

**Sharing needs pairing.** A daemon is shared with as a contact, by nick,
and a contact always holds the peer's signed KEM key. `./bin/dev seed` and
`make e2e` introduce the nodes to each other first and then pair them with
`peers add`, which pings the peer for that key. Adding a peer by hand while
it is down is refused: run `peers add` once it is up (or pass `--kem-key`)
before `vault shares add`; a bare `did:key` that is not a contact is refused.

## E2E Test Flow (Track A — local p2p, no docker)

**Fast path: `make e2e`** runs the `zim-e2e` crate: a hermetic one-shot
with a PASS/FAIL exit code — its own daemons on free ports picked at boot
(fresh homes under `data/e2e/`; the interactive env and other worktrees'
runs are untouched), fixtures
through the real CLI, and poll-based cross-node verification (peers
cross-introduced directly, so no DHT wait). Its last stages boot a real
hub (`zim-hub --features dev-login`, built by `make e2e`; filesystem blob
store, no docker) and runs the "web key resolves and corrects a bad head"
story: a third daemon, `mallory`, is removed from a vault and pushes a
stale fork plus an unreadable head; a web key driven through the same
client the browser uses (`zim_api::hub::web_key`) must reject both, read
alice's head, and prune (see `crates/zim-e2e/src/bad_head.rs`). The same
hub then runs the enroll-time share wizard story: carol's web key makes a
vault alone, her laptop (the `bob` daemon) enrolls afterwards, the wizard's
decisions (`zim_wasm::device_share`) make it a member, and the laptop must
adopt the vault and read what was written before it joined (see
`crates/zim-e2e/src/enroll_share.rs`). Use the manual steps below
when you need to inspect intermediate state in the *interactive* env;
the checks are the same.


0. `./bin/dev ports` — note this worktree's ports and session
1. `./bin/dev kill --force && ./bin/dev clean` — clean start
2. `ZIM_DEV_FUSE=1 ./bin/dev run -b` — start nodes (FUSE feature on)
3. Wait for health: `./bin/dev status` (or poll
   `curl -sf http://127.0.0.1:<alice port>/_status/livez`)
4. **FUSE detection**: `./bin/dev fuse-check` — reports whether FUSE fixtures
   will run
5. Apply fixtures: `ZIM_DEV_FUSE=1 ./bin/dev seed` — peer plumbing, then every
   declarative fixture in `bin/dev_/fixtures.toml` (vaults, files, shares,
   mv, FUSE ops). **Any `FAILED` line here is a real failure.**
6. Verify on alice: `./bin/dev cli alice vault list`,
   `./bin/dev cli alice vault cat demo /guide.md`
7. **Wait for sync**, then verify on bob:
   - `./bin/dev cli bob vault list` → includes the shared vault as
     `vault-<first 8 hex of its id>` (names are local labels and are not
     shared). Rename it so the commands below work:
     `./bin/dev cli bob vault rename vault-<id8> demo`
   - `./bin/dev cli bob vault cat demo /readme.md` → alice's content
8. Round-trip the other way:
   - `echo "hi from bob" | ./bin/dev cli bob vault add demo /b.md`
   - `./bin/dev cli alice vault cat demo /b.md`
9. Check for **real** errors: `./bin/dev logs alice` / `./bin/dev logs bob`
   (ignore transient "No addressing information").

## FUSE Filesystem Tests

FUSE operations run automatically inside the fixture apply (step 5) as
declarative fixture types in `fixtures.toml`:

- `mount` / `mount_verify` / `unmount` — lifecycle
- `fuse_ls`, `fuse_read`, `fuse_write`, `fuse_mv`, `fuse_mv_in`,
  `fuse_mv_out`, `fuse_rm` — filesystem ops through the mountpoint
- `fuse_atomic_save` — vim-style `:w` burst (probe file, backup rename,
  create + write, cleanup) that must land as the full content
- `vault_read` — cross-checks a FUSE write landed in the encrypted vault
  (API↔FUSE coherence). With `requires = "fuse"` it retries for a few
  seconds: mounts commit a write burst once quiet, not per syscall

**Availability needs both** (a) the platform lib (`/Library/Filesystems/macfuse.fs`
on macOS, `/dev/fuse` on Linux) and (b) a daemon built with the fuse feature
(`_status/version` → `build_features`). `./bin/dev fuse-check` reports both.

**Reporting rules:**
- FUSE unavailable → fixtures auto-skip → report "FUSE tests skipped (not
  available)" — **NOT a failure**
- FUSE available but a fixture fails → **IS a failure**
- The report must state whether FUSE fixtures ran or were skipped

## Track B — full stack: web↔local sync (needs docker or podman)

10. One-shot bring-up: `ZIM_DEV_FUSE=1 ./bin/dev --hub`
    (daemons → hub up [minio + dev-trust login] → seed/fixtures →
    `hub enroll`). Step-by-step equivalent: `run -b`, `hub up`, `seed`,
    `hub enroll`.
11. Confirm enrollment settled: `./bin/dev cli alice hub peers ls` — the
    account roster lists the daemons (and web key once minted), `✓ in book`.
12. Browser (manual): open `<hub url>` — the dev login form
    (no Google account needed) — type the seed email (`$ZIM_DEV_SEED_EMAIL`,
    default `dev@example.com`), mint the web key, open the vault tree —
    seeded vaults should appear.
    Optional device-code check: `./bin/dev cli alice hub login --hub <hub url>`,
    open the printed `/auth/device?code=…` link signed out → sign in →
    the approval page (no web-key prompt) → Approve → the CLI enrolls.
13. **web → local**: edit a file in the browser tree, then
    `./bin/dev cli alice vault cat <vault> /<file>` — the hub announces the
    head to member daemons over iroh.
14. **local → web**: `echo hi | ./bin/dev cli alice vault add demo /from-alice.md`,
    refresh the tree. (Stuck? `./bin/dev cli alice hub peers sync`, wait.)
15. Verify blobs in minio: `./bin/minio status`, then
    `./bin/minio ls <bucket>` (signed `curl` from the host — same under
    docker and podman; one shared container `zim-minio`, one bucket per
    worktree: `zim-blobs` on main, `zim-blobs-<slug>` elsewhere).

## Report Format

```
## E2E Test Results

### Node Health
- alice: [up/down]
- bob:   [up/down]

### Fixtures (./bin/dev seed)
- Applied cleanly: [yes/no — list any FAILED lines]
- FUSE fixtures: [ran/skipped — not available]

### Cross-Node Sync
- bob sees `demo`: [yes/no]
- bob reads alice's /readme.md: [yes/no]
- bob→alice round-trip (/b.md): [pass/fail]

### Web↔Local Sync (Track B — if run)
- Hub up (<hub url>): [yes/no/skipped]
- Enrollment settled (`hub peers ls` roster ✓): [yes/no]
- Web signed in + web key minted: [yes/no/manual]
- web→local: [pass/fail/skipped]
- local→web: [pass/fail/skipped]
- Blobs in minio (<bucket>): [yes/no]

### Errors
[REAL errors only — NOT transient "No addressing information available"]

### Summary
[PASS/FAIL] — [description]
```
