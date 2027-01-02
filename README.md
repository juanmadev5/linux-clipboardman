# Clipboardman

A clipboard manager for the Linux desktop. It lives in the system tray, remembers
the text, images and files you copy, and lets you find and paste them again.

Written in Rust with GTK 4. Works on X11 and Wayland, in English and Spanish.

| History | Dark theme | Tray menu | Settings |
| :---: | :---: | :---: | :---: |
| <img src="docs/history.png" width="300" alt="History window with a pinned link, a command, code, an image and a file"> | <img src="docs/history-dark.png" width="300" alt="The same window with the dark theme"> | <img src="docs/tray.png" width="300" alt="Tray menu with the pinned and recent entries"> | <img src="docs/settings.png" width="300" alt="Settings page"> |

## Features

- **Everything you copy:** plain and rich text, images with thumbnails, and files.
- **Search** over the full text of every entry.
- **Pinned entries** stay on top and survive "Clear all except pinned".
- **Automatic paste** into the window you were using, on X11.
- **Nothing gets lost** when you close the application you copied from.
- **Encrypted history**, with a key kept in the keyring of your desktop.
- **Passwords stay out:** content marked as secret by password managers such as
  KeePassXC is never saved. Private keys, well-known access tokens and card numbers
  are skipped too, even if they are not marked.
- **Pause** the history from the tray or the settings.

## Installation

Download the `.deb` from the
[latest release](https://github.com/juanmadev5/linux-clipboardman/releases/latest) and
open it, or build it yourself:

### Debian, Ubuntu, Linux Mint

Building needs Rust 1.92 or newer, a C compiler, Perl and the GTK 4 headers:

```sh
sudo apt install build-essential libgtk-4-dev
./packaging/build-deb.sh
```

If you do not have Rust, get it from [rustup.rs](https://rustup.rs). Then open the
`.deb` file created in `target/` to install it, or run
`sudo apt install ./target/clipboardman_*.deb`. Both also install what it needs; `dpkg -i`
does not. The package works on the
distribution release it was built on and on newer ones.

### Other distributions

Install Rust, a C compiler, Make, Perl and the GTK 4 development package, then run:

```sh
cargo build --release
sudo install -Dm755 target/release/clipboardman /usr/local/bin/clipboardman
sudo install -Dm644 packaging/dev.clipboardman.Clipboardman.desktop \
  /usr/local/share/applications/dev.clipboardman.Clipboardman.desktop
```

## Usage

1. Open **Clipboardman** from the applications menu. From then on it starts with
   your session.
2. Click the gear and turn on **Open with Super+V**.
3. Copy things as usual. Press Super+V, or click the tray icon, to get them back.

The tray menu also lists the pinned and most recent entries. Choosing one there
copies it, ready to be pasted.

| Key | Action |
| --- | --- |
| Any text | Search |
| <kbd>↑</kbd> <kbd>↓</kbd> | Move through the entries |
| <kbd>Enter</kbd> | Use the selected entry |
| <kbd>Ctrl</kbd>+<kbd>P</kbd> | Pin or unpin |
| <kbd>Shift</kbd>+<kbd>Delete</kbd> | Delete |
| <kbd>Esc</kbd> | Close |

## Desktop support

| Desktop | Tray icon | Super+V | Automatic paste | Tested |
| --- | --- | --- | --- | --- |
| Cinnamon (X11) | Yes | Yes | Yes | 6.8 |
| XFCE (X11) | Yes | Yes | Yes | 4.20, except the tray |
| MATE (X11) | Yes | Yes [^mate] | Yes | 1.26, except the tray |
| GNOME (Wayland) | With an extension [^gnome] | Yes [^super-m] | No [^wayland] | 50 |
| Sway (Wayland) | If the bar supports it | By hand [^manual] | No [^wayland] | 1.11, except the tray |
| KDE Plasma, Hyprland (Wayland) | If the panel supports it | By hand [^manual] | No [^wayland] | No |

[^mate]: MATE sometimes ignores a new shortcut until you log in again.
[^gnome]: [AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/),
    which Ubuntu already includes. Without it, use Super+V or the applications menu.
[^super-m]: GNOME opens the notification list with Super+V. While the option is
    on, use Super+M for that.
[^manual]: Bind a key to the `clipboardman` command in the desktop settings.
[^wayland]: Wayland does not let applications send keys to other windows. The
    entry is copied, so press Ctrl+V.

## Configuration

The common options are in the settings page. The limits can be changed in
`~/.config/clipboardman/config.ini`, and apply the next time it starts:

```ini
[clipboardman]
# Entries to keep, not counting the pinned ones
max_entries=200
# Largest text or image to save, in MB
max_item_mb=32
# Space for all the entries that are not pinned, in MB
max_total_mb=512
# Days to keep the entries that are not used or pinned. 0 keeps them forever
max_age_days=30
```

## Privacy

The history never leaves your computer. It is stored in
`~/.local/share/clipboardman/history.db`, which only your user can read, encrypted
with SQLCipher. The key is in the keyring of the desktop (GNOME Keyring, KWallet or
KeePassXC). This protects the file if someone gets the disk or a backup, but not from
programs that run as your user while the keyring is unlocked.

- A history saved by an older version is encrypted the first time it is opened.
- If the keyring is locked and you do not unlock it, nothing is written to the disk:
  what you copy is forgotten when you quit, and the saved history is left alone.
- If the desktop has no keyring, the history is saved without encryption. The
  settings page tells which is the case.
- Without the key the history cannot be recovered.

An ordinary password is only recognized if the application marks it as secret. If
yours does not, pause the history first or delete the entry after using it.

## Uninstalling

Turn off **Open with Super+V** and **Start with the session** in the settings, quit
the application and remove the `clipboardman` package. To delete the history and
the options too:

```sh
rm -r ~/.local/share/clipboardman ~/.config/clipboardman
```

## Development

```sh
cargo run
cargo test
cargo clippy --all-targets
```

| Path | Contents |
| --- | --- |
| `src/app.rs` | Application state; connects everything below |
| `src/gdk_clipboard.rs` | Clipboard on X11, GNOME and Cinnamon |
| `src/wayland_clipboard.rs` | Clipboard on compositors with data-control |
| `src/x11.rs` | Focus, automatic paste and password detection on X11 |
| `src/store.rs` | History database (SQLite) |
| `src/keyring.rs` | Key of the history, in the desktop keyring |
| `src/sensitive.rs` | Detection of keys, tokens and card numbers |
| `src/shortcut.rs` | Keyboard shortcut on each desktop |
| `src/ui.rs`, `src/tray.rs` | Window and tray icon |
| `src/i18n.rs` | Translations |

## Contributing

Everyone is welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first, and send pull requests
to the `dev` branch. Security problems are [reported in private](SECURITY.md).

## License

Clipboardman is free software under the [GNU General Public License](LICENSE), version 3 or
later. You can use, change and share it, as long as the versions you share stay under the
same license.
