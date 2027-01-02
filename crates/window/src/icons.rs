//! Keeps the icons of the window for as long as the program runs.
//!
//! GTK itself keeps only the last hundred. A thread that has loaded one more may drop an icon that nobody shows, and if the
//! window asks for the same one at that moment, GTK takes hold of freed memory and the program crashes (seen in 4.18, the
//! code is the same in 4.24). An icon that we hold is never dropped, and no thread loads it a second time.

use gtk::{gio, prelude::*};
use std::cell::{Cell, RefCell};
use std::{collections::HashMap, mem::ManuallyDrop};

/// Ours and those that GTK and libadwaita put into their own widgets.
const USUAL: &str = "action-unavailable adw-entry-apply application-rss+xml audio-input-microphone auth-fingerprint avatar-default \
    camera-photo caps-lock channel-secure contact-new dialog-password dialog-warning document-edit document-open \
    document-save edit-clear edit-copy edit-find edit-undo face-smile face-smile-big folder-download go-next \
    go-previous help-about image-missing image-x-generic insert-link list-add mail-attachment mail-reply-sender \
    mail-send media-playback-pause media-playback-start media-playback-stop network-server network-wireless \
    object-rotate-right object-select pan-down pan-end pan-start pan-up \
    preferences-system process-working security-high sidebar-show starred switch-off switch-on system-lock-screen \
    system-log-out system-search system-switch-user system-users text-x-generic user-available user-trash \
    video-x-generic view-conceal view-continuous view-more view-pin view-reveal window-close window-maximize \
    window-minimize window-restore";

/// Those of another size than the usual 16.
const OTHER: [(&str, i32); 20] = [
    ("application-rss+xml", 10),
    ("system-users", 10),
    ("avatar-default", 11),
    ("view-conceal", 12),
    ("view-pin", 12),
    ("avatar-default", 18),
    ("avatar-default", 24),
    ("mark-location", 24),
    ("face-smile", 32),
    ("image-x-generic", 32),
    ("media-playback-start", 32),
    ("process-working", 32),
    ("video-x-generic", 32),
    ("camera-photo", 36),
    ("document-save", 48),
    ("avatar-default", 64),
    ("camera-photo", 64),
    ("system-lock-screen", 96),
    ("edit-find", 128),
    ("user-available", 128),
];

fn load(window: &gtk::Widget) -> Vec<gtk::IconPaintable> {
    let (theme, scale) = (gtk::IconTheme::for_display(&window.display()), window.scale_factor());
    let usual = USUAL.split_whitespace().map(|name| (name, 16));
    // As GTK itself asks: for a widget ahead of time, for one that is being drawn already, for the buttons of a window and
    // for a style.
    let load = |(name, size)| {
        let name = format!("{name}-symbolic");
        let (ahead, none) = (gtk::IconLookupFlags::PRELOAD, gtk::IconLookupFlags::empty());
        let icon = gio::ThemedIcon::new(&name);
        let button = gio::ThemedIcon::with_default_fallbacks(&name);
        let widget = |icon: &gio::ThemedIcon, flags| {
            theme.lookup_by_gicon(icon, size, scale, window.direction(), flags)
        };
        let style = theme.lookup_icon(&name, &[], size, scale, gtk::TextDirection::None, none);
        [widget(&icon, ahead), widget(&icon, none), widget(&button, ahead), style]
    };
    usual.chain(OTHER).flat_map(load).collect()
}

/// By the density of the screen and the direction of the language.
type Held = HashMap<(i32, gtk::TextDirection), Vec<gtk::IconPaintable>>;

thread_local! {
    /// Not by window: between one that closes and the next one nobody would hold them.
    static HELD: ManuallyDrop<RefCell<Held>> = ManuallyDrop::default();
}

/// Takes them anew when the screen has another density or the person another theme.
pub fn hold(window: &impl IsA<gtk::Widget>) {
    let take = |window: &gtk::Widget| {
        let new = load(window);
        // The former ones go only now.
        let kind = (window.scale_factor(), window.direction());
        drop(HELD.with(|held| held.borrow_mut().insert(kind, new)));
    };
    let window = window.upcast_ref::<gtk::Widget>();
    take(window);
    window.connect_scale_factor_notify(take);
    let theme = gtk::IconTheme::for_display(&window.display());
    // The theme outlives the window.
    let known = window.downgrade();
    let heard = theme.connect_changed(move |_| known.upgrade().iter().for_each(take));
    let heard = Cell::new(Some(heard));
    window.connect_destroy(move |_| heard.take().into_iter().for_each(|id| theme.disconnect(id)));
}

#[cfg(test)]
pub fn held() -> Vec<gtk::glib::WeakRef<gtk::IconPaintable>> {
    HELD.with(|held| held.borrow().values().flatten().map(ObjectExt::downgrade).collect())
}

/// The icons seen in this widget and in all in it that are not held in their size.
#[cfg(test)]
pub fn loose(widget: &gtk::Widget) -> Vec<String> {
    let inner = std::iter::successors(widget.first_child(), WidgetExt::next_sibling);
    let mut all: Vec<_> = inner.flat_map(|child| loose(&child)).collect();
    let image = widget.downcast_ref::<gtk::Image>().filter(|image| image.is_mapped());
    if let Some((image, name)) = image.and_then(|image| Some((image, image.icon_name()?))) {
        let large = image.icon_size() == gtk::IconSize::Large;
        let size = if image.pixel_size() > 0 { image.pixel_size() } else { 16 << u32::from(large) };
        let usual =
            || size == 16 && USUAL.split_whitespace().any(|n| name == format!("{n}-symbolic"));
        let other = |(n, of): &(&str, i32)| *of == size && name == format!("{n}-symbolic");
        if !usual() && !OTHER.iter().any(other) {
            all.push(format!("{name} {size}"));
        }
    }
    all
}

#[test]
fn every_icon_of_the_window_is_held() {
    let files = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap();
    let files = files.map(|file| file.unwrap().path());
    for file in files.filter(|file| file.extension().is_some_and(|e| e == "rs")) {
        let text = std::fs::read_to_string(file).unwrap();
        for name in text.split('"').filter_map(|part| part.strip_suffix("-symbolic")) {
            let plain = !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_lowercase() || b"-+".contains(&b));
            let known =
                USUAL.split_whitespace().any(|n| n == name) || OTHER.iter().any(|o| o.0 == name);
            assert!(!plain || known, "{name} is missing in the list");
        }
    }
}
