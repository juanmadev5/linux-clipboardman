use clipboardman::clip::Clip;
use clipboardman::store::Store;
use std::collections::HashSet;
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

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
    let store = Store::open(&dir.join("history.db"), max_entries, max_total).unwrap();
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
    s.store = Store::open(&path, 10, 1000).unwrap();
    assert_eq!(previews(&s), ["persistent"]);
}
