---
title: CLI reference
order: 4
---

The `zim` command-line tool runs the daemon, manages vaults, and drives
peer-to-peer sync. Commands talk to a local daemon over its HTTP API on
loopback; start it with `zim daemon run` (or install it as a service).

## Setup

```bash
zim init                 # create your data dir + device identity
zim id                   # print this device's public key
zim daemon run           # run the daemon in the foreground
zim update               # update the binary (and restart the service)
```

## Vaults

A vault is an encrypted, versioned folder. Commands are verb-first —
`zim vault <op> <vault> …`, where `<vault>` is a name or id.

```bash
zim vault create notes                    # create a vault (shared with your devices if paired with a hub)
zim vault rename notes journal            # change your own name for a vault (names aren't shared)
zim vault create diary --private          # create a vault on this device only
zim vault list                            # list vaults this device holds
zim vault head notes                      # current version + height
zim vault log notes --limit 10            # past versions, newest first

zim vault ls notes /                      # list a directory
zim vault cat notes /readme.md            # read a file to stdout
zim vault cat notes /readme.md --at 3     # ...as it was at version 3 (also on ls)
echo "hi" | zim vault add notes /hi.md    # write a file (content from stdin)
zim vault mkdir notes /docs               # create a directory
zim vault mv notes /a.md /docs/a.md       # move a path
zim vault rm notes /draft.md              # remove a path
```

## Sharing

Grant another device or account access to a vault by adding its
identity as a shareholder. A peer can be a `did:web` account (to share
into someone's hub) or the nickname of a peer you have paired with
(`zim peers add`). A device's bare `did:key` is not enough: pair with
it first.

```bash
zim vault shares add notes <account-or-nickname> # grant access
zim vault shares list notes                     # who can decrypt this vault
zim vault shares rm notes <did-or-nickname>     # revoke access
```

Once shared, the vault syncs to the recipient automatically over the
peer-to-peer transport (relayed through a hub when one of you is
offline). To pull from a specific peer on demand:

```bash
zim vault sync notes <peer>
```

To publish a vault as a public, read-only link through your hub:

```bash
zim vault publish notes      # prints the link
zim vault unpublish notes
```

## Peers

Your local address book maps nicknames to public keys, so you can use
names instead of raw keys in `shares` and `sync`. Adding a peer is also
pairing: it fetches the key a vault shared with that peer is encrypted
to, so add a peer while it is online before sharing with it.

```bash
zim peers add alice <pubkey>    # pair with a peer under a nickname
zim peers list                  # everyone this device knows
zim peers ping alice            # round-trip: identity, version, RTT
zim peers rm alice              # forget a peer and every key it has
```

Adding a device asks it for its encryption key, so it has to be online
at that moment. If it isn't, pass the key it reports along with it:
`zim peers add alice <pubkey> --kem-key <key>`.

Adding an account (`zim peers add bob did:web:hub.example.com:u:<account>`)
saves its devices, so you can share with it later even when its hub is
unreachable. Run it again to pick up devices the account has added since.
The key an account uses in the browser never changes: if a hub ever presents
a different one, zim refuses it and saves nothing. Only remove the account
and add it again if you are sure it really was rebuilt.

`zim peers list` shows one row per key: its nickname, how it is reached
(directly, or through a hub), and the account it belongs to, if any.

## Hub

Pair a device with a hub to sync through your account and reach the
browser. See [Your devices]({{ '/docs/devices/' | relative_url }}) for
the full flow.

```bash
zim hub login --hub https://hub.zim.krondor.org   # pair this device
zim hub peers sync                                 # sync the account roster
zim hub peers ls                                   # roster + who's in your book
```

> Vaults created in the browser won't appear on a device (and vice
> versa) until that device has run `zim hub peers sync`.

## Mounting

Mount a vault as a local folder (requires FUSE — see
[Mounting]({{ '/docs/mounting/' | relative_url }})):

```bash
zim mount add notes ~/zim/notes    # mount at a path
zim mount list                     # mounts + status
zim mount stop notes               # unmount (keeps the registration)
zim mount start notes              # re-mount a stopped registration
zim mount remove notes             # unmount and forget
```

## Status

```bash
zim health        # daemon health
zim version       # build info
```
