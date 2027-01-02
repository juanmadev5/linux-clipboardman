use std::sync::atomic::{AtomicU8, Ordering};

const LOCALE_VARS: [&str; 3] = ["LC_ALL", "LC_MESSAGES", "LANG"];
const SPANISH_PREFIX: &str = "es";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    Auto,
    English,
    Spanish,
}

impl Language {
    pub const ALL: [Language; 3] = [Language::Auto, Language::English, Language::Spanish];

    pub fn code(self) -> &'static str {
        match self {
            Language::Auto => "auto",
            Language::English => "en",
            Language::Spanish => "es",
        }
    }

    pub fn from_code(code: &str) -> Option<Language> {
        Language::ALL.into_iter().find(|l| l.code() == code)
    }

    pub fn label(self) -> &'static str {
        match self {
            Language::Auto => strings().automatic,
            Language::English => "English",
            Language::Spanish => "Español",
        }
    }
}

pub struct Strings {
    pub search: &'static str,
    pub empty_history: &'static str,
    pub no_results: &'static str,
    pub pin: &'static str,
    pub unpin: &'static str,
    pub delete: &'static str,
    pub clear_unpinned: &'static str,
    pub confirm_clear: &'static str,
    pub open: &'static str,
    pub settings: &'static str,
    pub back: &'static str,
    pub autostart: &'static str,
    pub shortcut: &'static str,
    pub shortcut_unsupported: &'static str,
    pub auto_paste: &'static str,
    pub skip_sensitive: &'static str,
    pub pause: &'static str,
    pub encrypted: &'static str,
    pub not_encrypted: &'static str,
    pub temporary: &'static str,
    pub language: &'static str,
    pub automatic: &'static str,
    pub quit: &'static str,
}

static ENGLISH: Strings = Strings {
    search: "Search the clipboard history…",
    empty_history: "Copy something and it will show up here",
    no_results: "No results",
    pin: "Pin (Ctrl+P)",
    unpin: "Unpin (Ctrl+P)",
    delete: "Delete (Shift+Delete)",
    clear_unpinned: "Clear all except pinned",
    confirm_clear: "Click again to confirm",
    open: "Open history",
    settings: "Settings",
    back: "Back",
    autostart: "Start with the session",
    shortcut: "Open with Super+V",
    shortcut_unsupported: "Add it in your desktop keyboard settings with this command:",
    auto_paste: "Paste automatically when choosing an entry",
    skip_sensitive: "Do not save keys, tokens or card numbers",
    pause: "Pause the history",
    encrypted: "The history is encrypted with a key kept in your keyring.",
    not_encrypted: "The history is not encrypted because this desktop has no keyring.",
    temporary: "The keyring could not be used, so what you copy now will be forgotten when you quit. Your saved history is intact.",
    language: "Language",
    automatic: "Automatic",
    quit: "Quit",
};

static SPANISH: Strings = Strings {
    search: "Buscar en el historial…",
    empty_history: "Copia algo y aparecerá aquí",
    no_results: "Sin resultados",
    pin: "Fijar (Ctrl+P)",
    unpin: "Dejar de fijar (Ctrl+P)",
    delete: "Borrar (Mayús+Supr)",
    clear_unpinned: "Borrar todo excepto los fijados",
    confirm_clear: "Pulsa otra vez para confirmar",
    open: "Abrir historial",
    settings: "Ajustes",
    back: "Volver",
    autostart: "Iniciar con la sesión",
    shortcut: "Abrir con Super+V",
    shortcut_unsupported: "Añádelo en los ajustes de teclado de tu escritorio con este comando:",
    auto_paste: "Pegar automáticamente al elegir un elemento",
    skip_sensitive: "No guardar claves, tokens ni tarjetas",
    pause: "Pausar el historial",
    encrypted: "El historial está cifrado con una clave guardada en tu llavero.",
    not_encrypted: "El historial no está cifrado porque este escritorio no tiene llavero.",
    temporary: "No se pudo usar el llavero: lo que copies ahora se olvidará al salir. Tu historial guardado sigue intacto.",
    language: "Idioma",
    automatic: "Automático",
    quit: "Salir",
};

static ACTIVE: AtomicU8 = AtomicU8::new(Language::Auto as u8);

pub fn set_language(language: Language) {
    ACTIVE.store(language as u8, Ordering::Relaxed);
}

pub fn strings() -> &'static Strings {
    let active = ACTIVE.load(Ordering::Relaxed);
    let is_spanish = active == Language::Spanish as u8
        || (active == Language::Auto as u8 && is_spanish_locale(&current_locale()));
    if is_spanish { &SPANISH } else { &ENGLISH }
}

fn current_locale() -> String {
    LOCALE_VARS
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}

pub fn is_spanish_locale(locale: &str) -> bool {
    locale.split(['_', '.', '@']).next() == Some(SPANISH_PREFIX)
}
