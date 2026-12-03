-- Invites dropped for an account's web key: "look at this vault", sealed
-- to the web key's key agreement key. The hub stores the ciphertext and
-- when it arrived, not who sent it.
CREATE TABLE inbox (
    id          TEXT NOT NULL PRIMARY KEY,
    user_id     TEXT NOT NULL,
    blob        BLOB NOT NULL,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
CREATE INDEX idx_inbox_user ON inbox(user_id, created_at);
