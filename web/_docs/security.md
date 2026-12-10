---
title: Security
order: 7
---

## End-to-end encryption

All vault content is encrypted with ChaCha20-Poly1305 before it leaves
your device. Only devices holding a share can decrypt. The hub stores
and serves only ciphertext.

Shares are sealed with a hybrid post-quantum scheme (X25519 combined
with ML-KEM), and so is the connection between peers. Someone who
records your data today can't decrypt it later with a quantum computer.
Device identities and signatures are not post-quantum yet.

## Device model

- Each device (browser, laptop, phone) gets its own Ed25519 keypair.
- Device private keys never leave the device they were created on.
- The browser device's key is encrypted with your passphrase and stored
  on the hub. The hub cannot decrypt it without your passphrase, which
  is never sent to the hub.

## Authentication

- **Browser sessions** — Google sign-in establishes your account
  identity; your passphrase unlocks (proves custody of) your web key.
- **CLI devices** — Ed25519-signed tokens, minted fresh per request and
  short-lived. No long-lived secret is stored server-side.
- **Vault access** — per-device shares. Each device is granted access
  individually. Revoking a device replaces the vault's keys for everyone
  who remains.

## What the hub cannot do

- Decrypt your vault content (it never holds a vault secret), unless you
  publish a vault, which hands the hub read access to that vault only.
- Decrypt your web key (that needs your passphrase, which it never sees).
- Impersonate you to other peers (that needs your device's private key).
- See who a vault is shared with, or what you named it. The member list
  is encrypted inside the vault, and names stay on your devices.
- Decide what your vault contains. Your devices check every version
  themselves and ignore anything not written by a current member.

## What the hub can see

- Your account, your devices' public keys, and when each one syncs.
- Which vault ids your account uses, how many devices each is shared
  with, and how much data each holds.
- Everything in a vault you publish.

## What the hub is for

The hub runs as a peer that pins **ciphertext** for your vaults, so your
data stays available and syncs between your devices even when some are
offline. It is a durability and rendezvous point, not a member of your
vaults — it cannot read anything it stores, except vaults you publish.

You are trusting the hub for availability and for your account roster
(which devices belong to you). It is a trusted coordinator by design;
the encryption is what keeps your content private regardless.

## What you should do

- Use a strong, unique passphrase — it is not recoverable, and it
  protects the key that decrypts everything.
- Revoke lost devices promptly from the devices page.
- Prefer a hub you run or trust for anything sensitive.

> Zim has not been independently audited. Don't use it to protect data
> you can't afford to lose.
