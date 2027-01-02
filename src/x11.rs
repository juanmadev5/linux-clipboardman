use crate::mime;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::error::Error;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask,
    KEY_PRESS_EVENT, KEY_RELEASE_EVENT, KeyButMask, PropMode, SelectionNotifyEvent, Window,
    WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD,
        TARGETS,
        CLIPBOARDMAN_TARGETS,
        PASSWORD_HINT: mime::PASSWORD_HINT.as_bytes(),
        _NET_SUPPORTING_WM_CHECK,
        _NET_ACTIVE_WINDOW,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DIALOG,
    }
}

const KEYSYM_V: u32 = 0x0076;
const KEYSYM_CONTROL_L: u32 = 0xffe3;
const KEYSYM_SHIFT_L: u32 = 0xffe1;
/// Position of the V key on PC keyboards, for layouts without a Latin "v".
const FALLBACK_KEYCODE_V: u8 = 55;

/// Window managers always honor activation requests that come from pagers.
const SOURCE_PAGER: u32 = 2;

const REPLY_POLL: Duration = Duration::from_millis(5);
const REPLY_ATTEMPTS: usize = 400;
const MAX_TARGETS: u32 = 1024;

const FOCUS_POLL: Duration = Duration::from_millis(15);
const FOCUS_ATTEMPTS: usize = 70;
const FOCUS_SETTLE: Duration = Duration::from_millis(40);

/// Terminals where Ctrl+V does not paste but Ctrl+Shift+V does.
const TERMINALS: [&str; 17] = [
    "terminal",
    "konsole",
    "kitty",
    "alacritty",
    "wezterm",
    "tilix",
    "terminator",
    "ghostty",
    "ptyxis",
    "org.gnome.console",
    "kgx",
    "guake",
    "tilda",
    "yakuake",
    "terminology",
    "cool-retro-term",
    "foot",
];
/// Terminals without a default key binding to paste the clipboard.
const UNSUPPORTED_TERMINALS: [&str; 2] = ["xterm", "urxvt"];

enum PasteKeys {
    CtrlV,
    CtrlShiftV,
    Unsupported,
}

pub struct X11 {
    connection: RustConnection,
    root: Window,
    atoms: Atoms,
    replies: RefCell<Vec<SelectionNotifyEvent>>,
    last_owner: Cell<Option<Window>>,
}

impl X11 {
    pub fn connect() -> Result<X11, Box<dyn Error>> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection.setup().roots[screen].root;
        let atoms = Atoms::new(&connection)?.reply()?;
        Ok(X11 {
            connection,
            root,
            atoms,
            replies: RefCell::default(),
            last_owner: Cell::default(),
        })
    }

    pub fn clipboard_owner(&self) -> Result<Option<Window>, Box<dyn Error>> {
        let selection = self.atoms.CLIPBOARD;
        let reply = self.connection.get_selection_owner(selection)?.reply()?;
        Ok((reply.owner != NONE).then_some(reply.owner))
    }

    pub fn remember_clipboard_owner(&self) {
        if let Ok(Some(owner)) = self.clipboard_owner() {
            self.last_owner.set(Some(owner));
        }
    }

    /// Whether the last owner of the clipboard is still running. If so, it has
    /// emptied the clipboard on purpose, as password managers do.
    pub fn is_last_owner_alive(&self) -> bool {
        self.last_owner.get().is_some_and(|window| {
            let request = self.connection.get_window_attributes(window);
            request.is_ok_and(|cookie| cookie.reply().is_ok())
        })
    }

    /// Whether the window manager has taken over the clipboard, which it does
    /// when the application that owned it quits.
    pub fn is_clipboard_held_by_window_manager(&self) -> bool {
        let client = |window: Window| window & !self.connection.setup().resource_id_mask;
        let manager = self.window_property(self.atoms._NET_SUPPORTING_WM_CHECK);
        match (self.clipboard_owner(), manager) {
            (Ok(Some(owner)), Some(manager)) => client(owner) == client(manager),
            _ => false,
        }
    }

    /// GDK hides targets that are not MIME types, such as the password hint, so
    /// they are requested here. Without an answer the content counts as secret.
    pub async fn is_clipboard_secret(&self) -> bool {
        match self.clipboard_targets().await {
            Ok(Some(targets)) => targets.contains(&self.atoms.PASSWORD_HINT),
            _ => true,
        }
    }

    async fn clipboard_targets(&self) -> Result<Option<Vec<Atom>>, Box<dyn Error>> {
        // A window for each request tells late replies to older requests apart.
        let window = self.connection.generate_id()?;
        self.connection.create_window(
            COPY_DEPTH_FROM_PARENT,
            window,
            self.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )?;
        let property = self.atoms.CLIPBOARDMAN_TARGETS;
        self.connection.convert_selection(
            window,
            self.atoms.CLIPBOARD,
            self.atoms.TARGETS,
            property,
            CURRENT_TIME,
        )?;
        self.connection.flush()?;
        let mut targets = None;
        for _ in 0..REPLY_ATTEMPTS {
            if let Some(reply) = self.take_selection_reply(window)? {
                if reply.property == property {
                    let value = self
                        .connection
                        .get_property(false, window, property, AtomEnum::ANY, 0, MAX_TARGETS)?
                        .reply()?;
                    targets = value.value32().map(Iterator::collect);
                }
                break;
            }
            glib::timeout_future(REPLY_POLL).await;
        }
        self.connection.destroy_window(window)?;
        self.connection.flush()?;
        Ok(targets)
    }

    /// Replies are shared because several requests can be waiting at once.
    fn take_selection_reply(
        &self,
        window: Window,
    ) -> Result<Option<SelectionNotifyEvent>, Box<dyn Error>> {
        let mut replies = self.replies.borrow_mut();
        while let Some(event) = self.connection.poll_for_event()? {
            if let Event::SelectionNotify(reply) = event {
                replies.push(reply);
            }
        }
        let position = replies.iter().position(|reply| reply.requestor == window);
        Ok(position.map(|position| replies.swap_remove(position)))
    }

    /// Dialogs are centered and kept out of the taskbar by window managers.
    pub fn mark_as_dialog(&self, window: Window) -> Result<(), Box<dyn Error>> {
        self.connection.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[self.atoms._NET_WM_WINDOW_TYPE_DIALOG],
        )?;
        Ok(self.connection.sync()?)
    }

    pub fn active_window(&self) -> Option<Window> {
        self.window_property(self.atoms._NET_ACTIVE_WINDOW)
    }

    fn window_property(&self, property: Atom) -> Option<Window> {
        self.connection
            .get_property(false, self.root, property, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
            .filter(|window| *window != NONE)
    }

    pub fn activate(&self, window: Window, time: u32) -> Result<(), Box<dyn Error>> {
        let data = [SOURCE_PAGER, time, 0, 0, 0];
        let event = ClientMessageEvent::new(32, window, self.atoms._NET_ACTIVE_WINDOW, data);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        self.connection.send_event(false, self.root, mask, event)?;
        Ok(self.connection.flush()?)
    }

    /// Sends the paste shortcut once `target` is focused again, or gives up so
    /// that nothing is ever pasted into another window.
    pub async fn paste_into(&self, target: Window) -> Result<(), Box<dyn Error>> {
        for _ in 0..FOCUS_ATTEMPTS {
            if self.active_window() == Some(target) && !self.is_modifier_pressed()? {
                glib::timeout_future(FOCUS_SETTLE).await;
                return self.send_paste_keys(target);
            }
            glib::timeout_future(FOCUS_POLL).await;
        }
        Ok(())
    }

    fn is_modifier_pressed(&self) -> Result<bool, Box<dyn Error>> {
        let pressed = self.connection.query_pointer(self.root)?.reply()?.mask;
        let modifiers =
            KeyButMask::SHIFT | KeyButMask::CONTROL | KeyButMask::MOD1 | KeyButMask::MOD4;
        Ok(u16::from(pressed) & u16::from(modifiers) != 0)
    }

    fn send_paste_keys(&self, target: Window) -> Result<(), Box<dyn Error>> {
        let control = self.keycode(KEYSYM_CONTROL_L)?;
        let v = self.keycode(KEYSYM_V)?.or(Some(FALLBACK_KEYCODE_V));
        let shift = self.keycode(KEYSYM_SHIFT_L)?;
        let keys: Vec<u8> = match self.paste_keys(target)? {
            PasteKeys::CtrlV => [control, v].into_iter().flatten().collect(),
            PasteKeys::CtrlShiftV => [control, shift, v].into_iter().flatten().collect(),
            PasteKeys::Unsupported => return Ok(()),
        };
        let press = keys.iter().map(|key| (KEY_PRESS_EVENT, *key));
        let release = keys.iter().rev().map(|key| (KEY_RELEASE_EVENT, *key));
        for (event, key) in press.chain(release) {
            self.connection
                .xtest_fake_input(event, key, CURRENT_TIME, self.root, 0, 0, 0)?;
        }
        Ok(self.connection.flush()?)
    }

    fn paste_keys(&self, window: Window) -> Result<PasteKeys, Box<dyn Error>> {
        let reply = self
            .connection
            .get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)?
            .reply()?;
        let class = String::from_utf8_lossy(&reply.value).to_lowercase();
        let is_any_of = |names: &[&str]| names.iter().any(|name| class.contains(name));
        Ok(if is_any_of(&UNSUPPORTED_TERMINALS) {
            PasteKeys::Unsupported
        } else if is_any_of(&TERMINALS) {
            PasteKeys::CtrlShiftV
        } else {
            PasteKeys::CtrlV
        })
    }

    fn keycode(&self, keysym: u32) -> Result<Option<u8>, Box<dyn Error>> {
        let setup = self.connection.setup();
        let first = setup.min_keycode;
        let count = setup.max_keycode - first + 1;
        let mapping = self
            .connection
            .get_keyboard_mapping(first, count)?
            .reply()?;
        let per_keycode = usize::from(mapping.keysyms_per_keycode).max(1);
        let index = mapping
            .keysyms
            .chunks(per_keycode)
            .position(|keysyms| keysyms.contains(&keysym));
        Ok(index.map(|index| first + index as u8))
    }
}
