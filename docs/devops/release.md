# Release Process

This document describes how to release new versions of the Zim crates using `cargo-smart-release`.

## Overview

We use [cargo-smart-release](https://crates.io/crates/cargo-smart-release) to:
- Automatically bump crate versions based on conventional commits
- Generate and update CHANGELOGs
- Create git tags per crate
- Keep workspace dependencies in sync

Publishing to crates.io is handled automatically by GitHub Actions when tags are pushed.

## Prerequisites

1. **Install cargo-smart-release** (if not already installed):
   ```bash
   cargo install cargo-smart-release
   ```

2. **Use conventional commits** for your changes:
   - `feat:` - New feature (minor version bump, e.g., 0.1.0 → 0.2.0)
   - `fix:` - Bug fix (patch version bump, e.g., 0.1.0 → 0.1.1)
   - `feat!:` or `BREAKING CHANGE:` - Breaking change (major version bump, e.g., 0.1.0 → 1.0.0)
   - `docs:`, `chore:`, `refactor:`, etc. - No version bump, but included in changelog

## When to Release

### Automated via Release PR (Recommended)

This is the recommended approach:

1. **Merge PRs to main** with conventional commit messages
   - The `release-pr.yml` workflow automatically runs after each merge
   - It creates/updates a PR on the `release-automation` branch
   - The PR accumulates all version bumps and changelog updates

2. **Review the Release PR**
   - Check the version bumps in `Cargo.toml` files
   - Review the `CHANGELOG.md` updates
   - Verify conventional commits are categorized correctly

3. **Merge the Release PR**
   - This pushes the git tags to the repository
   - GitHub Actions automatically publishes to crates.io via `publish-crate.yml`

4. **Manual trigger** (if needed):
   - Go to Actions → "Create Release PR" → "Run workflow"
   - Useful if the automatic workflow didn't trigger

### Manual Release (Alternative)

If you prefer to release manually from the command line:

1. **Make sure all changes are committed and pushed**
   ```bash
   git status  # Should be clean
   ```

2. **Preview what would happen** (dry-run):
   ```bash
   cargo smart-release zim-peer -v
   ```

   This shows:
   - Which versions will be bumped
   - What changelog entries will be generated
   - What git tags will be created

3. **Execute the release**:
   ```bash
   cargo smart-release zim-peer --execute --no-publish
   ```

   This will:
   - Update version numbers in all Cargo.toml files
   - Update CHANGELOGs based on commits since last release
   - Create git tags (e.g., `zim-core-v0.1.1`, `zim-core-v0.1.1`, `zim-v0.1.1`)
   - Commit the changes with message like "release"
   - Push tags and commits to GitHub
   - **Note**: It does NOT publish to crates.io (that's handled by GitHub Actions)

4. **GitHub Actions will automatically**:
   - Trigger on the new tags
   - Run tests
   - Publish updated crates to crates.io

## Flags Explained

- `--execute` - Actually perform the release (without this, it's a dry-run)
- `--no-publish` - Don't run `cargo publish` (we let GitHub Actions do that)
- `-v` - Verbose output showing what would happen
- `--allow-dirty` - Allow releasing with uncommitted changes (not recommended)
- `--update-crates-index` - Update local crates.io index first (good for accuracy)

## Releasing Individual Crates

If you only want to bump a specific crate (not the whole workspace):

```bash
# Release only zim-core
cargo smart-release zim-core --execute --no-publish

# Release only zim-core (will also bump deps if unreleased changes)
cargo smart-release zim-core --execute --no-publish
```

The tool will automatically determine which dependencies need to be updated.

## Manual Version Bumps

If you want to force a specific version bump instead of auto-detection:

```bash
# Force a minor version bump
cargo smart-release zim-peer --execute --no-publish --bump minor

# Force a patch version bump
cargo smart-release zim-peer --execute --no-publish --bump patch

# Force a major version bump
cargo smart-release zim-peer --execute --no-publish --bump major
```

## Editing Changelogs Manually

If the auto-generated changelog is empty or needs tweaking:

1. Run the release command (it will stop if changelog is empty)
2. Manually edit the CHANGELOG.md files in each crate directory
3. Re-run the release command

Or use:
```bash
cargo changelog --write zim-peer
```

## How the Automation Works

The automated release process is implemented in `.github/workflows/release-pr.yml`:

1. **Triggered on push to main** (after PR merges) or manual workflow dispatch
2. **Checks if release is needed** by running `cargo smart-release` dry-run
3. **Creates/updates release branch** (`release-automation`)
4. **Runs cargo-smart-release** with `--execute --no-publish --allow-dirty`
   - Bumps versions based on conventional commits
   - Updates CHANGELOGs
   - Creates git tags locally
5. **Opens or updates a PR** showing all changes for review
6. **On merge**: Tags are pushed, triggering `publish-crate.yml` to publish to crates.io

### Benefits of Automated Approach
- No need to manually run `cargo smart-release`
- Changes accumulate automatically after each merge
- Full audit trail via PR review
- One merge triggers the entire release process
- Can still manually trigger via GitHub Actions UI

## Troubleshooting

### "Changelog is empty"
Add more descriptive commit messages using conventional commits format, or manually edit the CHANGELOG.md files.

### "Working tree has changes"
Commit or stash your changes first. Use `--allow-dirty` only if absolutely necessary.

### "Crate already published"
The tool detects if a version is already on crates.io. You may need to bump to a higher version.

### Tags not pushing
Make sure you have push permissions to the repository. Check `git remote -v` to confirm the remote URL.

## Files

- `release.toml` - Configuration for cargo-smart-release
- `crates/*/CHANGELOG.md` - Per-crate changelogs
- `.github/workflows/release-pr.yml` - Creates automated release PRs
- `.github/workflows/publish-crate.yml` - Publishes to crates.io when tags are pushed

## Examples

### Typical Release Flow (Automated)

```bash
# 1. Make changes and use conventional commits
git commit -m "feat: add new file upload feature"

# 2. Merge to main (via PR or direct push)
git push origin main

# 3. GitHub Actions automatically creates/updates a Release PR
# Check: https://github.com/YOUR_ORG/Zim/pulls

# 4. Review the Release PR:
#    - Verify version bumps are correct
#    - Check CHANGELOG updates
#    - Ensure tags are created

# 5. Merge the Release PR
#    → Tags pushed → crates.io publish triggered automatically
```

### Manual Release (Alternative)

```bash
# 1. Check what's changed
git log --oneline

# 2. Dry-run to preview
cargo smart-release zim-peer -v

# 3. Execute if everything looks good
cargo smart-release zim-peer --execute --no-publish

# 4. Wait for GitHub Actions to publish to crates.io
# Check: https://github.com/zim/zim/actions
```

### Emergency Hotfix

```bash
# Make your fix with a conventional commit
git commit -m "fix: critical security issue in authentication"
git push origin main

# Option 1: Let automation handle it
# → Release PR will be created/updated automatically

# Option 2: Manually trigger via GitHub Actions
# Go to Actions → "Create Release PR" → "Run workflow"

# Option 3: Manual release (fastest)
cargo smart-release zim-peer --execute --no-publish --bump patch
```

## iOS app (its own train)

The iOS app is a native shell around the hub's web app, which deploys
continuously with the hub, so it is versioned and released on its own —
only when `crates/zim-ios/` changes, never with `zim-v*`. It's its own Cargo
workspace, so it gets its own train in `release-plz.yml` (jobs `release-ios`
/ `release-pr-ios`, driven by `bin/ios-release-pr`). release-plz itself can't
run it: its git-only mode opens the repository at the manifest's directory,
which must then be the repo root. Web app and hub changes reach installed
apps on reload, no new IPA. The hub has to keep serving every released shell:
the sign-in handoff (`/auth/mobile/complete`, `zim-auth://callback`) only
grows; shells lag because users update when they choose.

To release:

1. Commits touching `crates/zim-ios/` refresh a standing
   "chore(ios): release vX" PR: the version bump in `crates/zim-ios/Cargo.toml`
   (the only copy: `tauri.conf.json` has no version, so Tauri reads Cargo's)
   plus `crates/zim-ios/CHANGELOG.md`, from the conventional-commit subjects
   since the newest `zim-ios-v*` tag (feat or breaking `!` → minor, else
   patch; the first PR proposes the current version as the initial release).
   The PR lives on branch `release-ios` and is regenerated on each push.
2. Merging that PR is the release: on the squash-merge commit
   ("chore(ios): release vX (#N)") `release-ios` tags `zim-ios-v<version>`
   with `RELEASE_PAT` (so the tag triggers workflows). Nothing else tags.
   An iOS-only push (`crates/zim-ios/**`, `bin/ios-*`, `bin/sidestore-source`)
   skips CI and the hub image, and the release PR itself skips the PR IPA
   build — the tag builds the release.
3. `.github/workflows/release-ios.yml` builds the unsigned `Zim.ipa`
   (`bin/ios-ipa`), checks the tag matches the crate, creates the
   "Zim for iOS v0.2.0" release with `Zim.ipa`, `Zim.ipa.sha256` and
   `sidestore.json` (`bin/sidestore-source`), then dispatches `pages.yml`.
4. The Pages build copies the newest `zim-ios-v*` release's `sidestore.json`
   to the stable source URL users add once:

   ```
   https://zim.krondor.org/ios/sidestore.json
   ```

Re-run a release (e.g. a flaky macOS runner) from Actions → Release iOS → Run
workflow with the version; it rebuilds from the tag and re-uploads. SideStore
re-signs the IPA with the user's own Apple ID, so no signing secrets live in
CI. Pull requests touching `crates/zim-ios/`, `bin/ios-ipa`,
`bin/sidestore-source` or the workflow build the same IPA (plus source and
checksum) as a workflow artifact, `Zim-pr<N>-run<M>`, without publishing, so a
broken iOS build fails the PR, not the tag.

### TestFlight

TestFlight builds are separate from the release train and run from a
developer's Mac, not CI: `make ios-testflight` (`bin/ios-testflight`) runs a
signed `cargo tauri ios build --export-method app-store-connect` and uploads
the IPA with `xcrun altool`. It needs the team and an App Store Connect API
key (Users and Access → Integrations → Team Keys, role Admin: a lesser role
builds, then fails the export with "Cloud signing permission error"). The
make target reads them from 1Password through confit (`confit.toml`
`[env.testflight]`): one item, `APP_STORE_CONNECT`, in the `zim-release`
vault, with four fields:

| Field | Value |
|---|---|
| `team_id` | the 10-character team id |
| `issuer_id` | the key's issuer id |
| `key_id` | the key id |
| `p8` | the whole `AuthKey_<key id>.p8`, BEGIN/END lines included |

```bash
make ios-testflight                  # BUILD=7 for a build number; default a UTC timestamp
```

Without 1Password, run `bin/ios-testflight` directly with
`APPLE_DEVELOPMENT_TEAM`, `APPLE_API_ISSUER`, `APPLE_API_KEY` and either
`APPLE_API_KEY_P8` (the key's contents) or `APPLE_API_KEY_PATH` exported.

The app record for `org.krondor.zim` must exist in App Store Connect first
(created once, by hand). Xcode signs automatically with the API key, so no
certificate or profile is set up locally. The marketing version is the
crate's; every upload of a version needs a new build number, which is why it
defaults to a timestamp. `UPLOAD=0` stops after the signed build. Export
compliance is not declared in `Info.plist`: App Store Connect asks for it on
each build.

## Desktop app

The desktop app (`crates/zim-desktop`) is released in lockstep with the `zim` CLI, not on its own train: a `zim-v*` tag is a desktop release too, so every daemon release has a matching app. The app bundles no daemon. Users install the CLI and run its daemon; the app connects to it and refuses a daemon older than itself or a major version ahead (see [Local Development](../dx/local.md#desktop-app-crateszim-desktop)). So **a release must never ship an app newer than the daemon it ships with**, which lockstep guarantees.

- **Tag → release.** `release-cli.yml` builds the CLI binaries and creates the GitHub Release for the tag. `release-desktop.yml` runs on the same tag, builds the bundles, then waits for that release to exist and uploads to it (`gh release upload --clobber`). It never creates the release, so the two workflows can't race. The release body's desktop table is written by `release-cli.yml`.
- **Version.** Stamped from the tag at build time (`cargo tauri build --config '{"version":"<tag version>"}'`). `crates/zim-desktop/tauri.conf.json` and its `Cargo.toml` carry placeholder versions; there is nothing to bump and release-plz needs no changes. The crate is outside the workspace, so release-plz doesn't see it. The version the app *checks against* is the `zim` crate it compiles, which the tag already pins.
- **Artifacts.** macOS Apple Silicon `.dmg`, Linux x86_64 `.deb` and `.AppImage` (built on Ubuntu 22.04 for glibc compatibility). FUSE is the daemon's concern, so there's no FUSE variant of the app.
- **Per build.** `cargo tauri build` runs `trunk build` for the frontend and bundles. `tauri-cli` is installed from crates.io (pinned, cached).
- **Not signed.** No code signing or notarization yet: macOS users right-click → Open the first time (Gatekeeper).
- **Manual run.** Actions → "Release Desktop" → "Run workflow" with a version, for a `zim-v<version>` release that already exists.
- **CI.** `ci-tauri.yml` (called from `ci.yml`, part of CI Success) runs fmt, clippy and tests for the crate on Ubuntu. It doesn't bundle.

## Hub deploys

Every push to `main` that isn't iOS-only builds
`ghcr.io/krondor-corp/zim-hub:sha-<short>` (`images.yml`), then sends a
`zim-hub-image` repository_dispatch to the private krondor-corp/zim-iac repo
(`ZIM_IAC_DISPATCH_TOKEN`, a fine-grained PAT on zim-iac only). There, *Hub
image* commits the tag as the pin on its main and runs *Deploy hub* (Kamal, via
confit with a 1Password service account): merge to zim → live in roughly
10–15 minutes, no further step. Roll back by running *Hub image* by hand with
an older `sha-…`. See zim-iac's `docs/setup.md` ("Automated hub deploys").
