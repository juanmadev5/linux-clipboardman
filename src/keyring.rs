//! Keeps the key of the history in the keyring of the desktop, through the
//! Secret Service API that GNOME Keyring, KWallet and KeePassXC implement.

use crate::consts::{APP_ID, DISPLAY_NAME};
use gtk::glib::variant::{ObjectPath, ToVariant, Variant};
use gtk::{gio, glib};
use std::cell::Cell;
use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::io::Read;
use std::rc::Rc;
use std::time::Duration;

const SERVICE: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE_INTERFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_INTERFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_INTERFACE: &str = "org.freedesktop.Secret.Item";
const PROMPT_INTERFACE: &str = "org.freedesktop.Secret.Prompt";
const LABEL_PROPERTY: &str = "org.freedesktop.Secret.Item.Label";
const ATTRIBUTES_PROPERTY: &str = "org.freedesktop.Secret.Item.Attributes";
const DEFAULT_COLLECTION: &str = "default";
const NO_OBJECT: &str = "/";
const CONTENT_TYPE: &str = "text/plain";
const ATTRIBUTES: [(&str, &str); 2] = [("application", APP_ID), ("purpose", "history-key")];

const KEY_BYTES: usize = 32;
/// How long the user has to type the password of a locked keyring.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

/// A random key, in hexadecimal.
#[derive(Clone, PartialEq, Eq)]
pub struct Key(String);

impl Key {
    pub fn generate() -> std::io::Result<Key> {
        let mut bytes = [0u8; KEY_BYTES];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        Ok(Key(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }

    pub fn parse(hex: &str) -> Option<Key> {
        let is_valid = hex.len() == KEY_BYTES * 2 && hex.bytes().all(|b| b.is_ascii_hexdigit());
        is_valid.then(|| Key(hex.to_string()))
    }

    pub fn as_hex(&self) -> &str {
        &self.0
    }
}

#[derive(Debug)]
pub enum KeyringError {
    /// The desktop has no keyring at all.
    Missing(String),
    /// There is a keyring, but it did not give or keep the key.
    Failed(String),
}

impl fmt::Display for KeyringError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (KeyringError::Missing(reason) | KeyringError::Failed(reason)) = self;
        write!(f, "keyring: {reason}")
    }
}

impl Error for KeyringError {}

impl From<glib::Error> for KeyringError {
    fn from(e: glib::Error) -> KeyringError {
        KeyringError::Failed(e.to_string())
    }
}

fn failed(reason: &str) -> KeyringError {
    KeyringError::Failed(reason.to_string())
}

/// Returns the key of the history, creating it the first time. Waits for the
/// user if the keyring is locked.
pub fn load_or_create_key() -> Result<Key, KeyringError> {
    let missing = |e: glib::Error| KeyringError::Missing(e.to_string());
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map_err(missing)?;
    let plain = ("plain", "".to_variant()).to_variant();
    let reply = call(&bus, SERVICE_PATH, SERVICE_INTERFACE, "OpenSession", plain);
    let session = path_at(&reply.map_err(missing)?, 1)?;
    let keyring = Keyring { bus, session };

    if let Some(key) = keyring.find()? {
        return Ok(key);
    }
    let collection = keyring.default_collection()?;
    keyring.unlock(&collection)?;
    // A locked keyring may not tell which entries it has.
    if let Some(key) = keyring.find()? {
        return Ok(key);
    }
    let key = Key::generate().map_err(|e| failed(&e.to_string()))?;
    keyring.save(&collection, &key)?;
    match keyring.find()? {
        Some(saved) if saved == key => Ok(key),
        _ => Err(failed("the key was not saved")),
    }
}

struct Keyring {
    bus: gio::DBusConnection,
    session: ObjectPath,
}

impl Keyring {
    fn service(&self, method: &str, parameters: Variant) -> Result<Variant, glib::Error> {
        call(
            &self.bus,
            SERVICE_PATH,
            SERVICE_INTERFACE,
            method,
            parameters,
        )
    }

    fn find(&self) -> Result<Option<Key>, KeyringError> {
        let attributes = HashMap::from(ATTRIBUTES);
        let found = self.service("SearchItems", (attributes,).to_variant())?;
        let first = |index: usize| {
            let items = found.child_value(index);
            (items.n_children() > 0).then(|| items.child_value(0))
        };
        let item = match (first(0), first(1)) {
            (Some(item), _) => to_path(&item)?,
            (None, Some(item)) => {
                let item = to_path(&item)?;
                self.unlock(&item)?;
                item
            }
            (None, None) => return Ok(None),
        };
        let session = (self.session.clone(),).to_variant();
        let reply = call(
            &self.bus,
            item.as_str(),
            ITEM_INTERFACE,
            "GetSecret",
            session,
        )?;
        let secret: Vec<u8> = reply
            .child_value(0)
            .child_value(2)
            .get()
            .ok_or_else(|| failed("unexpected secret"))?;
        let key = std::str::from_utf8(&secret).ok().and_then(Key::parse);
        key.map(Some)
            .ok_or_else(|| failed("the saved key is damaged"))
    }

    fn default_collection(&self) -> Result<ObjectPath, KeyringError> {
        let reply = self.service("ReadAlias", (DEFAULT_COLLECTION,).to_variant())?;
        let collection = path_at(&reply, 0)?;
        if collection.as_str() == NO_OBJECT {
            return Err(KeyringError::Missing("no default collection".to_string()));
        }
        Ok(collection)
    }

    fn unlock(&self, object: &ObjectPath) -> Result<(), KeyringError> {
        let reply = self.service("Unlock", (vec![object.clone()],).to_variant())?;
        self.prompt(&path_at(&reply, 1)?)
    }

    fn save(&self, collection: &ObjectPath, key: &Key) -> Result<(), KeyringError> {
        let properties = HashMap::from([
            (LABEL_PROPERTY, DISPLAY_NAME.to_variant()),
            (ATTRIBUTES_PROPERTY, HashMap::from(ATTRIBUTES).to_variant()),
        ]);
        let secret = (
            self.session.clone(),
            Vec::<u8>::new(),
            key.as_hex().as_bytes().to_vec(),
            CONTENT_TYPE,
        );
        let reply = call(
            &self.bus,
            collection.as_str(),
            COLLECTION_INTERFACE,
            "CreateItem",
            (properties, secret, true).to_variant(),
        )?;
        self.prompt(&path_at(&reply, 1)?)
    }

    /// Lets the keyring ask the user for permission, if it has to.
    fn prompt(&self, prompt: &ObjectPath) -> Result<(), KeyringError> {
        if prompt.as_str() == NO_OBJECT {
            return Ok(());
        }
        // A context of its own, so that nothing else runs in the meantime.
        let context = glib::MainContext::new();
        let result = context.with_thread_default(|| {
            let is_dismissed = Rc::new(Cell::new(true));
            let main_loop = glib::MainLoop::new(Some(&context), false);
            let (answer, done) = (is_dismissed.clone(), main_loop.clone());
            let _subscription = self.bus.subscribe_to_signal(
                Some(SERVICE),
                Some(PROMPT_INTERFACE),
                Some("Completed"),
                Some(prompt.as_str()),
                None,
                gio::DBusSignalFlags::NONE,
                move |signal| {
                    answer.set(signal.parameters.child_value(0).get().unwrap_or(true));
                    done.quit();
                },
            );
            let timeout = main_loop.clone();
            let source = glib::timeout_source_new(
                PROMPT_TIMEOUT,
                None,
                glib::Priority::DEFAULT,
                move || {
                    timeout.quit();
                    glib::ControlFlow::Break
                },
            );
            source.attach(Some(&context));
            call(
                &self.bus,
                prompt.as_str(),
                PROMPT_INTERFACE,
                "Prompt",
                ("",).to_variant(),
            )?;
            main_loop.run();
            source.destroy();
            Ok::<bool, glib::Error>(is_dismissed.get())
        });
        match result {
            Ok(Ok(false)) => Ok(()),
            Ok(Ok(true)) => Err(failed("it was not unlocked")),
            Ok(Err(e)) => Err(e.into()),
            Err(e) => Err(failed(&e.to_string())),
        }
    }
}

fn call(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    parameters: Variant,
) -> Result<Variant, glib::Error> {
    bus.call_sync(
        Some(SERVICE),
        path,
        interface,
        method,
        Some(&parameters),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    )
}

fn path_at(reply: &Variant, index: usize) -> Result<ObjectPath, KeyringError> {
    to_path(&reply.child_value(index))
}

fn to_path(value: &Variant) -> Result<ObjectPath, KeyringError> {
    value
        .str()
        .and_then(|path| ObjectPath::try_from(path.to_string()).ok())
        .ok_or_else(|| failed("unexpected reply"))
}
