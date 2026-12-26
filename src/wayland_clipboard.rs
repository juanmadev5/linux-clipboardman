//! Clipboard access through the Wayland data-control protocols, implemented by
//! KDE Plasma, Sway, Hyprland, niri and other compositors.

use crate::clip::{Clip, ClipEvent, ReadPlan};
use crate::consts::APP_NAME;
use crate::mime;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::error::Error;
use std::io::{PipeReader, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child,
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1 as ext_device, ext_data_control_manager_v1 as ext_manager,
    ext_data_control_offer_v1 as ext_offer, ext_data_control_source_v1 as ext_source,
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1 as wlr_device, zwlr_data_control_manager_v1 as wlr_manager,
    zwlr_data_control_offer_v1 as wlr_offer, zwlr_data_control_source_v1 as wlr_source,
};

const READ_TIMEOUT: Timespec = Timespec {
    tv_sec: 5,
    tv_nsec: 0,
};
const CHUNK_SIZE: usize = 64 * 1024;

type OfferedMimes = Mutex<Vec<String>>;

struct State {
    connection: Connection,
    events: async_channel::Sender<ClipEvent>,
    generation: Arc<AtomicU64>,
    max_item: usize,
}

enum Control {
    Ext(
        ext_manager::ExtDataControlManagerV1,
        ext_device::ExtDataControlDeviceV1,
    ),
    Wlr(
        wlr_manager::ZwlrDataControlManagerV1,
        wlr_device::ZwlrDataControlDeviceV1,
    ),
}

pub struct Probe {
    connection: Connection,
    globals: GlobalList,
    queue: EventQueue<State>,
}

impl Probe {
    /// Returns `None` when the compositor has no data-control protocol.
    pub fn new() -> Option<Probe> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
        let supported = [
            ext_manager::ExtDataControlManagerV1::interface().name,
            wlr_manager::ZwlrDataControlManagerV1::interface().name,
        ];
        let is_supported = globals.contents().with_list(|list| {
            list.iter()
                .any(|g| supported.contains(&g.interface.as_str()))
        });
        is_supported.then_some(Probe {
            connection,
            globals,
            queue,
        })
    }

    pub fn start(
        self,
        max_item: usize,
        events: async_channel::Sender<ClipEvent>,
    ) -> Result<WaylandClipboard, Box<dyn Error>> {
        let Probe {
            connection,
            globals,
            mut queue,
        } = self;
        let handle = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ())?;
        let control =
            match globals.bind::<ext_manager::ExtDataControlManagerV1, _, _>(&handle, 1..=1, ()) {
                Ok(manager) => {
                    let device = manager.get_data_device(&seat, &handle, ());
                    Control::Ext(manager, device)
                }
                Err(_) => {
                    let manager: wlr_manager::ZwlrDataControlManagerV1 =
                        globals.bind(&handle, 1..=1, ())?;
                    let device = manager.get_data_device(&seat, &handle, ());
                    Control::Wlr(manager, device)
                }
            };
        connection.flush()?;

        let mut state = State {
            connection: connection.clone(),
            events,
            generation: Arc::default(),
            max_item,
        };
        std::thread::spawn(move || {
            loop {
                if let Err(e) = queue.blocking_dispatch(&mut state) {
                    eprintln!("{APP_NAME}: {e}");
                    return;
                }
            }
        });
        Ok(WaylandClipboard {
            connection,
            handle,
            control,
        })
    }
}

pub struct WaylandClipboard {
    connection: Connection,
    handle: QueueHandle<State>,
    control: Control,
}

impl WaylandClipboard {
    pub fn set(&self, clip: &Clip) -> Result<(), Box<dyn Error>> {
        macro_rules! set_selection {
            ($manager:expr, $device:expr) => {{
                let source = $manager.create_data_source(&self.handle, clip.clone());
                for (mime, _) in &clip.formats {
                    source.offer(mime.clone());
                }
                if clip.text().is_some() {
                    for alias in mime::TEXT_ALIASES.iter().filter(|m| **m != mime::TEXT) {
                        source.offer(alias.to_string());
                    }
                }
                source.offer(mime::OWN_OFFER.to_string());
                $device.set_selection(Some(&source));
            }};
        }
        match &self.control {
            Control::Ext(manager, device) => set_selection!(manager, device),
            Control::Wlr(manager, device) => set_selection!(manager, device),
        }
        Ok(self.connection.flush()?)
    }
}

fn send_format(clip: &Clip, mime: &str, fd: OwnedFd) {
    let is_text = mime::TEXT_ALIASES.contains(&mime);
    let data = clip.get(if is_text { mime::TEXT } else { mime });
    let data = data.unwrap_or_default().to_vec();
    // The receiver may read slowly or not at all.
    std::thread::spawn(move || {
        let _ = std::fs::File::from(fd).write_all(&data);
    });
}

fn read_pipe(mut pipe: PipeReader, max_item: usize) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    let mut chunk = vec![0; CHUNK_SIZE];
    loop {
        let ready = poll(
            &mut [PollFd::new(&pipe, PollFlags::IN)],
            Some(&READ_TIMEOUT),
        );
        if ready.ok()? == 0 {
            return None;
        }
        match pipe.read(&mut chunk).ok()? {
            0 => return Some(data),
            n => data.extend_from_slice(&chunk[..n]),
        }
        if data.len() > max_item {
            return None;
        }
    }
}

impl State {
    fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore wl_seat::WlSeat);

macro_rules! impl_data_control {
    (
        $manager:ident::$Manager:ident,
        $device:ident::$Device:ident,
        $offer:ident::$Offer:ident,
        $source:ident::$Source:ident
    ) => {
        delegate_noop!(State: $manager::$Manager);

        impl Dispatch<$device::$Device, ()> for State {
            fn event(
                state: &mut Self,
                _: &$device::$Device,
                event: $device::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    $device::Event::Selection { id: Some(offer) } => {
                        state.on_selection(offer);
                    }
                    $device::Event::Selection { id: None } => {
                        state.next_generation();
                        let _ = state.events.try_send(ClipEvent::Cleared);
                    }
                    $device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
                    _ => {}
                }
            }

            event_created_child!(State, $device::$Device, [
                $device::EVT_DATA_OFFER_OPCODE => ($offer::$Offer, OfferedMimes::default()),
            ]);
        }

        impl Dispatch<$offer::$Offer, OfferedMimes> for State {
            fn event(
                _: &mut Self,
                _: &$offer::$Offer,
                event: $offer::Event,
                mimes: &OfferedMimes,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let $offer::Event::Offer { mime_type } = event {
                    mimes.lock().unwrap().push(mime_type);
                }
            }
        }

        impl Dispatch<$source::$Source, Clip> for State {
            fn event(
                _: &mut Self,
                source: &$source::$Source,
                event: $source::Event,
                clip: &Clip,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    $source::Event::Send { mime_type, fd } => send_format(clip, &mime_type, fd),
                    $source::Event::Cancelled => source.destroy(),
                    _ => {}
                }
            }
        }

        impl Offer for $offer::$Offer {
            fn receive(&self, mime: &str, fd: std::os::fd::BorrowedFd) {
                $offer::$Offer::receive(self, mime.to_string(), fd);
            }

            fn destroy(&self) {
                $offer::$Offer::destroy(self);
            }
        }
    };
}

trait Offer: Proxy + Send + 'static {
    fn receive(&self, mime: &str, fd: std::os::fd::BorrowedFd);
    fn destroy(&self);
}

impl_data_control!(
    ext_manager::ExtDataControlManagerV1,
    ext_device::ExtDataControlDeviceV1,
    ext_offer::ExtDataControlOfferV1,
    ext_source::ExtDataControlSourceV1
);
impl_data_control!(
    wlr_manager::ZwlrDataControlManagerV1,
    wlr_device::ZwlrDataControlDeviceV1,
    wlr_offer::ZwlrDataControlOfferV1,
    wlr_source::ZwlrDataControlSourceV1
);

impl State {
    fn on_selection(&self, offer: impl Offer) {
        let current = self.next_generation();
        let mimes = offer
            .data::<OfferedMimes>()
            .map(|mimes| mimes.lock().unwrap().clone())
            .unwrap_or_default();
        if mimes.iter().any(|m| m == mime::OWN_OFFER) {
            offer.destroy();
            return;
        }
        let connection = self.connection.clone();
        let events = self.events.clone();
        let generation = self.generation.clone();
        let max_item = self.max_item;
        std::thread::spawn(move || {
            let read = |mime: &str| read_offer(&connection, &offer, mime, max_item);
            let event = match ReadPlan::for_offer(&mimes) {
                Some(plan) => {
                    let text = plan.text.and_then(|mime| read(&mime));
                    let others = plan.others.into_iter();
                    let others = others.filter_map(|mime| read(&mime).map(|data| (mime, data)));
                    ClipEvent::from_read(Clip::new(text, others.collect()), plan.is_secret)
                }
                None => ClipEvent::Ignored,
            };
            offer.destroy();
            let _ = connection.flush();
            if generation.load(Ordering::SeqCst) == current {
                let _ = events.try_send(event);
            }
        });
    }
}

fn read_offer(
    connection: &Connection,
    offer: &impl Offer,
    mime: &str,
    max_item: usize,
) -> Option<Vec<u8>> {
    let (reader, writer) = std::io::pipe().ok()?;
    offer.receive(mime, writer.as_fd());
    connection.flush().ok()?;
    drop(writer);
    read_pipe(reader, max_item)
}
