use crate::clip::{Clip, Kind};
use crate::consts::APP_NAME;
use crate::keyring::Key;
use crate::mime;
use rusqlite::{Connection, params};
use std::collections::HashSet;
use std::error::Error;
use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
/// How every SQLite file that is not encrypted starts.
const PLAIN_HEADER: &[u8; 16] = b"SQLite format 3\0";
const MIGRATION_SUFFIX: &str = "encrypting";
const UNREADABLE_SUFFIX: &str = "unreadable";
const WIPE_CHUNK: usize = 64 * 1024;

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
    used INTEGER NOT NULL,
    used_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS formats (
    entry INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    pos INTEGER NOT NULL,
    mime TEXT NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (entry, pos)
);";
const HAS_USED_AT: &str = "
SELECT COUNT(*) FROM pragma_table_info('entries') WHERE name = 'used_at'";
/// Entries saved by older versions start to count now.
const ADD_USED_AT: &str = "
ALTER TABLE entries ADD COLUMN used_at INTEGER NOT NULL DEFAULT 0;
UPDATE entries SET used_at = unixepoch();";
const UPSERT_ENTRY: &str = "
INSERT INTO entries (hash, kind, preview, thumb, used, used_at)
VALUES (?1, ?2, ?3, ?4, (SELECT COALESCE(MAX(used), 0) + 1 FROM entries), unixepoch())
ON CONFLICT (hash) DO UPDATE SET used = excluded.used, used_at = excluded.used_at,
    preview = excluded.preview, thumb = excluded.thumb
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
UPDATE entries SET used = (SELECT MAX(used) + 1 FROM entries), used_at = unixepoch()
WHERE id = ?1";
const DELETE_EXPIRED: &str = "
DELETE FROM entries WHERE pinned = 0 AND used_at < unixepoch() - ?1";
const TOGGLE_PIN: &str = "UPDATE entries SET pinned = NOT pinned WHERE id = ?1";
const DELETE_ENTRY: &str = "DELETE FROM entries WHERE id = ?1";
const DELETE_UNPINNED: &str = "DELETE FROM entries WHERE pinned = 0";

impl Store {
    /// Opens the history, encrypted if there is a key. A history that was saved
    /// without encryption is converted.
    pub fn open(
        path: &Path,
        key: Option<&Key>,
        max_entries: usize,
        max_total: u64,
    ) -> Result<Store, Box<dyn Error>> {
        if let Some(dir) = path.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(DIR_MODE)
                .create(dir)?;
        }
        create_private(path)?;
        let Some(key) = key else {
            return Ok(Store::init(
                Connection::open(path)?,
                max_entries,
                max_total,
            )?);
        };
        if is_plain(path)? {
            encrypt(path, key)?;
        }
        let mut db = open_encrypted(path, key)?;
        if !is_readable(&db)? {
            // The key was lost. Kept apart in case the user can recover it.
            drop(db);
            let aside = with_suffix(path, &format!("{UNREADABLE_SUFFIX}-{}", seconds_now()));
            eprintln!(
                "{APP_NAME}: wrong key, history moved to {}",
                aside.display()
            );
            std::fs::rename(path, aside)?;
            create_private(path)?;
            db = open_encrypted(path, key)?;
        }
        Ok(Store::init(db, max_entries, max_total)?)
    }

    /// A history that is forgotten when the application quits.
    pub fn in_memory(max_entries: usize, max_total: u64) -> rusqlite::Result<Store> {
        Store::init(Connection::open_in_memory()?, max_entries, max_total)
    }

    fn init(db: Connection, max_entries: usize, max_total: u64) -> rusqlite::Result<Store> {
        db.busy_timeout(BUSY_TIMEOUT)?;
        db.execute_batch(SCHEMA)?;
        if db.query_row(HAS_USED_AT, [], |row| row.get::<_, i64>(0))? == 0 {
            db.execute_batch(ADD_USED_AT)?;
        }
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

    /// Deletes the entries that have not been used for `max_age`, except the
    /// pinned ones. Returns how many there were.
    pub fn delete_expired(&self, max_age: Duration) -> rusqlite::Result<usize> {
        let seconds = i64::try_from(max_age.as_secs()).unwrap_or(i64::MAX);
        self.db.execute(DELETE_EXPIRED, [seconds])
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

/// Whether there is a history that cannot be read without its key.
pub fn is_encrypted(path: &Path) -> bool {
    let has_content = std::fs::metadata(path).is_ok_and(|file| file.len() > 0);
    has_content && !is_plain(path).unwrap_or(false)
}

fn is_plain(path: &Path) -> std::io::Result<bool> {
    let mut header = Vec::new();
    File::open(path)?
        .take(PLAIN_HEADER.len() as u64)
        .read_to_end(&mut header)?;
    Ok(header == PLAIN_HEADER)
}

fn create_private(path: &Path) -> std::io::Result<()> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(FILE_MODE)
        .open(path)?
        .set_permissions(Permissions::from_mode(FILE_MODE))
}

fn raw_key(key: &Key) -> String {
    format!("x'{}'", key.as_hex())
}

fn open_encrypted(path: &Path, key: &Key) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(BUSY_TIMEOUT)?;
    db.pragma_update(None, "key", raw_key(key))?;
    Ok(db)
}

/// SQLCipher does not check the key until something is read.
fn is_readable(db: &Connection) -> rusqlite::Result<bool> {
    match db.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(())) {
        Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) => Ok(false),
        result => result.map(|()| true),
    }
}

/// Replaces the file with an encrypted copy and overwrites the original.
fn encrypt(path: &Path, key: &Key) -> Result<(), Box<dyn Error>> {
    let copy = with_suffix(path, MIGRATION_SUFFIX);
    // Left behind if a previous attempt was interrupted.
    if copy.exists() {
        std::fs::remove_file(&copy)?;
    }
    create_private(&copy)?;
    let copy_name = copy.to_str().ok_or("the path is not valid UTF-8")?;
    let db = Connection::open(path)?;
    db.busy_timeout(BUSY_TIMEOUT)?;
    db.execute(
        "ATTACH DATABASE ?1 AS encrypted KEY ?2",
        params![copy_name, raw_key(key)],
    )?;
    db.execute_batch("PRAGMA encrypted.auto_vacuum = FULL;")?;
    db.query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(()))?;
    db.execute_batch("DETACH DATABASE encrypted;")?;
    db.close().map_err(|(_, e)| e)?;

    let mut original = OpenOptions::new().write(true).open(path)?;
    File::open(&copy)?.sync_all()?;
    std::fs::rename(&copy, path)?;
    let mut left = original.metadata()?.len();
    let zeros = vec![0; WIPE_CHUNK];
    while left > 0 {
        let length = left.min(WIPE_CHUNK as u64);
        original.write_all(&zeros[..length as usize])?;
        left -= length;
    }
    Ok(original.sync_all()?)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{suffix}"));
    name.into()
}

fn seconds_now() -> u64 {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
    elapsed.unwrap_or_default().as_secs()
}
