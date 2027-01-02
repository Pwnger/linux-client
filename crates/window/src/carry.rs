//! Files that are dropped on the chat, pasted into its field or chosen. A photo opens to be looked over, everything else
//! waits by the field like a recording. Nothing goes by itself.

use std::cell::Cell;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use msgr_core::client::ClientError;
use msgr_core::files::file_name;
use msgr_core::media::{MAX_PICTURE, VOICE_RATE, read_most};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use zeroize::Zeroizing;

use crate::App;
use crate::chat::Taking;
use crate::files::{photo, weight};
use crate::tr::{fill, tr};

/// Longer sounds are not read to be shown: a file goes as it is anyway.
const LONGEST_SECS: usize = 15 * 60;

/// A file that waits to be sent.
pub(crate) struct Held {
    /// Taken away and put here again, the same file is another one: it is told by the pointer.
    pub(crate) path: Arc<Path>,
    size: u64,
}

/// The chat, the letter that is answered, and which visit to the chat it is: what comes late is not for the next one.
type Aim = (Option<u32>, Option<u64>, u32);

/// The words over a chat that something is dragged to.
pub(crate) fn landing() -> gtk::Revealer {
    let icon = gtk::Image::builder().icon_name("document-save-symbolic").pixel_size(48).build();
    let title = gtk::Label::builder().label(tr("Drop it here")).css_classes(["title-2"]).build();
    let about = tr("You will see it before it is sent");
    let about = gtk::Label::builder().label(about).css_classes(["dim-label"]).build();
    let place = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12);
    let place = place.css_classes(["landing"]).build();
    let inner = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12);
    let inner = inner.vexpand(true).valign(gtk::Align::Center).build();
    [icon.upcast_ref::<gtk::Widget>(), title.upcast_ref(), about.upcast_ref()]
        .iter()
        .for_each(|part| inner.append(*part));
    place.append(&inner);
    let landing = gtk::Revealer::builder().name("landing").child(&place).can_target(false);
    let landing = landing.transition_type(gtk::RevealerTransitionType::Crossfade);
    landing.transition_duration(180).build()
}

impl App {
    pub(crate) fn connect_carrying(self: &Rc<Self>) {
        let drop = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY);
        drop.set_types(&[gdk::FileList::static_type(), gdk::Texture::static_type()]);
        // A slow program gives the file some time after it has been let go, and another chat may be open by then.
        let aimed = Rc::new(Cell::new(None));
        let (app, aim) = (Rc::downgrade(self), aimed.clone());
        let over = move |_: &gtk::DropTarget, _: f64, _: f64| {
            let app = app.upgrade().filter(|app| app.current.get().is_some());
            let Some(app) = app.filter(|app| app.chat.may_write()) else {
                return gdk::DragAction::empty();
            };
            aim.set(Some((app.turns.get(), app.aim())));
            app.chat.hover(true);
            gdk::DragAction::COPY
        };
        drop.connect_enter(over.clone());
        drop.connect_motion(over);
        let leave = self.act(|app| app.chat.hover(false));
        drop.connect_leave(move |_| leave());
        let app = Rc::downgrade(self);
        drop.connect_drop(move |_, value, _, _| {
            let Some(app) = app.upgrade() else { return false };
            app.chat.hover(false);
            // Locked meanwhile: the same number may be another person's by now.
            let Some((_, aim)) = aimed.take().filter(|(turn, _)| *turn == app.turns.get()) else {
                return false;
            };
            if let Ok(files) = value.get::<gdk::FileList>() {
                app.take_files(&files.files(), aim, app.chat.edits.get());
            } else if let Ok(picture) = value.get::<gdk::Texture>() {
                app.take_picture(picture, aim, app.chat.edits.get());
            }
            true
        });
        self.chat.ground.add_controller(drop);

        // The keys, the menu of the field and the action all end here.
        if let Some(text) = self.chat.entry.delegate().and_downcast::<gtk::Text>() {
            let app = Rc::downgrade(self);
            text.connect_paste_clipboard(move |text| {
                if app.upgrade().is_some_and(|app| app.paste()) {
                    text.stop_signal_emission_by_name("paste-clipboard");
                }
            });
        }
    }

    fn aim(&self) -> Aim {
        (self.current.get(), self.quoted.get(), self.chat.visit.get())
    }

    /// Takes a copied file or picture. `false`: there are only words, and the field takes them itself.
    fn paste(self: &Rc<Self>) -> bool {
        let clipboard = self.window.clipboard();
        let there = clipboard.formats().union_deserialize_types();
        let has = |kind: glib::Type| there.contains_type(kind);
        let (app, turn) = (self.clone(), self.turns.get());
        let (aim, typed) = (self.aim(), self.chat.edits.get());
        if has(gdk::FileList::static_type()) {
            let kind = gdk::FileList::static_type();
            let done = move |got: Result<glib::Value, glib::Error>| {
                if app.turns.get() != turn {
                    return;
                }
                let files = got.ok().and_then(|value| value.get::<gdk::FileList>().ok());
                let files = files.map(|files| files.files()).unwrap_or_default();
                if files.iter().any(|file| file.path().is_some()) {
                    app.take_files(&files, aim, typed);
                } else {
                    app.paste_words(aim);
                }
            };
            clipboard.read_value_async(kind, glib::Priority::DEFAULT, gio::Cancellable::NONE, done);
            return true;
        }
        // A table or a page gives a picture of itself too, but it is copied for its words.
        if has(gdk::Texture::static_type()) && !has(glib::Type::STRING) {
            clipboard.read_texture_async(gio::Cancellable::NONE, move |got| match got {
                _ if app.turns.get() != turn => {}
                Ok(Some(picture)) => app.take_picture(picture, aim, typed),
                _ => app.toast(tr("There is nothing suitable in the clipboard")),
            });
            return true;
        }
        false
    }

    /// An address that is not of a file on this computer is an ordinary text.
    fn paste_words(self: &Rc<Self>, aim: Aim) {
        let (app, turn) = (self.clone(), self.turns.get());
        self.window.clipboard().read_text_async(gio::Cancellable::NONE, move |got| {
            if app.turns.get() != turn || app.chat.visit.get() != aim.2 {
                return;
            }
            let Some(words) = got.ok().flatten() else { return };
            let entry = &app.chat.entry;
            entry.delete_selection();
            let mut at = entry.position();
            entry.insert_text(&words, &mut at);
            entry.set_position(at);
        });
    }

    fn take_picture(self: &Rc<Self>, picture: gdk::Texture, aim: Aim, typed: u32) {
        if let (Some(id), to, visit) = aim
            && visit == self.chat.visit.get()
        {
            self.look_over(move || Ok(picture.save_to_png_bytes().to_vec()), id, to, typed);
        }
    }

    /// Photos are opened one after another, the rest waits by the field. `typed`: how often it had been changed by then.
    fn take_files(self: &Rc<Self>, files: &[gio::File], aim: Aim, typed: u32) {
        let paths: Vec<_> = files.iter().filter_map(FileExt::path).collect();
        if paths.len() < files.len() {
            self.toast(tr("Only a place on this computer will do: copy the file here first"));
        }
        // The disk may be slow or far away.
        let work = move || {
            let sorted = paths.into_iter().map(|path| (photo(&path), path));
            sorted.partition::<Vec<_>, _>(|(photo, _)| *photo)
        };
        self.background(work, move |app, (photos, others)| {
            let (Some(id), to, visit) = aim else { return };
            // The chat it was dropped on is not open any more, or open anew.
            if !app.looks_at(id) || visit != app.chat.visit.get() {
                return;
            }
            if !others.is_empty() {
                app.hold_since(others.into_iter().map(|(_, path)| path).collect(), typed);
            }
            for (_, path) in photos {
                app.look_over(move || read_most(&path, MAX_PICTURE), id, to, typed);
            }
        });
    }

    /// Puts files by the field, where they can be thrown away or sent.
    pub(crate) fn hold(self: &Rc<Self>, paths: Vec<PathBuf>) {
        self.hold_since(paths, self.chat.edits.get());
    }

    fn hold_since(self: &Rc<Self>, paths: Vec<PathBuf>, typed: u32) {
        if self.recorder.borrow().is_some() || self.sending.get() {
            return self.toast(tr("Send or discard your recording first"));
        }
        let known =
            |path: &PathBuf| self.chat.held.borrow().iter().any(|held| *held.path == **path);
        let fresh: Vec<_> = paths.into_iter().filter(|path| !known(path)).collect();
        // All of them wait already.
        if fresh.is_empty() {
            return;
        }
        self.hold_by(fresh, typed);
    }

    /// `typed`: how often the field had been changed when the files were meant to go there.
    fn hold_by(self: &Rc<Self>, fresh: Vec<PathBuf>, typed: u32) {
        let visit = self.chat.visit.get();
        // The disk may be slow or far away.
        let work = move || {
            let (mut sized, mut left) = (Vec::new(), Vec::new());
            for path in fresh {
                match std::fs::metadata(&path) {
                    Ok(what) if what.is_file() => {
                        sized.push(Held { path: path.into(), size: what.len() });
                    }
                    _ => left.extend(path.file_name().map(|n| file_name(&n.to_string_lossy()))),
                }
            }
            (sized, left)
        };
        self.background(work, move |app, (sized, left)| {
            if app.chat.visit.get() != visit {
                return;
            }
            let (moved, place) = (app.chat.edits.get() != typed, app.elsewhere());
            let shown = app.show_held(sized);
            if shown && !left.is_empty() {
                // Nobody would miss them among the others.
                app.toast(&format!("{}: {}", left.join(", "), tr("This cannot be sent as a file")));
            }
            // Somebody is in the middle of a word or has gone elsewhere: a space or Enter meant for that must not send the files.
            if shown && moved {
                match place {
                    None => _ = app.chat.cancel.grab_focus(),
                    place => gtk::prelude::GtkWindowExt::set_focus(&app.window, place.as_ref()),
                }
            }
        });
    }

    /// `false`: they were refused, and something else may stand by the field.
    fn show_held(self: &Rc<Self>, sized: Vec<Held>) -> bool {
        if sized.is_empty() {
            self.toast(tr("This cannot be sent as a file"));
            return false;
        }
        // A recording may have begun meanwhile.
        if self.recorder.borrow().is_some() || self.sending.get() {
            self.toast(tr("Send or discard your recording first"));
            return false;
        }
        self.quiet_held();
        let known = |new: &Held| self.chat.held.borrow().iter().any(|held| held.path == new.path);
        let sized: Vec<_> = sized.into_iter().filter(|new| !known(new)).collect();
        if !sized.is_empty() {
            self.chat.let_press_go();
        }
        self.chat.held.borrow_mut().extend(sized);
        let (words, about, alone) = {
            let held = self.chat.held.borrow();
            let size = weight(held.iter().map(|held| held.size).sum());
            match held.as_slice() {
                [one] => {
                    let name = one.path.file_name().unwrap_or_default().to_string_lossy();
                    // As the other side will see it.
                    (file_name(&name), size, Some(one.path.clone()))
                }
                many => {
                    let count = many.len().to_string();
                    (fill(tr("Files: {count}"), &[("count", &count)]), size, None)
                }
            }
        };
        self.chat.show_held(&words, &about);
        self.chat.show_taking(Taking::File { sounds: false });
        let Some(path) = alone else { return true };
        // A sound is shown like any other one here: it can be heard before it goes.
        let same = path.clone();
        self.background(
            move || sound(&path),
            move |app, sound| {
                let held = app.chat.held.borrow();
                let still = matches!(held.as_slice(), [one] if Arc::ptr_eq(&one.path, &same));
                drop(held);
                if let Some(sound) = sound.filter(|_| still) {
                    app.show_sound(sound);
                }
            },
        );
        true
    }

    /// Throws away what waits by the field. `true`: it was already told to go.
    pub(crate) fn let_go(&self) -> bool {
        self.quiet_held();
        if !self.chat.held.take().is_empty() {
            self.chat.show_taking(Taking::No);
        }
        self.chat.asking.take().is_some()
    }

    /// A heavy file goes only if the person says so.
    pub(crate) fn send_held(self: &Rc<Self>) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        // The second press of a double one: the first one may have opened the question by now.
        if self.chat.asking.borrow().is_some() || self.top_dialog().is_some() {
            return;
        }
        let mine = Rc::new(());
        self.chat.asking.replace(Some(mine.clone()));
        // What comes to them after this press waits for another one.
        let asked: Vec<_> = self.chat.held.borrow().iter().map(|held| held.path.clone()).collect();
        // The answer chosen after it is for the next letter.
        let (paths, to) = (asked.clone(), self.quoted.get());
        // They may have grown while they waited. The disk may be slow or far away.
        let work = move || {
            let size = |path: &Arc<Path>| std::fs::metadata(path).map(|what| what.len());
            // One that cannot be looked at now must not go without the question.
            let sizes: Result<Vec<_>, _> = paths.iter().map(size).collect();
            // No question about what would be refused anyway.
            sizes.iter().flatten().try_for_each(|size| client.fits(id, *size))?;
            Ok((client.advised(id)?, sizes.ok().and_then(|sizes| sizes.into_iter().max())))
        };
        self.background(work, move |app, looked: Result<(u32, Option<u64>), ClientError>| {
            // Thrown away while they were looked at: nothing is left to ask about. Whoever did it has told of it.
            if !app.chat.asking.borrow().as_ref().is_some_and(|now| Rc::ptr_eq(now, &mine)) {
                return;
            }
            app.chat.asking.take();
            let Some((advised, most)) = app.check(looked) else { return };
            let Some(most) = most else {
                return app.toast(tr("This cannot be sent as a file"));
            };
            if most <= u64::from(advised) {
                return app.send_files(id, to, &asked, Some(advised.into()));
            }
            app.sure_big(most, advised, move |app| app.send_files(id, to, &asked, None));
        });
    }

    /// Asks about something heavier than we advise in this chat.
    pub(crate) fn sure_big(
        self: &Rc<Self>,
        size: u64,
        advised: u32,
        send: impl Fn(&Rc<Self>) + 'static,
    ) {
        let text = tr(
            "It has {size}, and in this chat we advise up to {advised}. It moves while both of you are \
             online and goes on from the same place after a break.",
        );
        let (size, advised) = (weight(size), weight(advised.into()));
        let text = fill(text, &[("size", &size), ("advised", &advised)]);
        self.sure(tr("A big file"), &text, tr("Send anyway"), move |app, _| send(app));
    }

    /// Sends those of the waiting files that were there when it was `asked`. One that has become larger than `most` meanwhile
    /// waits with the rest for another press, which will ask.
    pub(crate) fn send_files(
        self: &Rc<Self>,
        id: u32,
        to: Option<u64>,
        asked: &[Arc<Path>],
        most: Option<u64>,
    ) {
        // Another chat may have been opened under the question.
        let Some(client) = self.client().filter(|_| self.current.get() == Some(id)) else { return };
        let (held, later): (Vec<_>, Vec<_>) =
            self.chat.held.take().into_iter().partition(|held| meant(asked, held));
        if held.is_empty() {
            self.chat.held.replace(later);
            return;
        }
        let typed = self.chat.edits.get();
        // The second press of a double one would send the words that are still being written.
        self.chat.sent.set(Some(Instant::now()));
        self.quiet_held();
        if later.is_empty() {
            self.chat.show_taking(Taking::No);
        } else {
            self.show_held(later);
        }
        let work = move || {
            let mut left = held.into_iter();
            while let Some(file) = left.next() {
                let size = || std::fs::metadata(&file.path).map_or(0, |what| what.len());
                let sent = match most {
                    Some(most) if size() > most => Err(None),
                    _ => client.send_path(id, to, &file.path).map_err(Some),
                };
                if let Err(why) = sent {
                    // Those that have gone must not go again.
                    let left = std::iter::once(file).chain(left);
                    return Err((
                        why,
                        left.map(|held| held.path.to_path_buf()).collect::<Vec<_>>(),
                    ));
                }
            }
            Ok(())
        };
        self.sends(work, move |app, done| {
            let (why, left) = match done {
                Ok(()) => return app.answered(Ok(()), id, to),
                Err(left) => left,
            };
            let here = app.current.get() == Some(id) && app.chat.may_write();
            match why {
                Some(why) => app.answered(Err(why), id, to),
                // The letter it answers stays chosen. In another chat there is nowhere to wait.
                None => app.toast(tr("The file has grown meanwhile and was not sent")),
            }
            if here {
                app.hold_by(left, typed);
            }
        });
    }

    /// The sound of a file that waits is heard no more.
    fn quiet_held(&self) {
        if self.chat.sound.take().is_some() {
            self.forget_own();
        }
    }
}

/// The same file chosen anew is another one.
fn meant(asked: &[Arc<Path>], held: &Held) -> bool {
    asked.iter().any(|path| Arc::ptr_eq(path, &held.path))
}

/// Reads a sound of any usual kind as a voice, to show it and to let it be heard. `None`: it is not one we can read.
fn sound(path: &Path) -> Option<Arc<Zeroizing<Vec<i16>>>> {
    let mut hint = Hint::new();
    path.extension().and_then(|e| e.to_str()).iter().for_each(|e| {
        hint.with_extension(e);
    });
    let file = Box::new(File::open(path).ok()?);
    let source = MediaSourceStream::new(file, MediaSourceStreamOptions::default());
    let (reading, about) = (FormatOptions::default(), MetadataOptions::default());
    let mut format = symphonia::default::get_probe().probe(&hint, source, reading, about).ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let (id, known) = (track.id, track.codec_params.as_ref()?.audio()?);
    let options = AudioDecoderOptions::default();
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(known, &options).ok()?;
    let most = LONGEST_SECS * VOICE_RATE as usize;
    let mut out = Zeroizing::new(Vec::new());
    let (mut piece, mut place) = (Vec::<f32>::new(), 0.0);
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != id {
            continue;
        }
        let heard = match decoder.decode(&packet) {
            Ok(heard) => heard,
            // One bad piece does not spoil the rest.
            Err(Error::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let (rate, count) = (heard.spec().rate(), heard.spec().channels().count());
        if rate == 0 || count == 0 {
            return None;
        }
        piece.resize(heard.samples_interleaved(), 0.0);
        heard.copy_to_slice_interleaved(&mut piece);
        // The nearest moment is enough to hear what it is.
        let step = f64::from(rate) / f64::from(VOICE_RATE);
        let frames = piece.len() / count;
        while place < frames as f64 {
            let from = place as usize * count;
            let all = piece.get(from..from + count)?;
            let middle = all.iter().sum::<f32>() / count as f32;
            out.push((middle.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16);
            place += step;
        }
        place -= frames as f64;
        if out.len() > most {
            return None;
        }
    }
    (!out.is_empty()).then(|| Arc::new(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_is_read_from_a_file() {
        // Two channels, 32 kHz: a second of a tone in one of them.
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
        wav.extend(32_000u32.to_le_bytes());
        wav.extend(128_000u32.to_le_bytes());
        wav.extend(b"\x04\0\x10\0data");
        wav.extend(128_000u32.to_le_bytes());
        for i in 0..32_000 {
            let tone = (f64::from(i) * 0.05).sin() * 20_000.0;
            wav.extend((tone as i16).to_le_bytes());
            wav.extend([0, 0]);
        }
        let size = u32::try_from(wav.len() - 8).unwrap();
        wav[4..8].copy_from_slice(&size.to_le_bytes());
        let path = std::env::temp_dir().join(format!("msgr-sound-{}.wav", std::process::id()));
        std::fs::write(&path, &wav).unwrap();
        let heard = sound(&path).unwrap();
        assert_eq!(heard.len(), VOICE_RATE as usize);
        assert!((9_500..=10_000).contains(heard.iter().max().unwrap()));
        std::fs::write(&path, b"not a sound at all").unwrap();
        assert!(sound(&path).is_none());
        std::fs::remove_file(path).unwrap();
    }
}
