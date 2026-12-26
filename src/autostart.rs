use crate::consts::{APP_ICON, APP_ID, DISPLAY_NAME, FLAG_BACKGROUND};
use gtk::glib;
use std::io;
use std::path::PathBuf;

const AUTOSTART_DIR: &str = "autostart";

pub fn is_enabled() -> bool {
    path().exists()
}

pub fn set_enabled(enabled: bool, executable: &str) -> io::Result<()> {
    let path = path();
    if !enabled {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let exec = quote_exec(executable);
    std::fs::write(
        path,
        format!(
            "[Desktop Entry]\nType=Application\nName={DISPLAY_NAME}\nIcon={APP_ICON}\n\
             Exec={exec} {FLAG_BACKGROUND}\nTerminal=false\nNoDisplay=true\n"
        ),
    )
}

fn path() -> PathBuf {
    glib::user_config_dir()
        .join(AUTOSTART_DIR)
        .join(format!("{APP_ID}.desktop"))
}

/// Quotes a path as required by the Exec key of the Desktop Entry specification.
pub fn quote_exec(path: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
    if path.chars().all(is_plain) {
        return path.to_string();
    }
    let mut quoted = String::from('"');
    for c in path.chars() {
        match c {
            // Escaped once for the quoting rule and once for the string value.
            '"' | '`' | '$' => quoted.push_str("\\\\"),
            '\\' => quoted.push_str("\\\\\\"),
            '%' => quoted.push('%'),
            _ => {}
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}
