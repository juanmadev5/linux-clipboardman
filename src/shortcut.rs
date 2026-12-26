//! Registers the global shortcut with the desktop itself, which is the only way
//! that works on both X11 and Wayland.

use crate::consts::DISPLAY_NAME;
use gtk::gio::prelude::*;
use gtk::{gio, glib};
use std::error::Error;
use std::process::Command;

const SUPER_V: &str = "<Super>v";
/// MATE ignores bindings written with the Super modifier.
const MOD4_V: &str = "<Mod4>v";
const ENV_DESKTOP: &str = "XDG_CURRENT_DESKTOP";
const SLOT_PREFIX: &str = "custom";
const MAX_SLOTS: usize = 100;

const GNOME_SHELL_SCHEMA: &str = "org.gnome.shell.keybindings";
const GNOME_MESSAGE_TRAY_KEY: &str = "toggle-message-tray";

const XFCONF_QUERY: &str = "xfconf-query";
const XFCE_CHANNEL: &str = "xfce4-keyboard-shortcuts";
const XFCE_PROPERTY: &str = "/commands/custom/<Super>v";

const NO_FREE_SLOT: &str = "no free custom shortcut slot";
const ALREADY_USED: &str = "the shortcut is already used by another command";

/// How a desktop stores custom shortcuts in GSettings.
struct SettingsLayout {
    schema: &'static str,
    path_prefix: &'static str,
    command_key: &'static str,
    binding: &'static str,
    binding_is_list: bool,
    list: Option<SlotList>,
}

struct SlotList {
    schema: &'static str,
    key: &'static str,
    holds_full_paths: bool,
}

const NAME_KEY: &str = "name";
const BINDING_KEY: &str = "binding";

static CINNAMON: SettingsLayout = SettingsLayout {
    schema: "org.cinnamon.desktop.keybindings.custom-keybinding",
    path_prefix: "/org/cinnamon/desktop/keybindings/custom-keybindings/",
    command_key: "command",
    binding: SUPER_V,
    binding_is_list: true,
    list: Some(SlotList {
        schema: "org.cinnamon.desktop.keybindings",
        key: "custom-list",
        holds_full_paths: false,
    }),
};
static GNOME: SettingsLayout = SettingsLayout {
    schema: "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding",
    path_prefix: "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/",
    command_key: "command",
    binding: SUPER_V,
    binding_is_list: false,
    list: Some(SlotList {
        schema: "org.gnome.settings-daemon.plugins.media-keys",
        key: "custom-keybindings",
        holds_full_paths: true,
    }),
};
static MATE: SettingsLayout = SettingsLayout {
    schema: "org.mate.control-center.keybinding",
    path_prefix: "/org/mate/desktop/keybindings/",
    command_key: "action",
    binding: MOD4_V,
    binding_is_list: false,
    list: None,
};

enum Backend {
    Settings(&'static SettingsLayout),
    Xfce,
}

pub struct Shortcut {
    backend: Backend,
    command: String,
}

impl Shortcut {
    /// Returns `None` on desktops whose shortcuts cannot be managed.
    pub fn new(executable: &str) -> Option<Shortcut> {
        let desktops = std::env::var(ENV_DESKTOP)
            .unwrap_or_default()
            .to_lowercase();
        let backend = desktops.split(':').find_map(|desktop| match desktop {
            "x-cinnamon" | "cinnamon" => Some(Backend::Settings(&CINNAMON)),
            "gnome" | "unity" | "budgie" | "pantheon" => Some(Backend::Settings(&GNOME)),
            "mate" => Some(Backend::Settings(&MATE)),
            "xfce" => Some(Backend::Xfce),
            _ => None,
        })?;
        let is_available = match &backend {
            Backend::Settings(layout) => {
                has_schema(layout.schema)
                    && layout.list.as_ref().is_none_or(|l| has_schema(l.schema))
            }
            Backend::Xfce => glib::find_program_in_path(XFCONF_QUERY).is_some(),
        };
        let command = glib::shell_quote(executable);
        is_available.then(|| Shortcut {
            backend,
            command: command.to_string_lossy().into_owned(),
        })
    }

    pub fn is_enabled(&self) -> bool {
        match &self.backend {
            Backend::Settings(layout) => layout.own_slot().is_some(),
            Backend::Xfce => xfce_command().is_some_and(|command| command == self.command),
        }
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<(), Box<dyn Error>> {
        match &self.backend {
            Backend::Settings(layout) => {
                if enabled {
                    layout.enable(&self.command)?;
                } else {
                    layout.disable()?;
                }
                if std::ptr::eq(*layout, &GNOME) {
                    reserve_gnome_binding(enabled)?;
                }
                gio::Settings::sync();
                Ok(())
            }
            Backend::Xfce if enabled => match xfce_command() {
                Some(command) if command != self.command => Err(ALREADY_USED.into()),
                _ => xfconf(&["--create", "--type", "string", "--set", &self.command]).map(drop),
            },
            Backend::Xfce if self.is_enabled() => xfconf(&["--reset"]).map(drop),
            Backend::Xfce => Ok(()),
        }
    }
}

impl SettingsLayout {
    fn slot(&self, index: usize) -> gio::Settings {
        let path = format!("{}{}/", self.path_prefix, slot_name(index));
        gio::Settings::with_path(self.schema, &path)
    }

    fn own_slot(&self) -> Option<usize> {
        (0..MAX_SLOTS).find(|index| {
            self.is_listed(*index) && self.slot(*index).string(NAME_KEY) == DISPLAY_NAME
        })
    }

    fn free_slot(&self) -> Option<usize> {
        (0..MAX_SLOTS).find(|index| {
            let is_listed = self.list.is_some() && self.is_listed(*index);
            !is_listed && self.slot(*index).string(self.command_key).is_empty()
        })
    }

    fn is_listed(&self, index: usize) -> bool {
        self.list
            .as_ref()
            .is_none_or(|list| list.read().contains(&list.entry(self, index)))
    }

    fn enable(&self, command: &str) -> Result<(), Box<dyn Error>> {
        let index = self
            .own_slot()
            .or_else(|| self.free_slot())
            .ok_or(NO_FREE_SLOT)?;
        let slot = self.slot(index);
        slot.set_string(NAME_KEY, DISPLAY_NAME)?;
        slot.set_string(self.command_key, command)?;
        if self.binding_is_list {
            slot.set_strv(BINDING_KEY, [self.binding])?;
        } else {
            slot.set_string(BINDING_KEY, self.binding)?;
        }
        // Desktops reload shortcuts when the list changes, so it goes last.
        if let Some(list) = &self.list {
            gio::Settings::sync();
            let entry = list.entry(self, index);
            let mut entries = list.read();
            entries.retain(|e| *e != entry);
            entries.push(entry);
            list.write(&entries)?;
        }
        Ok(())
    }

    fn disable(&self) -> Result<(), Box<dyn Error>> {
        let Some(index) = self.own_slot() else {
            return Ok(());
        };
        if let Some(list) = &self.list {
            let entry = list.entry(self, index);
            let mut entries = list.read();
            entries.retain(|e| *e != entry);
            list.write(&entries)?;
        }
        let slot = self.slot(index);
        for key in [BINDING_KEY, self.command_key, NAME_KEY] {
            slot.reset(key);
        }
        Ok(())
    }
}

impl SlotList {
    fn entry(&self, layout: &SettingsLayout, index: usize) -> String {
        if self.holds_full_paths {
            format!("{}{}/", layout.path_prefix, slot_name(index))
        } else {
            slot_name(index)
        }
    }

    fn read(&self) -> Vec<String> {
        to_strings(&gio::Settings::new(self.schema).strv(self.key))
    }

    fn write(&self, entries: &[String]) -> Result<(), Box<dyn Error>> {
        Ok(gio::Settings::new(self.schema).set_strv(self.key, entries)?)
    }
}

fn to_strings(values: &glib::StrV) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

fn slot_name(index: usize) -> String {
    format!("{SLOT_PREFIX}{index}")
}

fn has_schema(id: &str) -> bool {
    gio::SettingsSchemaSource::default().is_some_and(|source| source.lookup(id, true).is_some())
}

/// GNOME opens the message tray with Super+V by default; Super+M keeps doing it.
fn reserve_gnome_binding(reserve: bool) -> Result<(), Box<dyn Error>> {
    if !has_schema(GNOME_SHELL_SCHEMA) {
        return Ok(());
    }
    let settings = gio::Settings::new(GNOME_SHELL_SCHEMA);
    let without_ours = |bindings: Vec<String>| -> Vec<String> {
        let others = bindings.into_iter().filter(|binding| binding != SUPER_V);
        others.collect()
    };
    let current = to_strings(&settings.strv(GNOME_MESSAGE_TRAY_KEY));
    let remaining = without_ours(current.clone());
    if reserve {
        if remaining.len() != current.len() {
            settings.set_strv(GNOME_MESSAGE_TRAY_KEY, remaining)?;
        }
        return Ok(());
    }
    let default: Option<Vec<String>> = settings
        .default_value(GNOME_MESSAGE_TRAY_KEY)
        .and_then(|value| value.get());
    if default.is_some_and(|default| without_ours(default) == remaining) {
        settings.reset(GNOME_MESSAGE_TRAY_KEY);
    }
    Ok(())
}

fn xfce_command() -> Option<String> {
    xfconf(&[]).ok().map(|output| output.trim().to_string())
}

fn xfconf(args: &[&str]) -> Result<String, Box<dyn Error>> {
    let output = Command::new(XFCONF_QUERY)
        .args(["--channel", XFCE_CHANNEL, "--property", XFCE_PROPERTY])
        .args(args)
        .output()?;
    if output.status.success() {
        Ok(String::from_utf8(output.stdout)?)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into())
    }
}
