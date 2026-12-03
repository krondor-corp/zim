-- Log entries an account has asked the hub to stop serving it.
--
-- The hub keeps every branch it is pushed and cannot judge any of them.
-- A member that validates a vault's tips tells the hub which entries it
-- found invalid. That verdict is the account's own: the hub cannot check
-- it, so it hides those entries from that account (and from the gateway,
-- for a vault that account publishes) and from no one else. Nothing is
-- deleted.
CREATE TABLE vault_prunes (
    user_id     TEXT NOT NULL,
    vault_id    TEXT NOT NULL,
    -- blake3 hex of the manifest.
    link        TEXT NOT NULL,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    PRIMARY KEY (user_id, vault_id, link)
);
