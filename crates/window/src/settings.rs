//! Window settings. They lie unencrypted next to other desktop settings: the language is needed before
//! the password, and there is nothing private here.

use std::io::{ErrorKind, Read};
use std::path::Path;

use gtk::glib;

use crate::start::private_dir;
use crate::tr;

const GROUP: &str = "window";

/// Minutes without a touch before the window locks.
pub(crate) const MINUTES: [i32; 5] = [0, 1, 5, 15, 60];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// One of `tr::languages()`: the one of the system until another is chosen.
    pub language: &'static str,
    /// Minutes of inactivity before locking, 0 means never.
    pub lock_after: i32,
    pub lock_with_screen: bool,
    /// 0 — do not notify, 1 — only that something came, 2 — with the name, 3 — with the name and the text.
    pub notify: i32,
    /// A photo is blurred until it is tapped.
    pub blur: bool,
    /// Neither screenshots nor recordings of the window, where the system can do that.
    pub concealed: bool,
    /// The list of chats shows only the photos.
    pub narrow: bool,
    /// Closing the window leaves the program running, and letters go on arriving.
    pub background: bool,
    /// The locked window offers the other profiles.
    pub switching: bool,
    /// The profile that was opened last.
    pub profile: u32,
}

impl Settings {
    /// What is missing from the file or damaged takes the default, erring on the side of caution.
    pub fn load(path: &Path) -> Self {
        let file = glib::KeyFile::new();
        let _ = file.load_from_file(path, glib::KeyFileFlags::NONE);
        let on = |key: &str| file.boolean(GROUP, key).unwrap_or(true);
        let own = file.string(GROUP, "language").ok();
        let own = own.and_then(|l| tr::languages().into_iter().find(|(tag, _)| *tag == l));
        Self {
            language: own.map_or_else(tr::system, |(tag, _)| tag),
            lock_after: file
                .integer(GROUP, "lock-after-minutes")
                .ok()
                .filter(|m| MINUTES.contains(m))
                .unwrap_or(15),
            lock_with_screen: on("lock-with-screen"),
            notify: file.integer(GROUP, "notify").ok().filter(|n| (0..4).contains(n)).unwrap_or(1),
            blur: file.boolean(GROUP, "blur").unwrap_or(false),
            concealed: on("concealed"),
            narrow: file.boolean(GROUP, "narrow").unwrap_or(false),
            // The Dock of macOS shows such a program and brings its window back. Elsewhere there is no sign of it yet.
            background: file.boolean(GROUP, "background").unwrap_or(cfg!(target_os = "macos")),
            switching: on("switch-when-locked"),
            profile: file
                .integer(GROUP, "profile")
                .ok()
                .and_then(|n| n.try_into().ok())
                .unwrap_or(1),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), glib::Error> {
        let file = glib::KeyFile::new();
        file.set_string(GROUP, "language", self.language);
        file.set_integer(GROUP, "lock-after-minutes", self.lock_after);
        file.set_boolean(GROUP, "lock-with-screen", self.lock_with_screen);
        file.set_integer(GROUP, "notify", self.notify);
        file.set_boolean(GROUP, "blur", self.blur);
        file.set_boolean(GROUP, "concealed", self.concealed);
        file.set_boolean(GROUP, "narrow", self.narrow);
        file.set_boolean(GROUP, "background", self.background);
        file.set_boolean(GROUP, "switch-when-locked", self.switching);
        file.set_integer(GROUP, "profile", self.profile.try_into().unwrap_or(1));
        // Beside a database named by hand another one may lie under this name.
        let mut head = Vec::new();
        let read = std::fs::File::open(path).and_then(|file| file.take(4).read_to_end(&mut head));
        // What cannot be read may be one too.
        let unknown = read.is_err_and(|e| e.kind() != ErrorKind::NotFound);
        if unknown || head == b"redb" {
            return Err(glib::Error::new(glib::FileError::Exist, "a database lies there"));
        }
        // If the folder was not created, the write error will say so.
        let _ = path.parent().map(private_dir);
        file.save_to_file(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_file_means_careful_defaults() {
        let dir = std::env::temp_dir().join(format!("msgr-settings-{}", std::process::id()));
        let path = dir.join("new").join("settings.ini");
        let first = Settings::load(&path);
        assert_eq!((first.lock_after, first.lock_with_screen, first.notify), (15, true, 1));
        assert!(first.concealed);
        let own = Settings {
            language: "ru",
            lock_after: 0,
            lock_with_screen: false,
            notify: 3,
            blur: true,
            concealed: false,
            narrow: true,
            background: true,
            switching: false,
            profile: 3,
        };
        own.save(&path).unwrap();
        assert_eq!(Settings::load(&path), own);
        for bad in [
            "[window]\nlanguage=xx\nlock-after-minutes=-5\nnotify=9\n",
            "[window]\nlock-after-minutes=2\n",
            "\0\u{1}[[",
        ] {
            std::fs::write(&path, bad).unwrap();
            assert_eq!(Settings::load(&path), first);
        }
        std::fs::write(&path, b"redb and the rest").unwrap();
        assert!(own.save(&path).is_err());
        let unknown = own.save(&dir).unwrap_err();
        assert!(unknown.matches(glib::FileError::Exist), "nobody knows what lies there: {unknown}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
