pub const TEXT: &str = "text/plain;charset=utf-8";
pub const HTML: &str = "text/html";
pub const URI_LIST: &str = "text/uri-list";
pub const GNOME_FILES: &str = "x-special/gnome-copied-files";
pub const PNG: &str = "image/png";

/// Set by password managers to ask clipboard managers not to record the content.
pub const PASSWORD_HINT: &str = "x-kde-passwordManagerHint";
/// Marks our own Wayland offers so they are not recorded again.
pub const OWN_OFFER: &str = "application/x-clipboardman-owner";

pub const IMAGE_PREFIX: &str = "image/";

/// Names under which text is offered, in order of preference.
pub const TEXT_ALIASES: [&str; 5] = [TEXT, "UTF8_STRING", "text/plain", "TEXT", "STRING"];
pub const RICH: [&str; 3] = [HTML, URI_LIST, GNOME_FILES];
/// Supported images, in order of preference.
pub const IMAGES: [&str; 6] = [
    PNG,
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/bmp",
    "image/tiff",
];
