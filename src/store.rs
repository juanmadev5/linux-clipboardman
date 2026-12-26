use crate::clip::{Clip, Kind};
use crate::mime;
use rusqlite::{Connection, params};
use std::collections::HashSet;
use std::error::Error;
use std::fs::{DirBuilder, OpenOptions, Permissions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::Duration;

pub struct Entry {
    pub id: i64,
    pub kind: Kind,
    pub preview: String,
    pub thumb: Option<Vec<u8>>,
    pub pinned: bool,
}

pub struct Store {
    db: Connection,
    max_entries: usize,
    max_total: u64,
}

const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

// secure_delete overwrites deleted entries instead of leaving them in the file.
const SCHEMA: &str = "
PRAGMA auto_vacuum = FULL;
PRAGMA secure_delete = ON;
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    hash TEXT NOT NULL UNIQUE,
    kind INTEGER NOT NULL,
    preview TEXT NOT NULL,
    thumb BLOB,
    pinned INTEGER NOT NULL DEFAULT 0,
    used INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS formats (
    entry INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    pos INTEGER NOT NULL,
    mime TEXT NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (entry, pos)
);";
const UPSERT_ENTRY: &str = "
INSERT INTO entries (hash, kind, preview, thumb, used)
VALUES (?1, ?2, ?3, ?4, (SELECT COALESCE(MAX(used), 0) + 1 FROM entries))
ON CONFLICT (hash) DO UPDATE SET used = excluded.used
RETURNING id";
const DELETE_FORMATS: &str = "DELETE FROM formats WHERE entry = ?1";
const INSERT_FORMAT: &str = "INSERT INTO formats (entry, pos, mime, data) VALUES (?1, ?2, ?3, ?4)";
const SELECT_UNPINNED_SIZES: &str = "
SELECT id, (SELECT COALESCE(SUM(LENGTH(data)), 0) FROM formats WHERE entry = entries.id)
FROM entries WHERE pinned = 0 ORDER BY used DESC";
const SELECT_ENTRIES: &str = "
SELECT id, kind, preview, thumb, pinned FROM entries ORDER BY pinned DESC, used DESC";
const SELECT_SEARCHABLE: &str = "
SELECT id, preview, data FROM entries
LEFT JOIN formats ON formats.entry = entries.id AND formats.mime = ?1";
const SELECT_FORMATS: &str = "SELECT mime, data FROM formats WHERE entry = ?1 ORDER BY pos";
const TOUCH_ENTRY: &str = "
UPDATE entries SET used = (SELECT MAX(used) + 1 FROM entries) WHERE id = ?1";
const TOGGLE_PIN: &str = "UPDATE entries SET pinned = NOT pinned WHERE id = ?1";
const DELETE_ENTRY: &str = "DELETE FROM entries WHERE id = ?1";
const DELETE_UNPINNED: &str = "DELETE FROM entries WHERE pinned = 0";

impl Store {
    pub fn open(path: &Path, max_entries: usize, max_total: u64) -> Result<Store, Box<dyn Error>> {
        if let Some(dir) = path.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(DIR_MODE)
                .create(dir)?;
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .mode(FILE_MODE)
            .open(path)?
            .set_permissions(Permissions::from_mode(FILE_MODE))?;
        Ok(Store::init(
            Connection::open(path)?,
            max_entries,
            max_total,
        )?)
    }

    fn init(db: Connection, max_entries: usize, max_total: u64) -> rusqlite::Result<Store> {
        db.busy_timeout(BUSY_TIMEOUT)?;
        db.execute_batch(SCHEMA)?;
        Ok(Store {
            db,
            max_entries,
            max_total,
        })
    }

    /// Records the clip, or moves it to the top if it is already known.
    pub fn add(
        &mut self,
        clip: &Clip,
        preview: &str,
        thumb: Option<&[u8]>,
    ) -> rusqlite::Result<i64> {
        let kind = clip.kind() as i64;
        let hash = clip.fingerprint();
        let tx = self.db.transaction()?;
        let id: i64 = tx.query_row(UPSERT_ENTRY, params![hash, kind, preview, thumb], |row| {
            row.get(0)
        })?;
        tx.execute(DELETE_FORMATS, [id])?;
        for (pos, (mime, data)) in clip.formats.iter().enumerate() {
            tx.execute(INSERT_FORMAT, params![id, pos as i64, mime, data])?;
        }
        tx.commit()?;
        self.prune()?;
        Ok(id)
    }

    fn prune(&self) -> rusqlite::Result<()> {
        let unpinned: Vec<(i64, i64)> = self
            .db
            .prepare(SELECT_UNPINNED_SIZES)?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut total = 0;
        for (position, (id, size)) in unpinned.into_iter().enumerate() {
            total += size as u64;
            let is_newest = position == 0;
            if !is_newest && (position >= self.max_entries || total > self.max_total) {
                self.delete(id)?;
            }
        }
        Ok(())
    }

    /// Pinned entries first, then the most recent ones.
    pub fn list(&self) -> rusqlite::Result<Vec<Entry>> {
        self.db
            .prepare(SELECT_ENTRIES)?
            .query_map([], |row| {
                Ok(Entry {
                    id: row.get(0)?,
                    kind: Kind::from(row.get::<_, i64>(1)?),
                    preview: row.get(2)?,
                    thumb: row.get(3)?,
                    pinned: row.get(4)?,
                })
            })?
            .collect()
    }

    /// Case-insensitive search over the full text, not just the preview.
    pub fn search(&self, query: &str) -> rusqlite::Result<HashSet<i64>> {
        let query = query.to_lowercase();
        let mut statement = self.db.prepare(SELECT_SEARCHABLE)?;
        let mut rows = statement.query([mime::TEXT])?;
        let mut found = HashSet::new();
        while let Some(row) = rows.next()? {
            let preview: String = row.get(1)?;
            let text = row.get_ref(2)?.as_blob_or_null()?.unwrap_or_default();
            let matches = |haystack: &str| haystack.to_lowercase().contains(&query);
            if matches(&preview) || matches(&String::from_utf8_lossy(text)) {
                found.insert(row.get(0)?);
            }
        }
        Ok(found)
    }

    pub fn load(&self, id: i64) -> rusqlite::Result<Option<Clip>> {
        let formats: Vec<(String, Vec<u8>)> = self
            .db
            .prepare(SELECT_FORMATS)?
            .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok((!formats.is_empty()).then_some(Clip { formats }))
    }

    pub fn touch(&self, id: i64) -> rusqlite::Result<()> {
        self.db.execute(TOUCH_ENTRY, [id]).map(drop)
    }

    pub fn toggle_pin(&self, id: i64) -> rusqlite::Result<()> {
        self.db.execute(TOGGLE_PIN, [id]).map(drop)
    }

    pub fn delete(&self, id: i64) -> rusqlite::Result<()> {
        self.db.execute(DELETE_ENTRY, [id]).map(drop)
    }

    pub fn delete_unpinned(&self) -> rusqlite::Result<()> {
        self.db.execute(DELETE_UNPINNED, []).map(drop)
    }
}
