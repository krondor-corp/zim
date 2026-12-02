-- Vaults published through the hub's public gateway (`/gw/<vault_id>/…`).
--
-- Each row is one user's grant: the vault's root ratchet state sealed to
-- the hub's identity key, kept here rather than on the manifest, so the
-- hub can read every later version without becoming a shareholder (and
-- so without any authority to author one). A revocation on the vault
-- re-seeds its root lineage, after which the grant opens nothing newer.
--
-- Keyed per user, not per vault: a grant only counts while its user owns
-- a shareholder key on the head manifest (checked at serve time), so a
-- stranger's row for someone else's vault id serves nothing and can't
-- squat the owner's.
CREATE TABLE vault_mirrors (
    vault_id    TEXT NOT NULL,
    user_id     TEXT NOT NULL,

    -- JSON of the sealed `zim_core::fs::Share`.
    share       TEXT NOT NULL,

    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    PRIMARY KEY (vault_id, user_id)
);
