---
title: Sharing vaults
order: 6
---

Vaults are private to you by default. To let someone else — or another
one of your own devices — read and write a vault, add their identity as
a **shareholder**. Sharing grants a per-device decryption key. To let
anyone read a vault instead, [publish it](#publish-a-vault).

## Share with one of your own devices

Everything under your account already shares automatically: a vault you
create in the browser is shared to every device on your account (as long
as that device has run `zim hub peers sync`). See
[Your devices]({{ '/docs/devices/' | relative_url }}).

## Share with someone else

To share with someone's hub account, you need its identity
(`did:web:their-hub…`). Add it as a shareholder:

```bash
zim vault shares add notes did:web:hub.example.com:u:<account>
```

To share with a device that isn't on a hub, pair with it first. Ask its
owner for the identity that `zim id` prints, add it as a peer while that
device is online, then share by the nickname you gave it:

```bash
zim peers add carol did:key:z6Mk…
zim vault shares add notes carol
```

Pairing is what fetches the key the vault is encrypted to for that
device. Sharing straight to a `did:key` you haven't paired with is
refused. If the device is offline, `zim peers add` is refused too: run
it again once the device is online, or ask its owner for its key and
pass it with `--kem-key`.

From the browser, use the vault's details panel to see and manage
shareholders.

Once added, the vault syncs to them automatically over the peer-to-peer
transport — directly when you're both online, relayed through a hub when
one of you isn't. They open it like any other vault.

A vault's name is yours alone: it isn't part of the vault and isn't shared.
A vault someone shares with you shows up as `vault-` followed by the start of
its id. Give it a name of your own:

```bash
zim vault rename vault-1a2b3c4d notes
```

## See and revoke access

```bash
zim vault shares list notes            # who can decrypt this vault
zim vault shares rm notes <identity>   # revoke a share
```

Revoking locks that identity out of every later version: the vault's keys
are replaced and handed to everyone who remains, automatically. It can't
take back what they already read. Removing an account removes all of its
devices.

## What a shareholder can do

A share grants full read/write access to the vault: shareholders can
read every file, add and edit files, and their changes sync back to you.
There is no read-only sharing today — share only with people you'd give
write access to.

## Publish a vault

To let anyone read a vault, publish it through your hub. You get a link
that serves the vault's files, and it stays current as the vault changes.

In the browser or the desktop app, open the vault's details (the ⓘ
button) and choose **Publish**. The link appears there, with a copy
button and **Unpublish**. From the command line:

```bash
zim vault publish notes      # prints the link, e.g. https://hub.example.com/gw/<vault-id>/
zim vault unpublish notes    # stop serving it
```

A folder with an `index.html` shows that page; any other folder shows a
file listing. Publishing from a device needs it signed in to the hub
(`zim hub login`).

> **Published pages run in a sandbox.** Scripts work, and pages can load
> images, stylesheets and scripts from the vault with ordinary tags, but
> they can't use browser storage (`localStorage`, `sessionStorage`,
> IndexedDB) or cookies, and they can't `fetch` other files from the
> vault. This keeps a published site from touching your hub account.

Publishing lets the hub read the vault, but not change it, and it doesn't
show up as a share. Anyone with the link can read everything in the
vault, so publish only what you'd put on the open web.

Revoking any share on the vault also stops the publication: publish
again to resume. New edits can take a few minutes to
appear at the link.

