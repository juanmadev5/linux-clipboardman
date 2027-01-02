use crate::clip::Kind;
use crate::consts::DISPLAY_NAME;
use crate::i18n::{Language, strings};
use crate::store::Entry;
use crate::thumbnail::{self, MAX_HEIGHT, MAX_WIDTH};
use gtk::prelude::*;
use gtk::{gdk, glib, graphene, pango};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

const WIDTH: i32 = 440;
const HEIGHT: i32 = 540;
const SPACING: i32 = 6;
const MARGIN: i32 = 10;
const PREVIEW_LINES: i32 = 3;
const PAGE_ROWS: isize = 6;

const STYLE: &str = include_str!("style.css");
const CLASS_WINDOW: &str = "clipboardman";
const CLASS_ROW_ACTION: &str = "row-action";
const CLASS_PINNED: &str = "pinned";
const CLASS_FLAT: &str = "flat";
const CLASS_DIM: &str = "dim-label";
const CLASS_DESTRUCTIVE: &str = "destructive-action";
const CLASS_LINKED: &str = "linked";

const ICON_PIN: &str = "non-starred-symbolic";
const ICON_UNPIN: &str = "starred-symbolic";
const ICON_DELETE: &str = "user-trash-symbolic";
const ICON_FILES: &str = "folder-symbolic";
const ICON_SETTINGS: &str = "emblem-system-symbolic";
const ICON_BACK: &str = "go-previous-symbolic";

const PAGE_HISTORY: &str = "history";
const PAGE_SETTINGS: &str = "settings";

/// The desktop takes the focus for an instant while it handles a shortcut.
const FOCUS_LOSS_DELAY: Duration = Duration::from_millis(120);
/// A toggle this soon after losing the focus comes from the same user action.
const FOCUS_LOSS_TOGGLE: Duration = Duration::from_millis(300);
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(3);

pub enum UiAction {
    Select(i64),
    TogglePin(i64),
    Delete(i64),
    ClearUnpinned,
    OpenSettings,
    SetAutostart(bool),
    SetShortcut(bool),
    SetAutoPaste(bool),
    SetSkipSensitive(bool),
    SetPaused(bool),
    SetLanguage(Language),
    Quit,
}

pub trait Delegate {
    fn handle(self: Rc<Self>, action: UiAction);
    fn search(&self, query: &str) -> HashSet<i64>;
}

pub enum ShortcutState {
    Managed(bool),
    /// The user has to bind this command by hand.
    Manual(String),
}

/// How the history is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protection {
    Encrypted,
    NotEncrypted,
    /// Only in memory, because the keyring did not give the key.
    Temporary,
}

pub struct SettingsState {
    pub protection: Protection,
    pub skip_sensitive: bool,
    pub is_paused: bool,
    pub autostart: bool,
    pub shortcut: ShortcutState,
    /// `None` when the session does not allow it.
    pub auto_paste: Option<bool>,
    pub language: Language,
}

struct Row {
    id: i64,
    widget: gtk::ListBoxRow,
}

pub struct Ui {
    pub window: gtk::ApplicationWindow,
    pages: gtk::Stack,
    search: gtk::SearchEntry,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    placeholder: gtk::Label,
    clear: gtk::Button,
    settings: gtk::Box,
    rows: RefCell<Vec<Row>>,
    is_clear_armed: Cell<bool>,
    focus_lost_at: Cell<Option<Instant>>,
    delegate: Weak<dyn Delegate>,
}

impl Ui {
    pub fn new(app: &gtk::Application, delegate: Weak<dyn Delegate>) -> Rc<Ui> {
        let text = strings();
        let search = gtk::SearchEntry::builder()
            .placeholder_text(text.search)
            .hexpand(true)
            .build();
        let open_settings = icon_button(ICON_SETTINGS, text.settings);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, SPACING);
        header.append(&search);
        header.append(&open_settings);

        let list = gtk::ListBox::new();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        let placeholder = gtk::Label::builder()
            .vexpand(true)
            .css_classes([CLASS_DIM])
            .build();
        let clear = gtk::Button::builder()
            .label(text.clear_unpinned)
            .focus_on_click(false)
            .build();

        let history = page();
        history.append(&header);
        history.append(&scroller);
        history.append(&placeholder);
        history.append(&clear);
        let settings = page();
        let pages = gtk::Stack::new();
        pages.add_named(&history, Some(PAGE_HISTORY));
        pages.add_named(&settings, Some(PAGE_SETTINGS));

        // Tiling compositors float windows that cannot be resized.
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(DISPLAY_NAME)
            .decorated(false)
            .resizable(false)
            .hide_on_close(true)
            .width_request(WIDTH)
            .height_request(HEIGHT)
            .child(&pages)
            .build();
        window.add_css_class(CLASS_WINDOW);

        let ui = Rc::new(Ui {
            window,
            pages,
            search,
            list,
            scroller,
            placeholder,
            clear,
            settings,
            rows: RefCell::default(),
            is_clear_armed: Cell::default(),
            focus_lost_at: Cell::default(),
            delegate,
        });
        ui.connect_signals(&open_settings);
        ui
    }

    pub fn load_style(display: &gdk::Display) {
        let provider = gtk::CssProvider::new();
        provider.load_from_data(STYLE);
        gtk::style_context_add_provider_for_display(
            display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    fn connect_signals(self: &Rc<Self>, open_settings: &gtk::Button) {
        let ui = Rc::downgrade(self);
        let with_ui = move |action: fn(&Rc<Ui>)| {
            let ui = ui.clone();
            move || {
                if let Some(ui) = ui.upgrade() {
                    action(&ui);
                }
            }
        };

        let on_search = with_ui(|ui| ui.apply_search());
        self.search.connect_changed(move |_| on_search());
        let on_enter = with_ui(|ui| ui.act_on_selected(UiAction::Select));
        self.search.connect_activate(move |_| on_enter());
        let on_settings = with_ui(|ui| ui.send(UiAction::OpenSettings));
        open_settings.connect_clicked(move |_| on_settings());
        let on_clear = with_ui(|ui| ui.on_clear_clicked());
        self.clear.connect_clicked(move |_| on_clear());
        let on_focus_change = with_ui(|ui| ui.on_focus_change());
        self.window
            .connect_is_active_notify(move |_| on_focus_change());

        let ui = Rc::downgrade(self);
        self.list.connect_row_activated(move |_, row| {
            if let Some(ui) = ui.upgrade() {
                ui.list.select_row(Some(row));
                ui.act_on_selected(UiAction::Select);
            }
        });

        // Runs after the entry has handled the key, so input methods keep working.
        let ui = Rc::downgrade(self);
        let navigation = gtk::EventControllerKey::new();
        navigation.connect_key_pressed(move |_, key, _, _| {
            let Some(ui) = ui.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match key {
                gdk::Key::Up | gdk::Key::KP_Up => ui.move_selection(-1),
                gdk::Key::Down | gdk::Key::KP_Down => ui.move_selection(1),
                gdk::Key::Page_Up => ui.move_selection(-PAGE_ROWS),
                gdk::Key::Page_Down => ui.move_selection(PAGE_ROWS),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.search.add_controller(navigation);

        // Runs before the entry, which has its own meaning for Shift+Delete.
        let ui = Rc::downgrade(self);
        let commands = gtk::EventControllerKey::new();
        commands.set_propagation_phase(gtk::PropagationPhase::Capture);
        commands.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(ui) = ui.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let is_history = ui.pages.visible_child_name().as_deref() == Some(PAGE_HISTORY);
            let has = |modifier| modifiers.contains(modifier);
            match key {
                gdk::Key::Escape if is_history => ui.hide(),
                gdk::Key::Escape => ui.show_history(),
                gdk::Key::p | gdk::Key::P if is_history && has(gdk::ModifierType::CONTROL_MASK) => {
                    ui.act_on_selected(UiAction::TogglePin);
                }
                gdk::Key::Delete | gdk::Key::KP_Delete
                    if is_history && has(gdk::ModifierType::SHIFT_MASK) =>
                {
                    ui.act_on_selected(UiAction::Delete);
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.window.add_controller(commands);
    }

    fn send(&self, action: UiAction) {
        if let Some(delegate) = self.delegate.upgrade() {
            delegate.handle(action);
        }
    }

    pub fn is_open(&self) -> bool {
        self.window.is_visible()
    }

    pub fn is_settings_open(&self) -> bool {
        self.is_open() && self.pages.visible_child_name().as_deref() == Some(PAGE_SETTINGS)
    }

    /// Whether the window has just been closed by the click or the shortcut that
    /// is now asking to toggle it.
    pub fn was_just_dismissed(&self) -> bool {
        self.focus_lost_at
            .take()
            .is_some_and(|at| at.elapsed() < FOCUS_LOSS_TOGGLE)
    }

    pub fn present(&self) {
        self.window.present();
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
    }

    /// Goes back to the initial state of the history page.
    pub fn show_history(&self) {
        self.disarm_clear();
        self.pages.set_visible_child_name(PAGE_HISTORY);
        self.search.set_text("");
        self.search.grab_focus();
        self.select(self.visible_rows().first());
    }

    fn on_focus_change(self: &Rc<Self>) {
        if self.window.is_active() {
            return;
        }
        let ui = Rc::downgrade(self);
        glib::timeout_add_local_once(FOCUS_LOSS_DELAY, move || {
            if let Some(ui) = ui.upgrade()
                && ui.is_open()
                && !ui.window.is_active()
            {
                ui.hide();
                ui.focus_lost_at.set(Some(Instant::now()));
            }
        });
    }

    fn on_clear_clicked(self: &Rc<Self>) {
        if self.is_clear_armed.get() {
            self.disarm_clear();
            self.send(UiAction::ClearUnpinned);
            return;
        }
        self.is_clear_armed.set(true);
        self.clear.set_label(strings().confirm_clear);
        self.clear.add_css_class(CLASS_DESTRUCTIVE);
        let ui = Rc::downgrade(self);
        glib::timeout_add_local_once(CONFIRM_TIMEOUT, move || {
            if let Some(ui) = ui.upgrade() {
                ui.disarm_clear();
            }
        });
    }

    fn disarm_clear(&self) {
        self.is_clear_armed.set(false);
        self.clear.set_label(strings().clear_unpinned);
        self.clear.remove_css_class(CLASS_DESTRUCTIVE);
    }

    pub fn set_entries(self: &Rc<Self>, entries: &[Entry]) {
        let selected = self.selected_position();
        let selected_id = selected.map(|position| self.rows.borrow()[position].id);
        for row in self.rows.take() {
            self.list.remove(&row.widget);
        }
        let rows: Vec<Row> = entries.iter().map(|entry| self.build_row(entry)).collect();
        for row in &rows {
            self.list.append(&row.widget);
        }
        self.rows.replace(rows);
        self.apply_search();

        // Keep the selection in place, also when the selected entry is deleted.
        let visible = self.visible_rows();
        let same = visible
            .iter()
            .find(|position| Some(self.rows.borrow()[**position].id) == selected_id);
        let nearest = selected.and_then(|old| visible.iter().rfind(|position| **position <= old));
        self.select(same.or(nearest).or(visible.first()));
    }

    fn build_row(self: &Rc<Self>, entry: &Entry) -> Row {
        let text = strings();
        let content = gtk::Box::new(gtk::Orientation::Horizontal, SPACING);
        if entry.kind == Kind::Files {
            content.append(&gtk::Image::from_icon_name(ICON_FILES));
        }
        let thumbnail = entry
            .thumb
            .as_ref()
            .and_then(|png| gdk::Texture::from_bytes(&glib::Bytes::from(png)).ok());
        match thumbnail {
            Some(texture) => {
                let (width, height) =
                    thumbnail::fit(texture.width(), texture.height(), MAX_WIDTH, MAX_HEIGHT);
                let picture = gtk::Picture::builder()
                    .paintable(&at_size(&texture, width, height))
                    // Any other size would blur it.
                    .can_shrink(false)
                    .halign(gtk::Align::Start)
                    .valign(gtk::Align::Center)
                    .tooltip_text(&entry.preview)
                    .height_request(height)
                    .width_request(width)
                    .build();
                let area = gtk::Box::builder().hexpand(true).build();
                area.append(&picture);
                content.append(&area);
            }
            None => {
                // Hyphens added when wrapping would look like part of the content.
                let attributes = pango::AttrList::new();
                attributes.insert(pango::AttrInt::new_insert_hyphens(false));
                let label = gtk::Label::builder()
                    .label(&entry.preview)
                    .attributes(&attributes)
                    .xalign(0.0)
                    .hexpand(true)
                    .lines(PREVIEW_LINES)
                    .wrap(true)
                    .wrap_mode(pango::WrapMode::WordChar)
                    .ellipsize(pango::EllipsizeMode::End)
                    .build();
                content.append(&label);
            }
        }

        let pin = if entry.pinned {
            icon_button(ICON_UNPIN, text.unpin)
        } else {
            icon_button(ICON_PIN, text.pin)
        };
        if entry.pinned {
            pin.add_css_class(CLASS_PINNED);
        }
        let delete = icon_button(ICON_DELETE, text.delete);
        let actions = [
            (&pin, UiAction::TogglePin as fn(i64) -> UiAction),
            (&delete, UiAction::Delete),
        ];
        for (button, action) in actions {
            let (ui, id) = (Rc::downgrade(self), entry.id);
            button.add_css_class(CLASS_ROW_ACTION);
            button.set_can_focus(false);
            button.connect_clicked(move |_| {
                if let Some(ui) = ui.upgrade() {
                    ui.send(action(id));
                }
            });
            content.append(button);
        }
        Row {
            id: entry.id,
            widget: gtk::ListBoxRow::builder()
                .child(&content)
                .can_focus(false)
                .build(),
        }
    }

    fn apply_search(&self) {
        let query = self.search.text();
        let query = query.trim();
        let matches = match self.delegate.upgrade() {
            Some(delegate) if !query.is_empty() => Some(delegate.search(query)),
            _ => None,
        };
        for row in self.rows.borrow().iter() {
            let is_match = matches.as_ref().is_none_or(|ids| ids.contains(&row.id));
            row.widget.set_visible(is_match);
        }
        let visible = self.visible_rows();
        self.scroller.set_visible(!visible.is_empty());
        self.placeholder.set_visible(visible.is_empty());
        self.placeholder.set_label(if query.is_empty() {
            strings().empty_history
        } else {
            strings().no_results
        });
        self.select(visible.first());
    }

    fn visible_rows(&self) -> Vec<usize> {
        let rows = self.rows.borrow();
        (0..rows.len())
            .filter(|position| rows[*position].widget.get_visible())
            .collect()
    }

    fn selected_position(&self) -> Option<usize> {
        let index = usize::try_from(self.list.selected_row()?.index()).ok()?;
        (index < self.rows.borrow().len()).then_some(index)
    }

    fn act_on_selected(&self, action: fn(i64) -> UiAction) {
        if let Some(position) = self.selected_position() {
            let id = self.rows.borrow()[position].id;
            self.send(action(id));
        }
    }

    fn move_selection(&self, offset: isize) {
        let visible = self.visible_rows();
        let selected = self.selected_position();
        let current = visible.iter().position(|p| Some(*p) == selected);
        let target = current.unwrap_or(0).saturating_add_signed(offset);
        self.select(visible.get(target.min(visible.len().saturating_sub(1))));
    }

    fn select(&self, position: Option<&usize>) {
        let rows = self.rows.borrow();
        let row = position.map(|position| &rows[*position].widget);
        self.list.select_row(row);
        let adjustment = self.scroller.vadjustment();
        match row.and_then(|row| row.compute_bounds(&self.list)) {
            Some(bounds) if position != self.visible_rows().first() => {
                let top = f64::from(bounds.y());
                adjustment.clamp_page(top, top + f64::from(bounds.height()));
            }
            _ => adjustment.set_value(0.0),
        }
    }

    pub fn show_settings(self: &Rc<Self>, state: &SettingsState) {
        let text = strings();
        while let Some(child) = self.settings.first_child() {
            self.settings.remove(&child);
        }

        let back = icon_button(ICON_BACK, text.back);
        let ui = Rc::downgrade(self);
        back.connect_clicked(move |_| {
            if let Some(ui) = ui.upgrade() {
                ui.show_history();
            }
        });
        let header = gtk::Box::new(gtk::Orientation::Horizontal, SPACING);
        header.append(&back);
        header.append(&gtk::Label::new(Some(text.settings)));
        self.settings.append(&header);

        let first = self.add_switch(text.autostart, state.autostart, UiAction::SetAutostart);
        match &state.shortcut {
            ShortcutState::Managed(enabled) => {
                self.add_switch(text.shortcut, *enabled, UiAction::SetShortcut);
            }
            ShortcutState::Manual(command) => {
                self.add_setting(text.shortcut, None);
                self.add_note(&format!("{}\n{command}", text.shortcut_unsupported));
            }
        }
        if let Some(enabled) = state.auto_paste {
            self.add_switch(text.auto_paste, enabled, UiAction::SetAutoPaste);
        }
        self.add_switch(
            text.skip_sensitive,
            state.skip_sensitive,
            UiAction::SetSkipSensitive,
        );
        self.add_switch(text.pause, state.is_paused, UiAction::SetPaused);
        self.add_language_choice(state.language);
        self.add_note(match state.protection {
            Protection::Encrypted => text.encrypted,
            Protection::NotEncrypted => text.not_encrypted,
            Protection::Temporary => text.temporary,
        });

        let quit = gtk::Button::builder()
            .label(text.quit)
            .vexpand(true)
            .valign(gtk::Align::End)
            .build();
        let ui = Rc::downgrade(self);
        quit.connect_clicked(move |_| {
            if let Some(ui) = ui.upgrade() {
                ui.send(UiAction::Quit);
            }
        });
        self.settings.append(&quit);
        self.pages.set_visible_child_name(PAGE_SETTINGS);
        first.grab_focus();
    }

    fn add_note(&self, note: &str) {
        let label = gtk::Label::builder()
            .label(note)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .css_classes([CLASS_DIM])
            .build();
        self.settings.append(&label);
    }

    fn add_setting(&self, label: &str, control: Option<&gtk::Widget>) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, SPACING);
        let label = gtk::Label::builder()
            .label(label)
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .build();
        row.append(&label);
        if let Some(control) = control {
            row.append(control);
        }
        self.settings.append(&row);
    }

    fn add_switch(
        self: &Rc<Self>,
        label: &str,
        is_on: bool,
        action: fn(bool) -> UiAction,
    ) -> gtk::Switch {
        let switch = gtk::Switch::builder()
            .active(is_on)
            .valign(gtk::Align::Center)
            .build();
        let ui = Rc::downgrade(self);
        switch.connect_active_notify(move |switch| {
            if let Some(ui) = ui.upgrade() {
                ui.send(action(switch.is_active()));
            }
        });
        self.add_setting(label, Some(switch.upcast_ref()));
        switch
    }

    fn add_language_choice(self: &Rc<Self>, current: Language) {
        let choices = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        choices.add_css_class(CLASS_LINKED);
        let mut group: Option<gtk::ToggleButton> = None;
        for language in Language::ALL {
            let button = gtk::ToggleButton::with_label(language.label());
            button.set_group(group.as_ref());
            button.set_active(language == current);
            let ui = Rc::downgrade(self);
            button.connect_toggled(move |button| {
                if let Some(ui) = ui.upgrade()
                    && button.is_active()
                {
                    ui.send(UiAction::SetLanguage(language));
                }
            });
            choices.append(&button);
            group.get_or_insert(button);
        }
        self.add_setting(strings().language, Some(choices.upcast_ref()));
    }
}

/// Thumbnails have more pixels than their logical size on high density screens.
fn at_size(texture: &gdk::Texture, width: i32, height: i32) -> gdk::Paintable {
    if (texture.width(), texture.height()) == (width, height) {
        return texture.clone().upcast();
    }
    let size = graphene::Size::new(width as f32, height as f32);
    let snapshot = gtk::Snapshot::new();
    snapshot.append_texture(
        texture,
        &graphene::Rect::new(0.0, 0.0, size.width(), size.height()),
    );
    let paintable = snapshot.to_paintable(Some(&size));
    paintable.unwrap_or_else(|| texture.clone().upcast())
}

fn page() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(MARGIN)
        .margin_top(MARGIN)
        .margin_bottom(MARGIN)
        .margin_start(MARGIN)
        .margin_end(MARGIN)
        .build()
}

fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .focus_on_click(false)
        .valign(gtk::Align::Center)
        .build();
    button.add_css_class(CLASS_FLAT);
    button
}
