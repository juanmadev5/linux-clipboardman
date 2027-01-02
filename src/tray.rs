use crate::consts::{APP_ICON, APP_ID, DISPLAY_NAME};
use crate::i18n::strings;
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};

const MAX_LABEL_CHARS: usize = 50;
const MAX_PINNED: usize = 10;
const MAX_RECENT: usize = 10;

const ICON_PINNED: &str = "starred-symbolic";
const ICON_CLEAR: &str = "edit-clear-all-symbolic";
const ICON_SETTINGS: &str = "preferences-system-symbolic";
const ICON_PAUSED: &str = "media-playback-pause-symbolic";
const ICON_QUIT: &str = "application-exit-symbolic";

#[derive(Clone, Copy, Debug)]
pub enum TrayAction {
    Toggle,
    Copy(i64),
    ClearUnpinned,
    TogglePause,
    OpenSettings,
    Quit,
}

pub struct TrayEvent {
    pub action: TrayAction,
    /// The desktop shows a busy cursor until this launch is reported as complete.
    pub startup_id: Option<String>,
}

pub struct TrayEntry {
    pub id: i64,
    pub label: String,
    pub pinned: bool,
}

pub struct Tray {
    events: async_channel::Sender<TrayEvent>,
    entries: Vec<TrayEntry>,
    is_paused: bool,
}

impl Tray {
    pub fn spawn(events: async_channel::Sender<TrayEvent>) -> Result<Handle<Tray>, ksni::Error> {
        let tray = Tray {
            events,
            entries: Vec::new(),
            is_paused: false,
        };
        // With autostart the panel may come up after us, so wait for it.
        tray.assume_sni_available(true).spawn()
    }

    pub fn set_entries(&mut self, entries: Vec<TrayEntry>) {
        self.entries = entries;
    }

    pub fn set_paused(&mut self, is_paused: bool) {
        self.is_paused = is_paused;
    }

    fn item(&self, label: String, icon: &str, action: TrayAction) -> MenuItem<Self> {
        StandardItem {
            label,
            icon_name: icon.to_string(),
            activate: Box::new(move |tray: &mut Self| tray.send(action)),
            ..Default::default()
        }
        .into()
    }

    fn send(&self, action: TrayAction) {
        let _ = self.events.try_send(TrayEvent {
            action,
            startup_id: ksni::current_xdg_activation_token(),
        });
    }

    fn entry_items(&self, pinned: bool, limit: usize) -> Vec<MenuItem<Self>> {
        let icon = if pinned { ICON_PINNED } else { "" };
        self.entries
            .iter()
            .filter(|entry| entry.pinned == pinned)
            .take(limit)
            .map(|entry| self.item(menu_label(&entry.label), icon, TrayAction::Copy(entry.id)))
            .collect()
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        APP_ID.to_string()
    }

    fn title(&self) -> String {
        DISPLAY_NAME.to_string()
    }

    fn icon_name(&self) -> String {
        if self.is_paused {
            ICON_PAUSED
        } else {
            APP_ICON
        }
        .to_string()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: DISPLAY_NAME.to_string(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayAction::Toggle);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let text = strings();
        let mut menu = vec![self.item(text.open.to_string(), APP_ICON, TrayAction::Toggle)];
        for section in [
            self.entry_items(true, MAX_PINNED),
            self.entry_items(false, MAX_RECENT),
        ] {
            if !section.is_empty() {
                menu.push(MenuItem::Separator);
                menu.extend(section);
            }
        }
        menu.push(MenuItem::Separator);
        menu.extend([
            CheckmarkItem {
                label: text.pause.to_string(),
                checked: self.is_paused,
                activate: Box::new(|tray: &mut Self| tray.send(TrayAction::TogglePause)),
                ..Default::default()
            }
            .into(),
            self.item(
                text.clear_unpinned.to_string(),
                ICON_CLEAR,
                TrayAction::ClearUnpinned,
            ),
            self.item(
                text.settings.to_string(),
                ICON_SETTINGS,
                TrayAction::OpenSettings,
            ),
            self.item(text.quit.to_string(), ICON_QUIT, TrayAction::Quit),
        ]);
        menu
    }
}

/// Fits an entry in one line and escapes underscores, which mark access keys.
pub fn menu_label(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut label: String = line.chars().take(MAX_LABEL_CHARS).collect();
    if label.len() < line.len() {
        label.push('…');
    }
    label.replace('_', "__")
}
