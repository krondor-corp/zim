-- Every enrolled key registers its X-Wing (X25519 + ML-KEM-768) public
-- key, signed by the device's Ed25519 key. Vault shares are sealed to
-- it; the hub publishes it in the account's did:web document
-- (`keyAgreement`) and in the device roster.
--
-- `kem_key` is the unpadded base64url of `kem_pk (1216) || signature
-- (64)` — `zim_crypto::SignedKemKey`'s text form. The hub verifies the
-- signature at enrollment and never needs to parse it again.
--
-- Clean slate: a device enrolled before this migration has no KEM key
-- and cannot be shared to, so existing enrollments are dropped and
-- devices re-enroll (`zim hub login`, web onboarding).

DROP TABLE user_peers;

CREATE TABLE user_peers (
    peer_pubkey     TEXT PRIMARY KEY NOT NULL,
    user_id         TEXT NOT NULL,
    label           TEXT,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    kind            TEXT NOT NULL DEFAULT 'daemon',
    peer_thumbprint TEXT,
    kem_key         TEXT NOT NULL
);

CREATE INDEX user_peers_user_idx ON user_peers(user_id);
CREATE UNIQUE INDEX user_peers_one_web_per_user ON user_peers(user_id) WHERE kind = 'web';
CREATE INDEX user_peers_thumbprint_idx ON user_peers(peer_thumbprint)
    WHERE peer_thumbprint IS NOT NULL;
