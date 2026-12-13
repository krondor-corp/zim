# Sharing And Access

Vault access is granted to device keys, not directly to an email address or
hub account. Each authorized key receives the vault secret sealed so only that
key can recover it.

## Members

A member can decrypt the vault and author future versions. Zim does not
currently enforce a permanent owner-only role inside the manifest; membership
in the preceding version's roster is the authority to sign the next one.

The roster is encrypted. Members can read it; a hub, a mirror, or anyone else
holding the vault's stored bytes cannot see who the members are.

There are two things a vault can be shared with:

- **An account**, named by its `did:web`. Its document lists the account's
  devices, each with a key agreement key that the device signed. If any listed
  device lacks one, the share is refused for the whole account. The account is
  resolved once and stored as a contact; later shares read the store. Its web
  key is pinned by that first resolution and never accepted changed.
- **A paired daemon**, named by the contact made with `zim peers add`. Pairing
  pings the daemon for its signed key agreement key and stores it with the
  contact; a daemon that cannot be reached is not added. A bare
  `did:key` that has not been paired is not a share target: it names an
  identity and carries no key to encrypt to.

Adding an account creates a share for each of its device keys. New devices do not retroactively gain old vault secrets;
an existing member must explicitly grant them access. A member added at one
version cannot open earlier ones. The hub's web app offers that grant when a
device enrolls (see [Identity And Devices](identity.md#enrollment-and-sharing));
it is still an explicit, confirmed act, and makes the device a full member like
any other share.

A vault's name is not shared. Each device keeps its own label for a vault, so
a vault that arrives by sharing starts with a placeholder name until it is
renamed.

## Hosted Devices

Browser keys are members with no network endpoint of their own. A vault they
belong to lists their hub as a peer that holds the vault, and the hub retains
and serves its ciphertext without receiving the secret sealed to the browser
key. A browser key learns of a new vault through a sealed invite left in its
account's inbox on the hub, and keeps its list of vaults in an index only it
can decrypt.

A hub holds every branch it was sent and cannot tell a valid one from junk.
The browser key works out the valid head itself, with the same rules a daemon
uses, and asks the hub to drop the rest.

Authentication to a hub determines which hosted account and devices may use
that service. It does not replace vault-level cryptographic authorization.

## Revocation

Removing a member rotates the vault secret for future versions, and the
remaining members reject anything the removed member writes afterwards, even
on a branch forked from before the removal. Revocation cannot retract plaintext, file secrets, or old versions already obtained by the
removed device.

Public or version-scoped sharing is not currently shipped. Its intended
capability model is documented in the
[roadmap](roadmap/share-minting-versioned-entrypoints.md).

See [Vault Sharing Architecture](../architecture/vaults/sharing.md) for DID
expansion, routing, and acceptance policies.
