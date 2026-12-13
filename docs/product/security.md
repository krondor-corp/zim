# Security Model

Zim is designed so storage providers and transport peers can retain encrypted
vault data without receiving authority to read it. This design has not been
independently audited and should not yet be used for sensitive production data.

## Protected Assets

- Vault file and directory contents
- Device private keys
- Vault secrets sealed to members
- Who a vault's members are, and which peers and hubs hold it
- Browser keys stored as passphrase-wrapped escrow ciphertext

## Trust Boundaries

### Authorized Devices

Every member can decrypt the vault and sign future versions. Zim does not
currently provide owner, editor, or viewer roles inside a vault. Security
therefore assumes each authorized device is trusted with full vault authority.

### Direct Peers

New inbound vaults are gated through the local peer book, which is read from
storage and never the network. An account's relayed key is pinned when the
account is first resolved: a later document naming a different one is refused
rather than trusted. Downloaded
history is checked through content hashes and the manifest validation rules:
each version must open, carry a valid signature, and be written by a member of
the version before it. Existing vault announcements are accepted more broadly,
but they do not bypass that validation.

### Hubs

A hub stores manifests, encrypted blobs, account metadata, public device keys,
encrypted browser-key escrow, each account's encrypted vault index, and sealed
invites waiting for an account. It is never a member of a vault, so it cannot
decrypt one, read its roster, or check a manifest's signature.

Because it cannot validate, a hub keeps every branch an enrolled device pushes
it, including junk and branches written by a removed member. Members decide
which head is valid, with the same rules on a daemon and in the browser, and
never take the hub's word for it. A browser key asks the hub to prune tips it
rejected. A prune removes those log entries for everyone, so an account can
also prune a valid head; a member daemon pushes it back on its next sync.

Publishing a vault is the one way a hub reads content: the publisher hands it
a grant for that vault, kept off the manifest. The hub can read through it but
cannot author versions, and a later removal on the vault ends what the grant
opens.

The hub also serves the browser application. A live malicious or compromised
hub can deliver code that captures an unlock passphrase or key, so the
zero-knowledge claim applies to passive storage, not arbitrary malicious code
delivery.

Hub administrators manage accounts (approving and promoting users) but get no
bypass of ownership checks: an admin sees only their own vaults and escrowed
keys, like any other user. Operational control of the hub *machine* is still a
privileged role, since its operator can read the database and blob store
directly, even though vault content remains encrypted.

### DID Hosts

A `did:web` account trusts its host to publish the correct current device
roster. Those documents are not independently signed by the account's devices.

## Exposed Metadata

The member roster, the list of peers and hubs that hold the vault, the author
and the signature of each version are encrypted inside the manifest. The vault
name is not in the manifest at all: it is a label each device keeps for itself.
File names and directory bodies are encrypted.

Someone holding only manifest bytes still sees:

- version relationships: heights, links to the previous version, and which
  blob hashes belong to which version;
- the number of sealed shares, hence roughly the number of member devices;
- sizes.

A hub sees that, plus what it observes as a service:

- which enrolled device pushed which vault id, and when;
- which account fetched or wrote which vault id;
- that a device left an invite for an account, and when (not which vault);
- the size of each account's encrypted vault index;
- account emails, device public keys and key agreement keys;
- for a published vault, everything in it.

So a hub can tell which of its accounts use a vault id from their traffic,
though not from the manifest. It does not learn members who never contact it,
the other peers or hubs holding the vault, authors, or vault names.

Hub authorization does not make blob hashes secret. Any authorized hub user who
knows a stored blob hash may request its ciphertext; encryption remains the
confidentiality boundary.

## Revocation Limits

Removing a member replaces the vault's root secret in the same save and seals
the new one only to the members who remain. The removed device cannot open
that version or any later one, and anything it writes on a branch forked from
before its removal is rejected by the remaining members. It cannot erase
plaintext, historical secrets, or unchanged file keys already obtained by that
device. Removing a device from a hub likewise does not rewrite existing vault
membership.

## Current Limitations

- Device identities and manifest signatures are Ed25519, which is not
  post-quantum. Forging one is an active attack on future writes; it does not
  decrypt stored or recorded data.
- A hub keeps no record of prunes and does not yet delete the blobs of a
  pruned branch.
- File bodies use streaming encryption without an authentication tag.
- Native identity keys are not passphrase-encrypted, and secure file
  permissions are not universally enforced automatically.
- Stolen browser escrow enables offline passphrase guessing.
- Browser OAuth lacks some defense-in-depth checks expected in a hardened
  production deployment.
- Public and version-scoped sharing are not shipped.
- Production HTTPS is expected operationally but is not enforced by every
  resolver configuration.

See [Cryptography](cryptography.md), [Identity](identity.md), and
[Vault Architecture](../architecture/vaults/index.md) for the adjacent trust
and implementation boundaries.
