# Cryptography

Zim uses cryptography to separate storage and transport from authority to read
or modify a vault. This page describes the resulting guarantees, not the Rust
types or serialized formats.

## Device Identity

Every native peer and browser identity has an Ed25519 key. Signatures identify
manifest authors to other members, authenticate peer traffic, and let daemons mint short-lived
hub credentials without storing a reusable bearer token.

Private identity keys remain on the device that owns them. Native daemon and
hub keys are stored locally without passphrase encryption, so host filesystem
security remains part of the trust boundary.

## Vault Access

A vault's root secret is sealed separately to each member with X-Wing, a
hybrid key encapsulation that combines X25519 with ML-KEM-768, and
ChaCha20-Poly1305. Recovering it requires the recipient's private key, and an
attacker has to break both X25519 and ML-KEM to open a recorded share. Each
device's X-Wing key is derived from the same seed as its identity key and is
published signed by that identity key.

Sealed shares carry no recipient. They are all the same size, and a member
finds its own by trying each one, so a manifest does not say who it was sealed
for.

The root secret moves forward one step on every save; a member holding it at
one version can derive the later ones. Removing a member replaces it with a
fresh secret sealed only to those who remain. That excludes the removed member
from every later version, but does not erase secrets, plaintext, or historical
versions it already obtained.

## Content Encryption

Directory bodies and operation logs use authenticated ChaCha20-Poly1305
encryption. File bodies use streaming ChaCha20 with a fresh nonce so large
files can be processed incrementally.

File-body encryption is not AEAD. Integrity relies on the content-addressed
hash of the ciphertext. A stored plaintext hash supports comparison but is not
the normal read-time integrity boundary.

A manifest keeps its links and blob hashes in the clear so that a hub or
mirror can fetch and serve a vault it cannot read. The member roster, the
peers and hubs holding the vault, the author and the signature are encrypted
under a key derived from the root secret. Only a member can check who wrote a
version; a hub cannot.

## Transport Encryption

Peer-to-peer connections use TLS 1.3 over QUIC, with both sides authenticated
by their device identity keys. The key exchange is hybrid post-quantum
(X25519 combined with ML-KEM-768), so recorded peer traffic is protected
against a later quantum attack on the key exchange. The hybrid exchange is
required: a peer that only offers a classical key exchange is refused.

Connections to relay servers may still use a classical key exchange. Relays
only forward traffic that is already encrypted between the two peers.

Peer authentication (Ed25519) remains classical.

## Content Addressing

Encrypted blobs are addressed by BLAKE3 hashes. A peer can verify that received
ciphertext matches the requested address regardless of which peer or hub
served it.

Fresh nonces mean re-encrypting identical plaintext generally produces a new
ciphertext hash. Content addressing verifies exact stored bytes; it does not
make plaintext identities globally stable.

## Limitations

- Zim has not received an independent cryptographic or protocol audit.
- Post-quantum protection covers confidentiality: the transport key exchange
  and sealed vault shares. Identity and manifest signatures are Ed25519. A
  forged signature is an active attack on future writes or on a share being
  made; it does not decrypt anything already stored or recorded.
- Browser-key escrow is protected by a passphrase, not by a post-quantum
  scheme.
- Compromise of an authorized device exposes content available to that device.
- Revocation cannot retract historical access.
- Weak browser passphrases remain vulnerable to offline guessing after escrow
  ciphertext is stolen.
- File-body integrity depends on ciphertext addressing rather than an
  authentication tag.
