-- One encrypted blob per account: the web key's vault list (labels and
-- trust anchors), encrypted to the web key itself. The hub stores it and
-- cannot read it. `version` is the compare-and-swap counter a write
-- names.
CREATE TABLE account_indexes (
    user_id     TEXT NOT NULL PRIMARY KEY,
    version     INTEGER NOT NULL,
    blob        BLOB NOT NULL,
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
