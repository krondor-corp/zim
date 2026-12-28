---
title: Install
order: 3
---

## Supported platforms

Prebuilt binaries:

| Platform | Standard | FUSE mounts |
|----------|----------|-------------|
| macOS (Apple Silicon) | ✓ | ✓ (requires [macFUSE](https://macfuse.github.io/)) |
| Linux (x86_64) | ✓ | ✓ (requires fuse3) |

Anything else (Linux ARM, Intel Macs, WSL2): build from source below.

## Install

One line, latest release:

```bash
curl -fsSL https://raw.githubusercontent.com/krondor-corp/zim/main/install.sh | sh
```

Variants:

```bash
# with FUSE mount support
curl -fsSL https://raw.githubusercontent.com/krondor-corp/zim/main/install.sh | sh -s -- --fuse

# a specific version
curl -fsSL https://raw.githubusercontent.com/krondor-corp/zim/main/install.sh | sh -s -- --version 0.1.0
```

The script installs to `~/.local/bin` (override with `ZIM_INSTALL_DIR`) and tells you if that's missing from your `PATH`.

### FUSE variant

The `-fuse` builds let you mount vaults as regular folders (`zim mount`). They need the platform FUSE library installed first:

- **macOS** — [macFUSE](https://macfuse.github.io/)
- **Linux (Debian/Ubuntu)** — `sudo apt install fuse3`
- **Linux (Fedora)** — `sudo dnf install fuse3`

Everything except `zim mount` works identically in the standard build.

### From source

Needs a Rust toolchain ([rustup.rs](https://rustup.rs)) and a C compiler
(Xcode command line tools on macOS, `build-essential` on Debian/Ubuntu):

```bash
cargo install --locked zim-cli --features hub

# with FUSE support too (needs macFUSE on macOS; pure Rust on Linux, fuse3 at runtime)
cargo install --locked zim-cli --features hub,fuse
```

The `hub` feature compiles the `zim hub …` commands (enrolling with a
hub, device management) — the prebuilt binaries include it.

### Verify

```bash
zim version
```

## Updates

The CLI updates itself from GitHub releases:

```bash
zim update --check   # report what's available
zim update           # download, swap the binary, restart the daemon service if installed
```

What it downloads is checked against the release's `checksums.txt`, and nothing is replaced if it doesn't match.

## Run the daemon as a service

The daemon manages its own OS service registration — no unit files to write:

```bash
zim daemon service install    # register with launchd (macOS) / systemd (Linux) and start it
zim daemon service status
```

`install` starts the daemon and keeps it starting on login; pass `--no-autostart` to register without starting, then `zim daemon service start` when you want it. The service manager restarts the daemon if it crashes, but not after you stop it.

```bash
zim daemon service restart    # stop, wait for it to drain, start again
zim daemon service stop       # stop until the next start (or login)
zim daemon service uninstall  # unregister entirely
```

Logs: `zim daemon logs`.

If `stop` reports the daemon was registered with KeepAlive, it was installed by an older `zim` that launchd always respawns — run `zim daemon service install` again to re-register it.

To run it in the foreground instead (debugging, containers):

```bash
zim daemon run
```

The daemon listens on `127.0.0.1:17171` — loopback only. Override the port in `config.toml` (`api_port`) or with `zim daemon run --port`.

## Desktop app

The desktop app is a window onto the daemon running on your machine: browse,
edit, publish and mount your vaults without the terminal. It doesn't include a
daemon of its own, so install the CLI and start the daemon as a service
first (above).

Download the latest:

- **[macOS (Apple Silicon)](https://github.com/krondor-corp/zim/releases/latest/download/zim-desktop_aarch64.dmg)**: open the `.dmg` and drag zim to Applications
- **[Linux (.deb)](https://github.com/krondor-corp/zim/releases/latest/download/zim-desktop_amd64.deb)**: `sudo apt install ./zim-desktop_amd64.deb`
- **[Linux (.AppImage)](https://github.com/krondor-corp/zim/releases/latest/download/zim-desktop_amd64.AppImage)**: `chmod +x` it, then run it

Or from the terminal:

```bash
curl -fLO https://github.com/krondor-corp/zim/releases/latest/download/zim-desktop_aarch64.dmg
```

Older versions are on the [releases page](https://github.com/krondor-corp/zim/releases).

The macOS app isn't signed by Apple yet, so macOS says it "is damaged and
can't be opened". Drag it to Applications, then clear the quarantine flag
once:

```bash
xattr -cr /Applications/zim.app
```

Keep the app and the CLI on the same release. The app checks the daemon's
version when it starts and tells you if the two don't match. `zim update`
updates the CLI only, so download the matching app again after updating.

## Troubleshooting

**`command not found: zim`** — add the install dir to your `PATH`:

```bash
export PATH="$HOME/.local/bin:$PATH"
```

**Daemon won't start / port in use** — something else holds `17171`. Change `api_port` in `~/.config/zim/config.toml`, or find the squatter: `lsof -i :17171`.

**FUSE mount fails** — make sure the platform library is present (macFUSE on macOS, `fuse3` on Linux) *and* you installed a `--fuse` build: `zim version` should say so, and `zim mount add` will tell you when support isn't compiled in.

**Fresh start** — your data lives in `~/.config/zim` (or `$ZIM_HOME`). Stop the daemon, move that directory aside, and `zim init` again. `identity.key` in that directory is your device identity — back it up before deleting anything.
