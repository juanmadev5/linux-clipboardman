use clipboardman::i18n::{Language, is_spanish_locale, set_language, strings};

#[test]
fn detects_spanish_locales() {
    for locale in ["es", "es_AR.UTF-8", "es@euro"] {
        assert!(is_spanish_locale(locale));
    }
    for locale in ["", "C.UTF-8", "en_US.UTF-8", "est_EE.UTF-8"] {
        assert!(!is_spanish_locale(locale));
    }
}

#[test]
fn language_codes_round_trip() {
    for language in Language::ALL {
        assert_eq!(Language::from_code(language.code()), Some(language));
    }
    assert_eq!(Language::from_code("fr"), None);
}

#[test]
fn explicit_language_overrides_the_locale() {
    set_language(Language::Spanish);
    assert_eq!(strings().settings, "Ajustes");
    set_language(Language::English);
    assert_eq!(strings().settings, "Settings");
}
