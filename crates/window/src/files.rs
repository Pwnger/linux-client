//! Files of any kind, attachments for one viewing, and places.

use std::io::{ErrorKind, Read};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use msgr_core::client::{Client, ClientError};
use msgr_core::media::{decode_voice, open_photo};
use msgr_core::model::{Body, Kind, Message, MessageStatus, Spot};
use zeroize::Zeroizing;

use crate::audio::Player;
use crate::dialogs::{dialog, note};
use crate::tr::{fill, tr};
use crate::{App, put_away, signs};

/// What kind of attachment this is.
pub(crate) fn sort(kind: Kind) -> &'static str {
    match kind {
        Kind::Photo { .. } => tr("Photo"),
        Kind::Voice { .. } => tr("Voice"),
        Kind::Video { .. } => tr("Video"),
        Kind::Circle { .. } => tr("Video circle"),
        Kind::File => tr("File"),
        Kind::Spot => tr("Location"),
    }
}

/// The name a saved attachment gets if the person does not change it.
pub(crate) fn saved_name(kind: Kind, blob: u64, name: &str) -> String {
    match kind {
        Kind::Photo { .. } => format!("{blob}.jpg"),
        Kind::Voice { .. } => format!("{blob}.wav"),
        Kind::Video { .. } | Kind::Circle { .. } => format!("{blob}.mp4"),
        // The core has already made it harmless.
        Kind::File | Kind::Spot => name.to_owned(),
    }
}

pub(crate) fn megabytes(size: u64) -> String {
    fill(tr("{size} MB"), &[("size", &format!("{:.1}", size as f64 / 1e6))])
}

fn degrees(spot: &Spot) -> (String, String) {
    let text = |part: i32| format!("{:.6}", f64::from(part) / 1e7);
    (text(spot.lat), text(spot.lon))
}

/// Sites with maps for a computer that has no program for them.
fn sites(spot: &Spot) -> [(&'static str, String); 3] {
    let (lat, lon) = degrees(spot);
    [
        (
            "OpenStreetMap",
            format!("https://www.openstreetmap.org/?mlat={lat}&mlon={lon}#map=17/{lat}/{lon}"),
        ),
        ("Google Maps", format!("https://www.google.com/maps/search/?api=1&query={lat}%2C{lon}")),
        ("Yandex Maps", format!("https://yandex.com/maps/?pt={lon},{lat}&z=17&l=map")),
    ]
}

const PHOTOS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

/// By its first bytes too: Windows and macOS know few kinds of files, and a photo taken for something else would go with
/// its metadata.
fn photo(path: &Path) -> bool {
    let (kind, _) = gio::content_type_guess(Some(path), None::<&[u8]>);
    let ending = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    if gio::content_type_get_mime_type(&kind).is_some_and(|mime| mime.starts_with("image/"))
        || PHOTOS.iter().any(|known| ending.eq_ignore_ascii_case(known))
    {
        return true;
    }
    // What cannot be looked at goes as a photo: that way its metadata stays here.
    match std::fs::metadata(path) {
        Ok(what) if !what.is_file() => return false,
        Err(_) => return true,
        Ok(_) => {}
    }
    let mut head = [0; 12];
    let read = std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut head));
    read.is_err_and(|e| e.kind() != ErrorKind::UnexpectedEof)
        // JPEG, PNG, TIFF and the raw files of cameras.
        || [&b"\xff\xd8\xff"[..], b"\x89PNG", b"II*\0", b"MM\0*"].iter().any(|s| head.starts_with(s))
        // WebP, then HEIC, AVIF and CR3.
        || head.starts_with(b"RIFF") && head.ends_with(b"WEBP")
        || matches!(&head, [_, _, _, _, b'f', b't', b'y', b'p', kind @ ..]
            if [b"hei", b"hev", b"mif", b"msf", b"avi", b"crx"].iter().any(|k| kind.starts_with(*k)))
}

/// Only what can be sent as a photo.
pub(crate) fn photos_only() -> gtk::FileFilter {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(tr("Photos: JPEG, PNG, WebP")));
    ["image/jpeg", "image/png", "image/webp"].iter().for_each(|mime| filter.add_mime_type(mime));
    // Windows knows one ending for a kind, and for some none.
    PHOTOS.iter().for_each(|ending| filter.add_suffix(ending));
    filter
}

/// Takes the whole of a one-time file into memory and destroys it in the database.
fn once(
    client: &Client,
    (chat, seq): (u32, u64),
    wanted: impl Fn() -> bool,
) -> Result<Zeroizing<Vec<u8>>, ClientError> {
    let blob = client.open_once_for(chat, seq, wanted)?;
    let file = client.read_file(blob, 0, u32::MAX).map(Zeroizing::new);
    // Its key is gone already: a full disk must not cost the only viewing.
    let _ = client.drop_file(blob);
    file
}

impl App {
    /// A photo is prepared, anything else goes as it is. `aim` is the chat it was dropped on and the letter it answers.
    pub(crate) fn send_dropped(self: &Rc<Self>, file: &gio::File, aim: (Option<u32>, Option<u64>)) {
        let (Some(id), to) = aim else { return };
        let Some(path) = file.path() else {
            return self
                .toast(tr("Only a place on this computer will do: copy the file here first"));
        };
        let file = file.clone();
        // The disk may be slow or far away.
        self.background(
            move || photo(&path),
            move |app, photo| {
                // To where it was dropped, even if another chat is open by now.
                if photo {
                    app.send_photo(&file, id, to);
                } else {
                    app.send_any(&file, id, to);
                }
            },
        );
    }

    pub(crate) fn choose_file(self: &Rc<Self>) {
        let title = tr("Send a file as it is");
        let dialog = gtk::FileDialog::builder().title(title).build();
        let Some(id) = self.current.get() else { return };
        self.pick(&dialog, false, move |app, file| {
            // A hidden chat closes when the window loses focus: the file was not for the next one.
            if app.current.get() == Some(id) {
                app.send_any(file, id, app.quoted.get());
            }
        });
    }

    /// A file that is not too heavy goes at once; about a heavy one the person decides.
    pub(crate) fn send_any(self: &Rc<Self>, file: &gio::File, id: u32, to: Option<u64>) {
        let (Some(client), Some(path)) = (self.client(), file.path()) else { return };
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        let Some(advised) = self.check(client.advised(id)) else { return };
        let send = move |app: &Rc<Self>, client: Arc<Client>| {
            let path = path.clone();
            let work = move || client.send_path(id, to, &path);
            app.background(work, move |app, result| app.answered(result, id, to));
        };
        if size <= u64::from(advised) {
            return send(self, client);
        }
        let text = tr(
            "It has {size}, and in this chat we advise up to {advised}. It moves while both of you are \
             online and goes on from the same place after a break.",
        );
        let (size, advised) = (megabytes(size), megabytes(advised.into()));
        let text = fill(text, &[("size", &size), ("advised", &advised)]);
        let yes = tr("Send anyway");
        self.sure(tr("A big file"), &text, yes, move |app, _| {
            if let Some(client) = app.client() {
                send(app, client);
            }
        });
    }

    /// What an attachment for one viewing looks like in the chat: nothing of it but its kind and a one in a circle.
    pub(crate) fn sealed(self: &Rc<Self>, m: &Message, kind: Kind, blob: u64) -> gtk::Widget {
        let seal = |state: &str, spent: bool| {
            let what = gtk::Label::builder().label(sort(kind)).xalign(0.0);
            let state = gtk::Label::builder().label(state).xalign(0.0).wrap(true);
            let state = state.natural_wrap_mode(gtk::NaturalWrapMode::None);
            let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical);
            let words = words.valign(gtk::Align::Center).build();
            words.append(&what.css_classes(["heading"]).build());
            words.append(&state.css_classes(["caption", "dim-label"]).build());
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.append(&signs::once(spent));
            row.append(&words);
            row
        };
        if m.outgoing || matches!(m.status, MessageStatus::Failed | MessageStatus::Cancelled) {
            return seal(tr("to be seen once"), false).upcast();
        }
        if m.spent {
            let heard = matches!(kind, Kind::Voice { .. });
            return seal(if heard { tr("Listened to") } else { tr("Viewed") }, true).upcast();
        }
        if matches!(kind, Kind::Video { .. } | Kind::Circle { .. }) {
            // shortcut: there is no player here, and saving would break the sender's wish; needs GStreamer.
            return seal(tr("to be seen once, this program cannot show it yet"), false).upcast();
        }
        let open = gtk::Button::builder().name(format!("once-{}", m.seq));
        let open = open.child(&seal(tr("opens once"), false)).css_classes(["flat", "seal"]).build();
        let (app, seq) = (self.clone(), m.seq);
        open.connect_clicked(move |_| app.open_once(seq, kind, blob));
        open.upcast()
    }

    /// The file leaves the disk before anything is shown, so whatever happens next it is seen once.
    fn open_once(self: &Rc<Self>, seq: u64, kind: Kind, blob: u64) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        // One at a time: whoever leaves closes everything that is open.
        if self.wanted.borrow().is_some() {
            return;
        }
        let voice = matches!(kind, Kind::Voice { .. });
        if voice && (self.records() || self.sending.get()) {
            return self.toast(tr("Send or discard your recording first"));
        }
        // With nothing to sound with it would be spent and not heard.
        let player = if voice { Player::start().map(Some) } else { Ok(None) };
        let Ok(player) = player else { return self.toast(tr("Sound is unavailable")) };
        let turn = (id, seq);
        // Every opening has its own: one that was given up must not pass for the next one of the same letter.
        let wanted = Arc::new(AtomicBool::new(true));
        self.wanted.replace(Some(wanted.clone()));
        let still = wanted.clone();
        if let Some(player) = player {
            self.stop_sound();
            let hushed = self.hushed.get();
            let broken = player.0.broken.clone();
            // The sound may be lost while the database is busy.
            let works = move || wanted.load(Relaxed) && !broken.load(Relaxed);
            let work = move || once(&client, turn, works).and_then(|file| decode_voice(&file));
            return self.background(work, move |app, voice| {
                if voice.is_err() && player.0.broken.load(Relaxed) {
                    app.shown_now(turn, &still);
                    return app.toast(tr("Sound is unavailable"));
                }
                if !app.shown_now(turn, &still) && voice.is_err() {
                    return;
                }
                let Some(samples) = app.check(voice) else { return };
                // Another chat is open by now: nobody expects this voice.
                if !app.records() && app.hushed.get() == hushed && app.here(turn) {
                    app.toast(tr("Playing once"));
                    app.sound(Some(turn), blob, player, samples);
                }
            });
        }
        if let Kind::Spot = kind {
            let work = move || {
                let blob = client.open_once_for(id, seq, || wanted.load(Relaxed))?;
                let spot = client.spot(blob);
                let _ = client.drop_file(blob);
                spot
            };
            return self.background(work, move |app, spot| {
                if !app.shown_now(turn, &still) {
                    return;
                }
                let Some(spot) = app.check(spot) else { return };
                app.show_once(seq, &app.pin(seq, spot));
            });
        }
        let work = move || {
            let p = open_photo(&once(&client, turn, || wanted.load(Relaxed))?)?;
            let (w, h) = (p.width as i32, p.height as i32);
            // Wiped together with the picture.
            let bytes = glib::Bytes::from_owned(Zeroizing::new(p.rgba));
            let format = gdk::MemoryFormat::R8g8b8a8;
            Ok(gdk::MemoryTexture::new(w, h, format, &bytes, p.width as usize * 4))
        };
        self.background(work, move |app, photo: Result<gdk::MemoryTexture, ClientError>| {
            // Minimised before it could be shown: it does not wait on the screen for whoever comes back.
            if !app.shown_now(turn, &still) {
                return;
            }
            let Some(photo) = app.check(photo) else { return };
            let picture = gtk::Picture::builder().paintable(&photo).vexpand(true);
            let picture = picture.alternative_text(tr("Photo")).build();
            let window = app.show_once(seq, &picture);
            window.set_content_width(900);
            window.set_content_height(700);
            window.connect_closed(move |_| picture.set_paintable(gdk::Paintable::NONE));
        });
    }

    fn show_once(&self, seq: u64, what: &impl IsA<gtk::Widget>) -> adw::Dialog {
        let (window, body) = dialog("once", tr("View once"));
        // The choice of a map may have been opened while the photo was being read.
        self.bind(seq, &window);
        body.append(&note(tr("Close or minimise it, and it is gone for good")));
        body.append(what);
        window.present(Some(&self.window));
        window
    }

    /// The window is no longer on the screen. An invitation opened from a letter waits, a name may be typed there already, and so does an
    /// ordinary photo.
    pub(crate) fn aside(&self) {
        if self.shown().is_some_and(|d| ["join", "view"].contains(&d.widget_name().as_str())) {
            self.unwanted();
        } else {
            self.close_once();
        }
    }

    pub(crate) fn close_once(&self) {
        self.unwanted();
        self.shut();
    }

    /// An opening that still waits for the database leaves the letter as it was.
    pub(crate) fn unwanted(&self) {
        if let Some(wanted) = self.wanted.take() {
            wanted.store(false, Relaxed);
        }
    }

    /// Nobody has left since this opening began.
    fn shown_now(&self, turn: (u32, u64), wanted: &AtomicBool) -> bool {
        let same = wanted.load(Relaxed);
        if same {
            self.wanted.take();
        }
        // Its time may have come while it was being read.
        same && self.here(turn)
    }

    /// This dialog or page shows something of a letter and closes together with it.
    pub(crate) fn bind(&self, seq: u64, what: &impl IsA<gtk::Widget>) {
        self.shut();
        self.showing.replace(Some((seq, what.upcast_ref().downgrade())));
    }

    /// What `bind` has been told about, while it is there.
    pub(crate) fn shown(&self) -> Option<gtk::Widget> {
        self.showing.borrow().as_ref().and_then(|(_, what)| what.upgrade())
    }

    pub(crate) fn shut(&self) {
        let open = self.showing.take().and_then(|(_, what)| what.upgrade());
        // Closed by the person already, it has no place in the window.
        let Some(open) = open.filter(|w| w.root().is_some()) else { return };
        match open.downcast::<adw::Dialog>() {
            Ok(dialog) => put_away(&dialog),
            Err(page) => {
                self.pages.set_visible_child_name("main");
                self.pages.remove(&page);
            }
        }
    }

    /// A place: coordinates and accuracy. We never load a map ourselves: that would tell its owner.
    pub(crate) fn pin(self: &Rc<Self>, seq: u64, spot: Spot) -> gtk::Widget {
        let (lat, lon) = degrees(&spot);
        let accuracy = tr("Accuracy: ±{count} m");
        let accuracy = fill(accuracy, &[("count", &spot.accuracy.to_string())]);
        let text = format!("{lat}, {lon}\n{accuracy}");
        let open = gtk::Button::builder().name(format!("place-{seq}")).label(text);
        let open = open.tooltip_text(tr("Open on a map")).build();
        let app = self.clone();
        open.connect_clicked(move |_| app.show_place(seq, &spot));
        open.upcast()
    }

    fn show_place(self: &Rc<Self>, seq: u64, spot: &Spot) {
        // For one viewing it closes with the choice, and the place is gone.
        let name = if self.holds("once") { "once" } else { "map" };
        self.shut();
        if gio::AppInfo::default_for_uri_scheme("geo").is_some() {
            let (lat, lon) = degrees(spot);
            return self.launch(&format!("geo:{lat},{lon}"));
        }
        let (window, body) = dialog(name, tr("Open on a map"));
        body.append(&note(tr(
            "There is no map program on this computer. The site you choose will learn this place.",
        )));
        for (i, (name, address)) in sites(spot).into_iter().enumerate() {
            let button = gtk::Button::builder().name(format!("map-{i}")).label(name).build();
            let (app, window) = (self.clone(), window.clone());
            button.connect_clicked(move |_| {
                window.close();
                app.launch(&address);
            });
            body.append(&button);
        }
        self.bind(seq, &window);
        window.present(Some(&self.window));
    }

    pub(crate) fn launch(self: &Rc<Self>, address: &str) {
        let app = self.clone();
        let done = move |result: Result<(), glib::Error>| {
            if result.is_err() {
                app.toast(tr("Could not open it"));
            }
        };
        gtk::UriLauncher::new(address).launch(Some(&self.window), gio::Cancellable::NONE, done);
    }

    /// Deletes one letter on this device. One that has not left it yet never will.
    pub(crate) fn ask_erase(self: &Rc<Self>, m: &Message) {
        let Some(id) = self.current.get() else { return };
        let file = if let Body::Media { blob, .. } = m.body { Some(blob) } else { None };
        let way = m.outgoing && !matches!(m.status, MessageStatus::Delivered);
        let text = if self.channel().is_some_and(|c| c.mine) {
            tr(
                "The post will no longer be shown here. It stays in the channel with its attachment, and \
                 readers still get it from this device.",
            )
        } else if way {
            tr(
                "It has not reached everyone yet, and this device will send it no more. Copies already \
                 on their way may still arrive, and those who have it keep it.",
            )
        } else {
            tr("It will be erased on this device only, together with its attachment.")
        };
        let (title, yes) = (tr("Delete the message?"), tr("Delete"));
        let seq = m.seq;
        self.sure(title, text, yes, move |app, _| {
            let Some(client) = app.client() else { return };
            if app.player.borrow().as_ref().is_some_and(|(b, _)| Some(*b) == file) {
                app.stop_sound();
            }
            // Wiping a big file takes a while.
            let work = move || client.remove_message(id, seq);
            app.background(work, |app, result| {
                app.check(result);
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_is_known_by_its_name() {
        for name in ["a.jpg", "B.JPEG", "c.webp", "d.gif"] {
            assert!(photo(Path::new(name)), "{name}");
        }
        // It is not there, so nobody can tell what it is.
        assert!(photo(Path::new("/nowhere/photo.pdf")));
    }

    #[test]
    fn a_photo_without_a_name_is_known_by_its_beginning() {
        let path = std::env::temp_dir().join(format!("msgr-photo-{}", std::process::id()));
        let is = |head: &[u8]| {
            std::fs::write(&path, head).unwrap();
            photo(&path)
        };
        assert!(is(b"\xff\xd8\xff\xe1 Exif  II*\0") && is(b"RIFF\x10\0\0\0WEBPVP8 "));
        assert!(is(b"\0\0\0\x18ftypheic\0\0\0\0") && is(b"II*\0\x08\0\0\0\0\0\0\0"));
        assert!(!is(b"\0\0\0\x18ftypisom\0\0\0\0") && !is(b"%PDF-1.7 and more") && !is(b""));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_place_goes_to_every_site_the_right_way_round() {
        let spot = Spot { lat: -338_567_840, lon: 1_512_152_970, accuracy: 12 };
        let all = sites(&spot).map(|(_, address)| address);
        for (address, part) in all.iter().zip([
            "mlat=-33.856784&mlon=151.215297",
            "query=-33.856784%2C151.215297",
            "pt=151.215297,-33.856784",
        ]) {
            assert!(address.contains(part), "{address}");
        }
    }
}
