use crate::clip::{Clip, ClipEvent, Kind};
use crate::config::{self, Config};
use crate::consts::{APP_ID, APP_NAME, ENV_WAYLAND_DISPLAY, FLAG_BACKGROUND};
use crate::gdk_clipboard::GdkClipboard;
use crate::i18n::{self, Language};
use crate::keyring::{self, KeyringError};
use crate::sensitive::is_sensitive;
use crate::shortcut::Shortcut;
use crate::store::{self, Store};
use crate::thumbnail::Thumbnail;
use crate::tray::{Tray, TrayAction, TrayEntry, TrayEvent};
use crate::ui::{Delegate, Protection, SettingsState, ShortcutState, Ui, UiAction};
use crate::wayland_clipboard::{Probe, WaylandClipboard};
use crate::x11::X11;
use crate::{autostart, mime};
use gdk4_x11::{X11Surface, x11_get_server_time};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::error::Error;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const DATABASE_FILE: &str = "history.db";
const GDK_BACKEND_X11: &str = "x11";
const GDK_BACKEND_WAYLAND: &str = "wayland";
const ENV_RENDERER: &str = "GSK_RENDERER";
/// Avoids loading the GPU driver for a small window that is hidden most of the time.
const SOFTWARE_RENDERER: &str = "cairo";
/// GDK loads the GPU driver on startup even if the renderer does not use it.
const ENV_DISABLED_FEATURES: &str = "GDK_DISABLE";
const GPU_FEATURES: &str = "gl,vulkan";
const EXPIRY_CHECK: Duration = Duration::from_secs(60 * 60);
const ACTIVATION_RETRY: Duration = Duration::from_millis(150);

const INTERFACE_SCHEMA: &str = "org.gnome.desktop.interface";
const COLOR_SCHEME_KEY: &str = "color-scheme";
const PREFER_DARK_PROPERTY: &str = "gtk-application-prefer-dark-theme";
const PREFER_DARK: &str = "prefer-dark";
/// Added in GTK 4.16.
const FONT_RENDERING_PROPERTY: &str = "gtk-font-rendering";
const FONT_RENDERING_MANUAL: &str = "manual";

enum Backend {
    Gdk(GdkClipboard),
    Wayland(WaylandClipboard),
}

struct App {
    gtk_app: gtk::Application,
    executable: String,
    store: RefCell<Store>,
    protection: Protection,
    is_paused: Cell<bool>,
    config: RefCell<Config>,
    backend: Backend,
    x11: Option<Rc<X11>>,
    /// Synthetic key presses only reach other windows in X11 sessions.
    can_paste: bool,
    shortcut: Option<Shortcut>,
    tray: Option<ksni::blocking::Handle<Tray>>,
    ui: RefCell<Option<Rc<Ui>>>,
    is_list_outdated: Cell<bool>,
    /// The entry the clipboard holds, if it was recorded.
    current: Cell<Option<i64>>,
    /// Fingerprint of the last secret, because a copy without the hint can stay
    /// in the clipboard after the password manager quits.
    last_secret: RefCell<Option<String>>,
    previous_window: Cell<Option<u32>>,
    _hold: gio::ApplicationHoldGuard,
}

pub fn run() -> glib::ExitCode {
    if std::env::var_os(ENV_RENDERER).is_none() {
        // SAFETY: no other thread has been started yet.
        unsafe {
            std::env::set_var(ENV_RENDERER, SOFTWARE_RENDERER);
            if std::env::var_os(ENV_DISABLED_FEATURES).is_none() {
                std::env::set_var(ENV_DISABLED_FEATURES, GPU_FEATURES);
            }
        }
    }
    // Resolved now because a package upgrade can replace the file later.
    let executable = std::env::current_exe()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| APP_NAME.to_string());

    let gtk_app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    let is_wayland = std::env::var_os(ENV_WAYLAND_DISPLAY).is_some();
    let probe = is_wayland.then(Probe::new).flatten();
    gdk::set_allowed_backends(match probe {
        Some(_) => GDK_BACKEND_WAYLAND,
        None => GDK_BACKEND_X11,
    });

    let probe = Cell::new(probe);
    let running: Rc<RefCell<Option<Rc<App>>>> = Rc::default();
    let app_slot = running.clone();
    gtk_app.connect_startup(move |gtk_app| {
        match App::start(gtk_app, executable.clone(), is_wayland, probe.take()) {
            Ok(app) => *app_slot.borrow_mut() = Some(app),
            Err(e) => eprintln!("{APP_NAME}: {e}"),
        }
    });
    gtk_app.connect_command_line(move |_, command_line| {
        let Some(app) = running.borrow().clone() else {
            return glib::ExitCode::FAILURE;
        };
        let is_background = command_line
            .arguments()
            .iter()
            .any(|argument| argument == FLAG_BACKGROUND);
        if !is_background {
            app.toggle();
        }
        glib::ExitCode::SUCCESS
    });
    gtk_app.run()
}

impl App {
    fn start(
        gtk_app: &gtk::Application,
        executable: String,
        is_wayland: bool,
        probe: Option<Probe>,
    ) -> Result<Rc<App>, Box<dyn Error>> {
        let display = gdk::Display::default().ok_or("no display")?;
        let is_first_run = config::is_first_run();
        let config = Config::load();
        i18n::set_language(config.language);
        let database = glib::user_data_dir().join(APP_NAME).join(DATABASE_FILE);
        let (store, protection) = open_store(&database, &config)?;

        let (clip_sender, clip_events) = async_channel::unbounded();
        let (backend, x11) = match probe {
            Some(probe) => {
                let clipboard = probe.start(config.max_item, clip_sender)?;
                (Backend::Wayland(clipboard), None)
            }
            None => {
                let x11 = Rc::new(X11::connect()?);
                let on_event = move |event| drop(clip_sender.try_send(event));
                let clipboard = GdkClipboard::new(
                    display.clipboard(),
                    x11.clone(),
                    config.max_item,
                    is_wayland,
                    on_event,
                );
                (Backend::Gdk(clipboard), Some(x11))
            }
        };

        let (tray_sender, tray_events) = async_channel::unbounded();
        let tray = Tray::spawn(tray_sender);
        let tray = tray.inspect_err(|e| eprintln!("{APP_NAME}: {e}")).ok();

        let app = Rc::new(App {
            gtk_app: gtk_app.clone(),
            shortcut: Shortcut::new(&executable),
            executable,
            store: RefCell::new(store),
            protection,
            is_paused: Cell::default(),
            config: RefCell::new(config),
            backend,
            can_paste: x11.is_some() && !is_wayland,
            x11,
            tray,
            ui: RefCell::default(),
            is_list_outdated: Cell::default(),
            current: Cell::default(),
            last_secret: RefCell::default(),
            previous_window: Cell::default(),
            _hold: gtk_app.hold(),
        });
        follow_color_scheme(&display);
        sharpen_text(&display);
        Ui::load_style(&display);
        app.rebuild_ui();
        app.delete_expired();
        app.refresh();
        app.watch_expiry();
        if is_first_run {
            app.log_error(app.set_up_first_run());
        }

        app.forward(clip_events, App::on_clip_event);
        app.forward(tray_events, App::on_tray_event);
        Ok(app)
    }

    fn forward<T: 'static>(self: &Rc<Self>, events: async_channel::Receiver<T>, to: fn(&App, T)) {
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(event) = events.recv().await {
                let Some(app) = app.upgrade() else { return };
                to(&app, event);
            }
        });
    }

    fn watch_expiry(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        glib::timeout_add_local(EXPIRY_CHECK, move || {
            let Some(app) = app.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if app.delete_expired() {
                app.refresh();
            }
            glib::ControlFlow::Continue
        });
    }

    /// Returns whether there was something to delete.
    fn delete_expired(&self) -> bool {
        let Some(max_age) = self.config.borrow().max_age else {
            return false;
        };
        let deleted = self.store.borrow().delete_expired(max_age);
        deleted.unwrap_or_else(|e| {
            eprintln!("{APP_NAME}: {e}");
            0
        }) > 0
    }

    fn set_paused(&self, is_paused: bool) {
        self.is_paused.set(is_paused);
        if let Some(tray) = &self.tray {
            tray.update(|tray| tray.set_paused(is_paused));
        }
    }

    fn set_up_first_run(&self) -> Result<(), Box<dyn Error>> {
        autostart::set_enabled(true, &self.executable)?;
        config::save_language(self.config.borrow().language)
    }

    fn log_error<E: std::fmt::Display>(&self, result: Result<(), E>) {
        if let Err(e) = result {
            eprintln!("{APP_NAME}: {e}");
        }
    }

    fn ui(&self) -> Rc<Ui> {
        let ui = self.ui.borrow();
        ui.clone().expect("the window is created on startup")
    }

    fn rebuild_ui(self: &Rc<Self>) {
        let delegate: Rc<dyn Delegate> = self.clone();
        let delegate = Rc::downgrade(&delegate);
        let ui = Ui::new(&self.gtk_app, delegate);
        if let Some(x11) = self.x11.clone() {
            ui.window.connect_realize(move |window| {
                WidgetExt::display(window).sync();
                if let Some(surface) = x11_surface(window)
                    && let Err(e) = x11.mark_as_dialog(surface.xid() as u32)
                {
                    eprintln!("{APP_NAME}: {e}");
                }
            });
        }
        if let Some(old) = self.ui.replace(Some(ui)) {
            old.window.destroy();
        }
        self.is_list_outdated.set(true);
    }

    fn on_clip_event(&self, event: ClipEvent) {
        match event {
            ClipEvent::New(_) if self.is_paused.get() => self.current.set(None),
            ClipEvent::New(clip) if self.is_unwanted(&clip) => {
                self.last_secret.replace(Some(clip.fingerprint()));
                self.current.set(None);
            }
            ClipEvent::New(clip) => self.log_error(self.on_new_clip(&clip)),
            ClipEvent::Secret(clip) => {
                self.last_secret.replace(Some(clip.fingerprint()));
                self.current.set(None);
            }
            ClipEvent::Ignored => self.current.set(None),
            ClipEvent::Cleared => {
                if let Some(id) = self.current.get() {
                    self.log_error(self.put_in_clipboard(id));
                }
            }
        }
    }

    fn is_unwanted(&self, clip: &Clip) -> bool {
        self.config.borrow().skip_sensitive
            && clip.kind() == Kind::Text
            && clip.text().is_some_and(is_sensitive)
    }

    fn on_new_clip(&self, clip: &Clip) -> Result<(), Box<dyn Error>> {
        if self.last_secret.borrow().as_ref() == Some(&clip.fingerprint()) {
            self.current.set(None);
            return Ok(());
        }
        if let Some(id) = self.current.get()
            && let Some(original) = self.store.borrow().load(id)?
            && clip.is_reduced_from(&original)
        {
            // In Wayland sessions the window manager relays every copy, so its
            // ownership does not tell whether the application has quit.
            let is_takeover = self.can_paste
                && self
                    .x11
                    .as_ref()
                    .is_some_and(|x11| x11.is_clipboard_held_by_window_manager());
            return if is_takeover {
                self.put_in_clipboard(id)
            } else {
                Ok(())
            };
        }
        let id = self.record(clip)?;
        self.current.set(Some(id));
        self.refresh();
        Ok(())
    }

    fn record(&self, clip: &Clip) -> rusqlite::Result<i64> {
        let mut store = self.store.borrow_mut();
        let Some((mime, data)) = clip.image() else {
            return store.add(clip, &clip.text_preview(), None);
        };
        let format = mime.trim_start_matches(mime::IMAGE_PREFIX).to_uppercase();
        match Thumbnail::new(data, self.screen_scale()) {
            Some(thumb) => {
                let preview = format!("{} × {} {format}", thumb.width, thumb.height);
                store.add(clip, &preview, Some(&thumb.png))
            }
            None => store.add(clip, &format, None),
        }
    }

    fn screen_scale(&self) -> i32 {
        gdk::Display::default().map_or(1, |display| max_scale(&display))
    }

    /// Does nothing if the entry has been deleted.
    fn put_in_clipboard(&self, id: i64) -> Result<(), Box<dyn Error>> {
        let Some(clip) = self.store.borrow().load(id)? else {
            self.current.set(None);
            return Ok(());
        };
        match &self.backend {
            Backend::Gdk(clipboard) => clipboard.set(&clip)?,
            Backend::Wayland(clipboard) => clipboard.set(&clip)?,
        }
        self.current.set(Some(id));
        Ok(())
    }

    fn copy(&self, id: i64) {
        self.log_error(self.put_in_clipboard(id));
        self.log_error(self.store.borrow().touch(id));
        self.refresh();
    }

    fn copy_and_paste(&self, id: i64) {
        self.copy(id);
        self.ui().hide();
        if !self.can_paste || !self.config.borrow().auto_paste {
            return;
        }
        if let (Some(x11), Some(target)) = (self.x11.clone(), self.previous_window.get()) {
            glib::spawn_future_local(async move {
                if let Err(e) = x11.paste_into(target).await {
                    eprintln!("{APP_NAME}: {e}");
                }
            });
        }
    }

    fn clear_unpinned(&self) {
        self.log_error(self.store.borrow().delete_unpinned());
        self.refresh();
    }

    /// Updates the tray, and the window too if it is open.
    fn refresh(&self) {
        let entries = match self.store.borrow().list() {
            Ok(entries) => entries,
            Err(e) => return eprintln!("{APP_NAME}: {e}"),
        };
        if let Some(tray) = &self.tray {
            let tray_entries = entries.iter().map(|entry| TrayEntry {
                id: entry.id,
                label: entry.preview.clone(),
                pinned: entry.pinned,
            });
            let tray_entries = tray_entries.collect();
            tray.update(|tray| tray.set_entries(tray_entries));
        }
        let ui = self.ui();
        self.is_list_outdated.set(!ui.is_open());
        if ui.is_open() {
            ui.set_entries(&entries);
        }
    }

    fn toggle(&self) {
        let ui = self.ui();
        if ui.is_open() {
            ui.hide();
        } else if !ui.was_just_dismissed() {
            self.open();
            ui.show_history();
        }
    }

    fn open(&self) {
        let ui = self.ui();
        if !ui.is_open() {
            self.previous_window
                .set(self.x11.as_ref().and_then(|x11| x11.active_window()));
        }
        if self.is_list_outdated.take() {
            match self.store.borrow().list() {
                Ok(entries) => ui.set_entries(&entries),
                Err(e) => eprintln!("{APP_NAME}: {e}"),
            }
        }
        ui.present();
        self.take_focus(&ui);
    }

    /// Window managers may refuse to focus a window opened by a background process.
    fn take_focus(&self, ui: &Rc<Ui>) {
        let Some(x11) = self.x11.clone() else { return };
        let activate = move |window: &gtk::ApplicationWindow| {
            WidgetExt::display(window).sync();
            if let Some(surface) = x11_surface(window)
                && let Err(e) = x11.activate(surface.xid() as u32, x11_get_server_time(&surface))
            {
                eprintln!("{APP_NAME}: {e}");
            }
        };
        activate(&ui.window);
        let window = ui.window.downgrade();
        glib::timeout_add_local_once(ACTIVATION_RETRY, move || {
            if let Some(window) = window.upgrade()
                && window.is_visible()
                && !window.is_active()
            {
                activate(&window);
            }
        });
    }

    fn open_settings(&self) {
        self.open();
        self.ui().show_settings(&SettingsState {
            protection: self.protection,
            skip_sensitive: self.config.borrow().skip_sensitive,
            is_paused: self.is_paused.get(),
            autostart: autostart::is_enabled(),
            shortcut: match &self.shortcut {
                Some(shortcut) => ShortcutState::Managed(shortcut.is_enabled()),
                None => ShortcutState::Manual(self.executable.clone()),
            },
            auto_paste: self.can_paste.then(|| self.config.borrow().auto_paste),
            language: self.config.borrow().language,
        });
    }

    /// Shows the real state again when a setting could not be changed.
    fn check_setting(self: &Rc<Self>, result: Result<(), Box<dyn Error>>) {
        if let Err(e) = result {
            eprintln!("{APP_NAME}: {e}");
            let app = self.clone();
            glib::idle_add_local_once(move || app.open_settings());
        }
    }

    fn set_language(self: &Rc<Self>, language: Language) {
        i18n::set_language(language);
        self.config.borrow_mut().language = language;
        self.log_error(config::save_language(language));
        // Runs later because the button that was clicked is about to be destroyed.
        let app = self.clone();
        glib::idle_add_local_once(move || {
            let previous_window = app.previous_window.get();
            app.rebuild_ui();
            app.refresh();
            app.open_settings();
            app.previous_window.set(previous_window);
        });
    }

    fn on_tray_event(&self, event: TrayEvent) {
        match event.action {
            TrayAction::Toggle => self.toggle(),
            TrayAction::Copy(id) => self.copy(id),
            TrayAction::ClearUnpinned => self.clear_unpinned(),
            TrayAction::TogglePause => {
                self.set_paused(!self.is_paused.get());
                // Keeps the switch right if the settings are on screen.
                if self.ui().is_settings_open() {
                    self.open_settings();
                }
            }
            TrayAction::OpenSettings => self.open_settings(),
            TrayAction::Quit => self.gtk_app.quit(),
        }
        // GTK never sees the token from the tray, so it cannot report this by itself.
        if let Some(startup_id) = event.startup_id
            && let Some(display) = gdk::Display::default()
        {
            display.notify_startup_complete(&startup_id);
        }
    }
}

impl Delegate for App {
    fn handle(self: Rc<Self>, action: UiAction) {
        match action {
            UiAction::Select(id) => self.copy_and_paste(id),
            UiAction::TogglePin(id) => {
                self.log_error(self.store.borrow().toggle_pin(id));
                self.refresh();
            }
            UiAction::Delete(id) => {
                self.log_error(self.store.borrow().delete(id));
                self.refresh();
            }
            UiAction::ClearUnpinned => self.clear_unpinned(),
            UiAction::OpenSettings => self.open_settings(),
            UiAction::SetAutostart(enabled) => {
                let result = autostart::set_enabled(enabled, &self.executable);
                self.check_setting(result.map_err(Into::into));
            }
            UiAction::SetShortcut(enabled) => {
                if let Some(shortcut) = &self.shortcut {
                    self.check_setting(shortcut.set_enabled(enabled));
                }
            }
            UiAction::SetAutoPaste(enabled) => {
                self.config.borrow_mut().auto_paste = enabled;
                self.log_error(config::save_auto_paste(enabled));
            }
            UiAction::SetSkipSensitive(enabled) => {
                self.config.borrow_mut().skip_sensitive = enabled;
                self.log_error(config::save_skip_sensitive(enabled));
            }
            UiAction::SetPaused(enabled) => self.set_paused(enabled),
            UiAction::SetLanguage(language) => self.set_language(language),
            UiAction::Quit => self.gtk_app.quit(),
        }
    }

    fn search(&self, query: &str) -> HashSet<i64> {
        self.store.borrow().search(query).unwrap_or_default()
    }
}

/// Opens the history encrypted whenever there is a keyring. If the keyring fails
/// nothing is written, so that what is copied never ends up in the disk as is.
fn open_store(path: &Path, config: &Config) -> Result<(Store, Protection), Box<dyn Error>> {
    let (entries, total) = (config.max_entries, config.max_total);
    match keyring::load_or_create_key() {
        Ok(key) => {
            let store = Store::open(path, Some(&key), entries, total)?;
            Ok((store, Protection::Encrypted))
        }
        Err(e @ KeyringError::Missing(_)) if !store::is_encrypted(path) => {
            eprintln!("{APP_NAME}: {e}");
            let store = Store::open(path, None, entries, total)?;
            Ok((store, Protection::NotEncrypted))
        }
        Err(e) => {
            eprintln!("{APP_NAME}: {e}");
            Ok((Store::in_memory(entries, total)?, Protection::Temporary))
        }
    }
}

fn max_scale(display: &gdk::Display) -> i32 {
    let monitors = display.monitors();
    let monitors = monitors.iter::<gdk::Monitor>().flatten();
    monitors.map(|m| m.scale_factor()).max().unwrap_or(1)
}

fn x11_surface(window: &gtk::ApplicationWindow) -> Option<X11Surface> {
    window.surface()?.downcast().ok()
}

/// The software renderer places text between pixels by default, which looks blurry
/// unless the screen has a high density.
fn sharpen_text(display: &gdk::Display) {
    if max_scale(display) > 1 {
        return;
    }
    let settings = gtk::Settings::for_display(display);
    let manual = settings
        .find_property(FONT_RENDERING_PROPERTY)
        .and_then(|property| glib::EnumClass::with_type(property.value_type()))
        .and_then(|modes| modes.to_value_by_nick(FONT_RENDERING_MANUAL));
    if let Some(manual) = manual {
        settings.set_property_from_value(FONT_RENDERING_PROPERTY, &manual);
    }
    settings.set_gtk_hint_font_metrics(true);
}

/// Plain GTK does not follow the dark preference of the desktop by itself.
fn follow_color_scheme(display: &gdk::Display) {
    let has_key = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup(INTERFACE_SCHEMA, true))
        .is_some_and(|schema| schema.has_key(COLOR_SCHEME_KEY));
    if !has_key {
        return;
    }
    let gtk_settings = gtk::Settings::for_display(display);
    let apply = move |settings: &gio::Settings| {
        if settings.string(COLOR_SCHEME_KEY) == PREFER_DARK {
            gtk_settings.set_gtk_application_prefer_dark_theme(true);
        } else {
            gtk_settings.reset_property(PREFER_DARK_PROPERTY);
        }
    };
    let settings = gio::Settings::new(INTERFACE_SCHEMA);
    apply(&settings);
    // The closure keeps `settings` alive, and with it the subscription.
    let owner = settings.clone();
    settings.connect_changed(Some(COLOR_SCHEME_KEY), move |_, _| apply(&owner));
}
