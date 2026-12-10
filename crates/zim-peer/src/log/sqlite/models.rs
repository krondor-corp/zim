use rusqlite::{params, OptionalExtension};
use zim_core::vault::VaultId;

use crate::db::{Database, Result};

/// Queries over the `vault_log` and `vault_labels` tables.
pub(crate) struct LogEntry;

impl LogEntry {
    pub fn append(
        db: &Database,
        id: VaultId,
        label: &str,
        current: &str,
        previous: Option<&str>,
        height: u64,
    ) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        let conn = db.conn();
        // The label only sticks for a vault that has none yet.
        conn.execute(
            "INSERT OR IGNORE INTO vault_labels (id, label) VALUES (?1, ?2)",
            params![id.to_string(), label],
        )?;
        // `INSERT OR IGNORE`: re-appending the same `(id, height,
        // current)` tuple silently no-ops. That keeps `apply_chain`
        // idempotent under concurrent pulls — two coordinator tasks
        // walking the same remote chain don't trip a UNIQUE constraint
        // on their second insert. Different `current` at the same
        // height is still a distinct row (forks are preserved).
        conn.execute(
            "INSERT OR IGNORE INTO vault_log (id, current, previous, height, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id.to_string(), current, previous, height as i64, now],
        )?;
        Ok(())
    }

    pub fn exists(db: &Database, id: VaultId) -> Result<bool> {
        let conn = db.conn();
        let result = conn
            .query_row(
                "SELECT 1 FROM vault_log WHERE id = ?1 LIMIT 1",
                params![id.to_string()],
                |_| Ok(()),
            )
            .optional()?;
        Ok(result.is_some())
    }

    pub fn heads(db: &Database, id: VaultId, height: u64) -> Result<Vec<String>> {
        let conn = db.conn();
        let mut stmt =
            conn.prepare("SELECT current FROM vault_log WHERE id = ?1 AND height = ?2")?;
        let rows = stmt
            .query_map(params![id.to_string(), height as i64], |row| row.get(0))?
            .collect::<std::result::Result<Vec<String>, _>>()?;
        Ok(rows)
    }

    pub fn height(db: &Database, id: VaultId) -> Result<Option<u64>> {
        let conn = db.conn();
        let result: Option<Option<i64>> = conn
            .query_row(
                "SELECT MAX(height) FROM vault_log WHERE id = ?1",
                params![id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(result.flatten().map(|h| h as u64))
    }

    pub fn has(db: &Database, id: VaultId, current: &str) -> Result<Vec<u64>> {
        let conn = db.conn();
        let mut stmt =
            conn.prepare("SELECT height FROM vault_log WHERE id = ?1 AND current = ?2")?;
        let rows = stmt
            .query_map(params![id.to_string(), current], |row| {
                row.get::<_, i64>(0).map(|h| h as u64)
            })?
            .collect::<std::result::Result<Vec<u64>, _>>()?;
        Ok(rows)
    }

    /// Every entry of the vault as `(current, previous, height)`.
    pub fn entries(db: &Database, id: VaultId) -> Result<Vec<(String, Option<String>, u64)>> {
        let conn = db.conn();
        let mut stmt =
            conn.prepare("SELECT current, previous, height FROM vault_log WHERE id = ?1")?;
        let rows = stmt
            .query_map(params![id.to_string()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)? as u64))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn prune(db: &Database, id: VaultId, links: &[String]) -> Result<()> {
        let conn = db.conn();
        for link in links {
            conn.execute(
                "DELETE FROM vault_log WHERE id = ?1 AND current = ?2",
                params![id.to_string(), link],
            )?;
        }
        Ok(())
    }

    pub fn label(db: &Database, id: VaultId) -> Result<Option<String>> {
        let conn = db.conn();
        Ok(conn
            .query_row(
                "SELECT label FROM vault_labels WHERE id = ?1",
                params![id.to_string()],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_label(db: &Database, id: VaultId, label: &str) -> Result<()> {
        let conn = db.conn();
        conn.execute(
            "INSERT INTO vault_labels (id, label) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET label = excluded.label",
            params![id.to_string(), label],
        )?;
        Ok(())
    }

    pub fn list_vault_ids(db: &Database) -> Result<Vec<VaultId>> {
        let conn = db.conn();
        let mut stmt = conn.prepare("SELECT DISTINCT id FROM vault_log ORDER BY id")?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<String>, _>>()?;
        let mut ids = Vec::with_capacity(rows.len());
        for s in rows {
            if let Ok(id) = s.parse::<VaultId>() {
                ids.push(id);
            }
        }
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_id(byte: u8) -> VaultId {
        VaultId::from_hash(zim_core::linked_data::Hash::new(&[byte; 32]))
    }

    #[test]
    fn test_append_and_query() {
        let db = Database::in_memory().unwrap();
        let id = test_id(7);

        LogEntry::append(&db, id, "my-vault", "link0", None, 0).unwrap();
        assert!(LogEntry::exists(&db, id).unwrap());
        assert_eq!(LogEntry::height(&db, id).unwrap(), Some(0));

        let heads = LogEntry::heads(&db, id, 0).unwrap();
        assert_eq!(heads, vec!["link0"]);

        let heights = LogEntry::has(&db, id, "link0").unwrap();
        assert_eq!(heights, vec![0]);
    }

    #[test]
    fn test_append_chain() {
        let db = Database::in_memory().unwrap();
        let id = test_id(7);

        LogEntry::append(&db, id, "v", "link0", None, 0).unwrap();
        LogEntry::append(&db, id, "v", "link1", Some("link0"), 1).unwrap();
        LogEntry::append(&db, id, "v", "link2", Some("link1"), 2).unwrap();

        assert_eq!(LogEntry::height(&db, id).unwrap(), Some(2));
        assert_eq!(LogEntry::heads(&db, id, 2).unwrap(), vec!["link2"]);
    }

    #[test]
    fn test_list_vault_ids() {
        let db = Database::in_memory().unwrap();
        let id1 = test_id(1);
        let id2 = test_id(2);

        LogEntry::append(&db, id1, "a", "link0", None, 0).unwrap();
        LogEntry::append(&db, id2, "b", "link0", None, 0).unwrap();

        let ids = LogEntry::list_vault_ids(&db).unwrap();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&id1));
        assert!(ids.contains(&id2));
    }

    #[test]
    fn alice_renames_a_vault_and_prunes_a_rejected_branch() {
        let db = Database::in_memory().unwrap();
        let id = test_id(9);

        // The first append names the vault; later ones do not rename it.
        LogEntry::append(&db, id, "notes", "link0", None, 0).unwrap();
        LogEntry::append(&db, id, "something else", "link1", Some("link0"), 1).unwrap();
        assert_eq!(LogEntry::label(&db, id).unwrap().as_deref(), Some("notes"));
        LogEntry::set_label(&db, id, "work notes").unwrap();
        assert_eq!(
            LogEntry::label(&db, id).unwrap().as_deref(),
            Some("work notes")
        );

        // Mallory's fork lands at heights 1 and 2, then is pruned.
        LogEntry::append(&db, id, "x", "evil1", Some("link0"), 1).unwrap();
        LogEntry::append(&db, id, "x", "evil2", Some("evil1"), 2).unwrap();
        assert_eq!(LogEntry::height(&db, id).unwrap(), Some(2));
        LogEntry::prune(&db, id, &["evil1".into(), "evil2".into()]).unwrap();
        assert_eq!(LogEntry::height(&db, id).unwrap(), Some(1));
        assert_eq!(LogEntry::heads(&db, id, 1).unwrap(), vec!["link1"]);
    }

    #[test]
    fn test_nonexistent() {
        let db = Database::in_memory().unwrap();
        let id = test_id(7);
        assert!(!LogEntry::exists(&db, id).unwrap());
        assert_eq!(LogEntry::height(&db, id).unwrap(), None);
    }
}
