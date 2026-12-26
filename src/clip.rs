use crate::mime;
use gtk::glib;

const CUT_ACTION: &[u8] = b"cut\n";
const COPY_ACTION: &[u8] = b"copy\n";
const PREVIEW_LINES: usize = 3;
const PREVIEW_LINE_CHARS: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text = 0,
    Image = 1,
    Files = 2,
}

impl From<i64> for Kind {
    fn from(value: i64) -> Kind {
        match value {
            1 => Kind::Image,
            2 => Kind::Files,
            _ => Kind::Text,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum ClipEvent {
    New(Clip),
    /// Marked by a password manager. It must not be recorded.
    Secret(Clip),
    /// The clipboard holds something unsupported, blank or too large.
    Ignored,
    /// The clipboard has no owner, usually because the source application quit.
    Cleared,
}

impl ClipEvent {
    pub fn from_read(clip: Option<Clip>, is_secret: bool) -> ClipEvent {
        match clip {
            Some(clip) if is_secret => ClipEvent::Secret(clip),
            Some(clip) => ClipEvent::New(clip),
            None => ClipEvent::Ignored,
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct ReadPlan {
    pub is_secret: bool,
    pub text: Option<String>,
    pub others: Vec<String>,
}

impl ReadPlan {
    /// Returns `None` when nothing in the offer is supported.
    pub fn for_offer<S: AsRef<str>>(offered: &[S]) -> Option<ReadPlan> {
        let has = |mime: &str| offered.iter().any(|o| o.as_ref() == mime);
        let text = mime::TEXT_ALIASES.into_iter().find(|m| has(m));
        let mut others: Vec<&str> = mime::RICH.into_iter().filter(|m| has(m)).collect();
        // Spreadsheets offer cells both as text and as a picture: text wins.
        let image = mime::IMAGES.into_iter().find(|m| text.is_none() && has(m));
        others.extend(image);

        let is_useful =
            text.is_some() || image.is_some() || has(mime::URI_LIST) || has(mime::GNOME_FILES);
        is_useful.then(|| ReadPlan {
            is_secret: has(mime::PASSWORD_HINT),
            text: text.map(String::from),
            others: others.into_iter().map(String::from).collect(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub formats: Vec<(String, Vec<u8>)>,
}

impl Clip {
    /// Returns `None` when nothing worth recording is left after normalizing.
    pub fn new(text: Option<Vec<u8>>, others: Vec<(String, Vec<u8>)>) -> Option<Clip> {
        let text = text
            .map(|raw| String::from_utf8_lossy(&raw).replace('\0', ""))
            .filter(|text| !text.trim().is_empty())
            .map(|text| (mime::TEXT.to_string(), text.into_bytes()));
        let others = others
            .into_iter()
            .filter(|(_, data)| !data.is_empty())
            .map(|(mime, data)| {
                // Replaying an old "cut" would move the files again.
                let data = match data.strip_prefix(CUT_ACTION) {
                    Some(files) if mime == mime::GNOME_FILES => [COPY_ACTION, files].concat(),
                    _ => data,
                };
                (mime, data)
            });
        let clip = Clip {
            formats: text.into_iter().chain(others).collect(),
        };
        clip.identity().is_some().then_some(clip)
    }

    pub fn get(&self, mime: &str) -> Option<&[u8]> {
        self.formats
            .iter()
            .find(|(m, _)| m == mime)
            .map(|(_, data)| data.as_slice())
    }

    pub fn text(&self) -> Option<&str> {
        self.get(mime::TEXT)
            .and_then(|data| std::str::from_utf8(data).ok())
    }

    pub fn image(&self) -> Option<(&str, &[u8])> {
        self.formats
            .iter()
            .find(|(m, _)| m.starts_with(mime::IMAGE_PREFIX))
            .map(|(m, data)| (m.as_str(), data.as_slice()))
    }

    fn files(&self) -> Option<&[u8]> {
        self.get(mime::URI_LIST)
            .or_else(|| self.get(mime::GNOME_FILES))
    }

    pub fn kind(&self) -> Kind {
        if self.image().is_some() {
            Kind::Image
        } else if self.files().is_some() {
            Kind::Files
        } else {
            Kind::Text
        }
    }

    fn identity(&self) -> Option<&[u8]> {
        match self.kind() {
            Kind::Image => self.image().map(|(_, data)| data),
            Kind::Files => self.files(),
            Kind::Text => self.get(mime::TEXT),
        }
    }

    /// Two clips with the same fingerprint are the same history entry.
    pub fn fingerprint(&self) -> String {
        let digest = glib::compute_checksum_for_data(
            glib::ChecksumType::Sha256,
            self.identity().unwrap_or_default(),
        )
        .expect("GLib always supports SHA-256");
        format!("{}:{digest}", self.kind() as i64)
    }

    /// Whether this is what is left of `original` after losing some formats.
    /// Window managers keep such a copy when the source application quits.
    pub fn is_reduced_from(&self, original: &Clip) -> bool {
        self.formats.len() < original.formats.len()
            && self
                .formats
                .iter()
                .all(|(mime, data)| original.get(mime) == Some(data))
    }

    pub fn text_preview(&self) -> String {
        match self.text() {
            Some(text) => shorten(text),
            None => shorten(&String::from_utf8_lossy(self.files().unwrap_or_default())),
        }
    }
}

fn shorten(text: &str) -> String {
    text.lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .take(PREVIEW_LINES)
        .map(|line| {
            line.chars()
                .take(PREVIEW_LINE_CHARS)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}
