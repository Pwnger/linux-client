//! Texts of the window: English in the code, other languages in `po/`. How to add one:
//! core/docs/translation.md.

use adw::gtk::{self, glib};
use msgr_core::client::ClientError;
use msgr_words::{ENGLISH, Files};
pub use msgr_words::{fill, span, tr};

const FILES: Files = include!(concat!(env!("OUT_DIR"), "/po.rs"));

pub fn languages() -> Vec<(&'static str, &'static str)> {
    msgr_words::languages(FILES)
}

/// The first language of the desktop that we have.
pub fn system() -> &'static str {
    let names = glib::language_names();
    let known = names.iter().map(|l| (l, msgr_words::closest(FILES, l)));
    known
        .into_iter()
        .find(|(l, tag)| *tag != ENGLISH || l.starts_with(ENGLISH))
        .map_or(ENGLISH, |f| f.1)
}

/// Labels that already exist do not change: the window is opened again after this.
pub fn choose(tag: &'static str) {
    msgr_words::choose(FILES, tag);
    let first = tag.split('-').next().unwrap_or_default();
    let to_left = ["ar", "fa", "he", "ur"].contains(&first);
    gtk::Widget::set_default_direction(if to_left {
        gtk::TextDirection::Rtl
    } else {
        gtk::TextDirection::Ltr
    });
}

pub fn error(e: ClientError) -> &'static str {
    tr(e.text())
}
