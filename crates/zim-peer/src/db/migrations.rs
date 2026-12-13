use rusqlite_migration::{Migrations, M};

pub(crate) fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        // The vault log: every manifest link this peer holds, by height.
        // Forks are rows that share a height.
        M::up(
            "CREATE TABLE vault_log (
            id TEXT NOT NULL,
            current TEXT NOT NULL,
            previous TEXT,
            height INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY (id, height, current)
        );
        CREATE INDEX idx_vault_log_id_height ON vault_log(id, height);",
        ),
        // This peer's own name for each vault. The manifest carries no
        // name, so a label never leaves the peer that set it.
        M::up(
            "CREATE TABLE vault_labels (
            id TEXT NOT NULL PRIMARY KEY,
            label TEXT NOT NULL
        );",
        ),
        // The peer book: one row per KEY, not per DID. `kem_pk` is the
        // key's X-Wing public key (raw 1216 bytes), verified against
        // `sign_id` (raw 32 bytes) before the row is written — the two
        // always arrive together. `reach` is where to deliver to it
        // (`peer`: dialed; `relay:<hub key hex>`: pushed to that hub).
        // `source` is how we learned it (`peer`: handed to us by the
        // peer itself, at pairing; `resolved:<did:web>`: by resolving
        // that DID). A row that does not decode fails the read.
        M::up(
            "CREATE TABLE peers (
                sign_id BLOB NOT NULL PRIMARY KEY,
                kem_pk BLOB NOT NULL,
                reach TEXT NOT NULL,
                source TEXT NOT NULL,
                trusted INTEGER NOT NULL DEFAULT 0,
                label TEXT NOT NULL
            );",
        ),
    ])
}
