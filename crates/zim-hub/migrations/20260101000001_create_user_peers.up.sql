-- User → device key index. One row per enrolled device. The identity
-- key is the primary key, so a key belongs to one user.
--
-- This is what the hub's accept policy and its HTTP auth check: a push
-- is taken from an enrolled device, and a JWT is honoured when an
-- enrolled key signed it. The hub keeps no record of which vaults a
-- user's devices are members of; it cannot read that.
--
-- kind:
--   'web'    — the browser-resident key, passphrase-wrapped in escrow.
--              At most one per user (partial unique index below).
--   'daemon' — a `zim` daemon's identity key. Many per user.
CREATE TABLE user_peers (
    -- 64-char lowercase hex Ed25519 public key.
    peer_pubkey     TEXT PRIMARY KEY NOT NULL,
    user_id         TEXT NOT NULL,
    -- A daemon's name on the devices page. NULL for the web key.
    label           TEXT,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    kind            TEXT NOT NULL DEFAULT 'daemon',
    -- RFC 7638 JWK thumbprint of the key: the `sub`/`kid` of the JWTs a
    -- browser key signs.
    peer_thumbprint TEXT,
    -- The device's X-Wing key agreement key, signed by `peer_pubkey`: a
    -- `Signed<KemPublicKey>` as raw bytes, `kem_pk (1216) || signature (64)`.
    -- What vault shares are sealed to. The hub passes it on; readers
    -- check the signature themselves.
    kem_key         BLOB NOT NULL
);

CREATE INDEX user_peers_user_idx ON user_peers(user_id);
CREATE UNIQUE INDEX user_peers_one_web_per_user ON user_peers(user_id) WHERE kind = 'web';
CREATE INDEX user_peers_thumbprint_idx ON user_peers(peer_thumbprint)
    WHERE peer_thumbprint IS NOT NULL;
