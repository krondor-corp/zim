-- Vaults published through the hub's public gateway (`/gw/<vault_id>/…`).
--
-- Each row is one user's grant: the vault's root ratchet state sealed
-- with X-Wing to the hub's key agreement key (a detached share). It is
-- kept here, never in a manifest, so the hub reads the vault without
-- joining its roster and without any authority to author a version. A
-- removal on the vault re-seeds its root lineage, after which the grant
-- opens nothing newer.
--
-- Keyed per user, not per vault: a grant only counts while its user owns
-- a member key in the roster the grant decrypts (checked at serve time),
-- so a stranger's row for someone else's vault id serves nothing and
-- can't squat the owner's.
CREATE TABLE vault_mirrors (
    vault_id    TEXT NOT NULL,
    user_id     TEXT NOT NULL,

    -- The `SealedShare`, in its text form.
    share       TEXT NOT NULL,

    -- The head the gateway last validated through the grant (blake3 hex
    -- of the manifest): the trust anchor its next resolution starts
    -- from. NULL until the grant is first used, and after a re-publish.
    anchor      TEXT,

    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    PRIMARY KEY (vault_id, user_id)
);
