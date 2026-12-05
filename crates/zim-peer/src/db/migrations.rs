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
        // Contacts address book: nick → DID, with a `trusted` flag.
        // Trusted contacts are auto-propagated into the owner's vaults;
        // untrusted ones are shareable but opt-in per vault. `nick` is the
        // user-facing handle (PK); `did` is the canonical identity and is
        // unique so a contact can't be enrolled twice under two names.
        //
        // `kem_pk` is the contact's X-Wing public key (raw 1216 bytes),
        // cached once it has been verified against the contact's Ed25519
        // identity — fetched from the peer over the wire, taken from the
        // hub's device roster, or pasted with the contact. NULL until
        // known; only meaningful for a `did:key` contact (an account DID
        // names several devices, each with its own key in the DID
        // document).
        M::up(
            "CREATE TABLE contacts (
            nick TEXT NOT NULL PRIMARY KEY,
            did TEXT NOT NULL UNIQUE,
            trusted INTEGER NOT NULL DEFAULT 0,
            added_at INTEGER NOT NULL,
            notes TEXT,
            kem_pk BLOB
        );",
        ),
    ])
}
