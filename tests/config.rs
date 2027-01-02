use clipboardman::config::Config;
use clipboardman::i18n::Language;
use gtk::glib;

fn parse(data: &str) -> Config {
    let file = glib::KeyFile::new();
    file.load_from_data(data, glib::KeyFileFlags::NONE).unwrap();
    Config::from(&file)
}

#[test]
fn reads_values_and_rejects_invalid_ones() {
    let config =
        parse("[clipboardman]\nmax_entries=5\nmax_item_mb=-3\nauto_paste=false\nlanguage=es\n");
    assert_eq!(config.max_entries, 5);
    assert_eq!(config.max_item, 32 << 20);
    assert!(!config.auto_paste);
    assert_eq!(config.language, Language::Spanish);
}

#[test]
fn missing_file_uses_defaults() {
    let config = Config::from(&glib::KeyFile::new());
    assert_eq!(config.max_entries, 200);
    assert!(config.auto_paste);
    assert_eq!(config.language, Language::Auto);
}

#[test]
fn entries_expire_unless_disabled() {
    let days = |data: &str| parse(data).max_age.map(|age| age.as_secs() / 86_400);
    assert_eq!(days("[clipboardman]\n"), Some(30));
    assert_eq!(days("[clipboardman]\nmax_age_days=7\n"), Some(7));
    assert_eq!(days("[clipboardman]\nmax_age_days=0\n"), None);
    assert_eq!(days("[clipboardman]\nmax_age_days=-1\n"), Some(30));
}
