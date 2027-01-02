//! Clipboard access through GDK's X11 backend, which is notified of every
//! change without needing focus. GNOME and Cinnamon mirror the Wayland
//! clipboard to XWayland, so it covers those Wayland sessions too.

use crate::clip::{Clip, ClipEvent, ReadPlan};
use crate::mime;
use crate::x11::X11;
use gtk::gio::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Some applications set the clipboard several times for a single copy.
const SETTLE_DELAY: Duration = Duration::from_millis(50);
/// GDK reports an empty clipboard while it asks a new owner for its formats.
const EMPTY_DELAY: Duration = Duration::from_millis(200);
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const CHUNK_SIZE: usize = 256 * 1024;

pub struct GdkClipboard {
    clipboard: gdk::Clipboard,
}

impl GdkClipboard {
    pub fn new(
        clipboard: gdk::Clipboard,
        x11: Rc<X11>,
        max_item: usize,
        is_wayland: bool,
        on_event: impl Fn(ClipEvent) + 'static,
    ) -> GdkClipboard {
        let generation = Rc::new(Cell::new(0u64));
        let on_event = Rc::new(on_event);
        clipboard.connect_changed(move |clipboard| {
            let current = generation.get() + 1;
            generation.set(current);
            if clipboard.is_local() {
                return;
            }
            let (clipboard, generation) = (clipboard.clone(), generation.clone());
            let (x11, on_event) = (x11.clone(), on_event.clone());
            glib::spawn_future_local(async move {
                let is_empty = clipboard.formats().mime_types().is_empty();
                if !is_empty {
                    x11.remember_clipboard_owner();
                }
                // Asked first, while the source application is surely alive.
                let is_secret = !is_empty && x11.is_clipboard_secret().await;
                glib::timeout_future(if is_empty { EMPTY_DELAY } else { SETTLE_DELAY }).await;
                if generation.get() != current {
                    return;
                }
                let event = if !is_empty {
                    read(&clipboard, max_item, is_secret).await
                } else if matches!(x11.clipboard_owner(), Ok(None))
                    // In Wayland sessions the owner is always the window manager.
                    && (is_wayland || !x11.is_last_owner_alive())
                {
                    ClipEvent::Cleared
                } else {
                    ClipEvent::Ignored
                };
                if generation.get() == current {
                    on_event(event);
                }
            });
        });
        GdkClipboard { clipboard }
    }

    pub fn set(&self, clip: &Clip) -> Result<(), glib::BoolError> {
        let providers: Vec<gdk::ContentProvider> = clip
            .formats
            .iter()
            .map(|(mime, data)| match clip.text() {
                // A string value is also offered under the legacy X11 text targets.
                Some(text) if mime == mime::TEXT => {
                    gdk::ContentProvider::for_value(&text.to_value())
                }
                _ => gdk::ContentProvider::for_bytes(mime, &glib::Bytes::from(data)),
            })
            .collect();
        self.clipboard
            .set_content(Some(&gdk::ContentProvider::new_union(&providers)))
    }
}

async fn read(clipboard: &gdk::Clipboard, max_item: usize, is_secret: bool) -> ClipEvent {
    let Some(plan) = ReadPlan::for_offer(&clipboard.formats().mime_types()) else {
        return ClipEvent::Ignored;
    };
    let reading = async {
        let mut text = None;
        if plan.text.is_some() {
            let read = clipboard.read_text_future().await.ok().flatten();
            text = read
                .map(|text| text.as_bytes().to_vec())
                .filter(|text| text.len() <= max_item);
        }
        let mut others = Vec::new();
        for mime in plan.others {
            if let Some(data) = read_format(clipboard, &mime, max_item).await {
                others.push((mime, data));
            }
        }
        Clip::new(text, others)
    };
    match glib::future_with_timeout(READ_TIMEOUT, reading).await {
        Ok(clip) => ClipEvent::from_read(clip, is_secret),
        Err(_) => ClipEvent::Ignored,
    }
}

async fn read_format(clipboard: &gdk::Clipboard, mime: &str, max_item: usize) -> Option<Vec<u8>> {
    let priority = glib::Priority::DEFAULT;
    let (stream, _): (gio::InputStream, _) = clipboard.read_future(&[mime], priority).await.ok()?;
    let mut data = Vec::new();
    loop {
        let chunk = stream.read_bytes_future(CHUNK_SIZE, priority).await.ok()?;
        if chunk.is_empty() {
            return Some(data);
        }
        data.extend_from_slice(&chunk);
        if data.len() > max_item {
            return None;
        }
    }
}
