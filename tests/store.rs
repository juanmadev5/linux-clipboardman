use clipboardman::clip::Clip;
use clipboardman::keyring::Key;
use clipboardman::store::{Store, is_encrypted};
use std::collections::HashSet;
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

struct TempStore {
    store: Store,
    dir: PathBuf,
}

impl Deref for TempStore {
    type Target = Store;
    fn deref(&self) -> &Store {
        &self.store
    }
}

impl DerefMut for TempStore {
    fn deref_mut(&mut self) -> &mut Store {
        &mut self.store
    }
}

impl Drop for TempStore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn store(max_entries: usize, max_total: u64) -> TempStore {
    let unique = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("clipboardman-{}-{unique}", std::process::id()));
    let store = Store::open(&dir.join("history.db"), None, max_entries, max_total).unwrap();
    TempStore { store, dir }
}

fn text(s: &str) -> Clip {
    Clip::new(Some(s.into()), vec![]).unwrap()
}

fn add(s: &mut TempStore, t: &str) -> i64 {
    let c = text(t);
    s.add(&c, &c.text_preview(), None).unwrap()
}

fn previews(s: &TempStore) -> Vec<String> {
    s.list().unwrap().into_iter().map(|e| e.preview).collect()
}

#[test]
fn repeated_clip_moves_to_top_without_duplicating() {
    let mut s = store(10, 1000);
    let a = add(&mut s, "a");
    add(&mut s, "b");
    assert_eq!(add(&mut s, "a"), a);
    assert_eq!(previews(&s), ["a", "b"]);
    assert_eq!(s.load(a).unwrap(), Some(text("a")));
}

#[test]
fn limits_spare_pinned_and_newest_entries() {
    let mut s = store(2, 1000);
    let a = add(&mut s, "a");
    s.toggle_pin(a).unwrap();
    for t in ["b", "c", "d"] {
        add(&mut s, t);
    }
    assert_eq!(previews(&s), ["a", "d", "c"]);

    let mut s = store(10, 5);
    add(&mut s, "abc");
    add(&mut s, "123456789");
    assert_eq!(previews(&s), ["123456789"]);
}

#[test]
fn delete_and_delete_unpinned() {
    let mut s = store(10, 1000);
    let a = add(&mut s, "a");
    let b = add(&mut s, "b");
    add(&mut s, "c");
    s.toggle_pin(a).unwrap();
    s.delete(b).unwrap();
    assert_eq!(s.load(b).unwrap(), None);
    s.delete_unpinned().unwrap();
    assert_eq!(previews(&s), ["a"]);
}

#[test]
fn search_covers_the_full_text() {
    let mut s = store(10, 100_000);
    let long = add(&mut s, &format!("{}\n\n\n\nÜBER CAFÉ", "x\n".repeat(50)));
    add(&mut s, "something else");
    assert_eq!(s.search("über café").unwrap(), HashSet::from([long]));
    assert!(s.search("missing").unwrap().is_empty());
}

#[test]
fn database_is_private_and_persistent() {
    let mut s = store(10, 1000);
    add(&mut s, "persistent");
    let path = s.dir.join("history.db");
    let mode = |p| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(path.clone()), 0o600);
    assert_eq!(mode(s.dir.clone()), 0o700);
    s.store = Store::open(&path, None, 10, 1000).unwrap();
    assert_eq!(previews(&s), ["persistent"]);
}

#[test]
fn plain_history_is_encrypted_without_losing_entries() {
    let mut s = store(10, 1000);
    let pinned = add(&mut s, "visible secret");
    s.toggle_pin(pinned).unwrap();
    add(&mut s, "b");
    let path = s.dir.join("history.db");
    assert!(!is_encrypted(&path));

    let key = Key::generate().unwrap();
    for _ in 0..2 {
        s.store = Store::open(&path, Some(&key), 10, 1000).unwrap();
        assert_eq!(previews(&s), ["visible secret", "b"]);
        assert!(s.list().unwrap()[0].pinned);
        assert_eq!(s.load(pinned).unwrap(), Some(text("visible secret")));
    }
    assert!(is_encrypted(&path));
    let files: Vec<PathBuf> = std::fs::read_dir(&s.dir)
        .unwrap()
        .map(|file| file.unwrap().path())
        .collect();
    assert_eq!(files, std::slice::from_ref(&path));
    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.windows(6).any(|bytes| bytes == b"secret"));
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn history_with_another_key_is_kept_apart() {
    let mut s = store(10, 1000);
    let path = s.dir.join("history.db");
    let (old, new) = (Key::generate().unwrap(), Key::generate().unwrap());
    s.store = Store::open(&path, Some(&old), 10, 1000).unwrap();
    add(&mut s, "a");
    s.store = Store::open(&path, Some(&new), 10, 1000).unwrap();
    assert!(previews(&s).is_empty());
    let aside = std::fs::read_dir(&s.dir)
        .unwrap()
        .map(|file| file.unwrap().path())
        .find(|file| *file != path)
        .unwrap();
    s.store = Store::open(&aside, Some(&old), 10, 1000).unwrap();
    assert_eq!(previews(&s), ["a"]);
}

#[test]
fn only_old_unpinned_entries_expire() {
    let mut s = store(10, 1000);
    let pinned = add(&mut s, "pinned");
    s.toggle_pin(pinned).unwrap();
    add(&mut s, "old");
    assert_eq!(s.delete_expired(Duration::from_secs(60)).unwrap(), 0);
    std::thread::sleep(Duration::from_millis(2100));
    add(&mut s, "new");
    assert_eq!(s.delete_expired(Duration::from_secs(1)).unwrap(), 1);
    assert_eq!(previews(&s), ["pinned", "new"]);
}
