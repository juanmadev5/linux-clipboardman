use crate::consts::APP_NAME;
use crate::i18n::Language;
use gtk::glib;
use std::error::Error;
use std::path::PathBuf;
use std::time::Duration;

const FILE_NAME: &str = "config.ini";
const GROUP: &str = "clipboardman";
const KEY_MAX_ENTRIES: &str = "max_entries";
const KEY_MAX_ITEM_MB: &str = "max_item_mb";
const KEY_MAX_TOTAL_MB: &str = "max_total_mb";
const KEY_MAX_AGE_DAYS: &str = "max_age_days";
const KEY_SKIP_SENSITIVE: &str = "skip_sensitive";
const KEY_AUTO_PASTE: &str = "auto_paste";
const KEY_LANGUAGE: &str = "language";

const DEFAULT_MAX_ENTRIES: u32 = 200;
const DEFAULT_MAX_ITEM_MB: u32 = 32;
const DEFAULT_MAX_TOTAL_MB: u32 = 512;
const DEFAULT_MAX_AGE_DAYS: u32 = 30;
const SECONDS_PER_DAY: u64 = 24 * 60 * 60;
const BYTES_PER_MB: u64 = 1024 * 1024;

pub struct Config {
    pub max_entries: usize,
    pub max_item: usize,
    pub max_total: u64,
    /// `None` to keep the entries forever.
    pub max_age: Option<Duration>,
    pub skip_sensitive: bool,
    pub auto_paste: bool,
    pub language: Language,
}

impl Config {
    pub fn load() -> Config {
        Config::from(&read_file())
    }
}

impl From<&glib::KeyFile> for Config {
    fn from(file: &glib::KeyFile) -> Config {
        let positive = |key: &str, default: u32| {
            file.integer(GROUP, key)
                .ok()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .unwrap_or(default)
        };
        let bytes = |key: &str, default: u32| u64::from(positive(key, default)) * BYTES_PER_MB;
        let max_age_days = match file.integer(GROUP, KEY_MAX_AGE_DAYS) {
            Ok(0) => None,
            _ => Some(positive(KEY_MAX_AGE_DAYS, DEFAULT_MAX_AGE_DAYS)),
        };
        Config {
            max_entries: positive(KEY_MAX_ENTRIES, DEFAULT_MAX_ENTRIES) as usize,
            max_item: bytes(KEY_MAX_ITEM_MB, DEFAULT_MAX_ITEM_MB) as usize,
            max_total: bytes(KEY_MAX_TOTAL_MB, DEFAULT_MAX_TOTAL_MB),
            max_age: max_age_days
                .map(|days| Duration::from_secs(u64::from(days) * SECONDS_PER_DAY)),
            skip_sensitive: file.boolean(GROUP, KEY_SKIP_SENSITIVE).unwrap_or(true),
            auto_paste: file.boolean(GROUP, KEY_AUTO_PASTE).unwrap_or(true),
            language: file
                .string(GROUP, KEY_LANGUAGE)
                .ok()
                .and_then(|code| Language::from_code(&code))
                .unwrap_or_default(),
        }
    }
}

pub fn is_first_run() -> bool {
    !path().exists()
}

pub fn save_language(language: Language) -> Result<(), Box<dyn Error>> {
    update(|file| file.set_string(GROUP, KEY_LANGUAGE, language.code()))
}

pub fn save_auto_paste(enabled: bool) -> Result<(), Box<dyn Error>> {
    update(|file| file.set_boolean(GROUP, KEY_AUTO_PASTE, enabled))
}

pub fn save_skip_sensitive(enabled: bool) -> Result<(), Box<dyn Error>> {
    update(|file| file.set_boolean(GROUP, KEY_SKIP_SENSITIVE, enabled))
}

fn update(change: impl FnOnce(&glib::KeyFile)) -> Result<(), Box<dyn Error>> {
    let file = read_file();
    change(&file);
    let path = path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    Ok(file.save_to_file(path)?)
}

fn path() -> PathBuf {
    glib::user_config_dir().join(APP_NAME).join(FILE_NAME)
}

fn read_file() -> glib::KeyFile {
    let path = path();
    let file = glib::KeyFile::new();
    if path.exists()
        && let Err(e) = file.load_from_file(&path, glib::KeyFileFlags::KEEP_COMMENTS)
    {
        eprintln!("{APP_NAME}: {}: {e}", path.display());
    }
    file
}
