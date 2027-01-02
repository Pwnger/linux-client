//! Voice: listening to it in a letter, recording our own, hearing it and cutting it before it goes.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;
use msgr_core::client::ClientError;
use msgr_core::media::{VOICE_RATE, decode_voice, encode_voice};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::App;
use crate::audio::{Player, Recorder};
use crate::chat::{Taking, just};
use crate::tr::{fill, tr};
use crate::wave::{Wave, bars};

/// Our recording that has not gone yet stands among the voices under a number that no file has.
const OWN: u64 = u64::MAX;
/// The shortest part that a cut leaves, the same as on the phone.
const LEAST_MS: u32 = 500;
/// How often the microphone is looked at.
const TICK: Duration = Duration::from_millis(50);

/// What shows a voice on the screen.
pub struct Voice {
    pub button: gtk::Button,
    pub wave: Wave,
    pub time: gtk::Label,
    pub ms: u32,
}

impl Voice {
    /// The place in seconds, or the whole length while it has not begun.
    fn show_at(&self, at: f64, playing: bool) {
        self.wave.set_at(at);
        let (from, till) = self.wave.part();
        let part = if playing || at > from { at - from } else { till - from };
        self.time.set_label(&seconds((part.max(0.0) * f64::from(self.ms)) as u32));
    }
}

pub fn seconds(ms: u32) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

/// The button says what a press will do.
fn show_playing(button: &gtk::Button, on: bool) {
    let (icon, label) = if on {
        ("media-playback-pause-symbolic", tr("Pause"))
    } else {
        ("media-playback-start-symbolic", tr("Play"))
    };
    button.set_icon_name(icon);
    button.set_tooltip_text(Some(label));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
}

impl App {
    /// A voice in a letter: a button, the picture of the sound and the time.
    /// `beside` — a ring stands before it.
    pub(crate) fn voice(
        self: &Rc<Self>,
        seq: u64,
        blob: u64,
        ms: u32,
        beside: bool,
    ) -> gtk::Widget {
        let button = gtk::Button::builder().name(format!("play-{blob}"));
        let button = button.css_classes(["circular"]).valign(gtk::Align::Center).build();
        let app = self.clone();
        button.connect_clicked(move |_| app.play(seq, blob, None));
        let wave = Wave::new(tr("Voice"));
        wave.area.set_widget_name(&format!("wave-{blob}"));
        if beside {
            // Both together are as wide as the voice alone: a narrow window has no more room.
            wave.area.set_content_width(90);
        }
        let app = Rc::downgrade(self);
        wave.connect_sought(move |at| {
            if let Some(app) = app.upgrade() {
                app.play(seq, blob, Some(at));
            }
        });
        let time = gtk::Label::builder().css_classes(["caption", "numeric"]).width_chars(4).build();
        let row = gtk::Box::builder().spacing(8).build();
        [button.upcast_ref::<gtk::Widget>(), wave.area.upcast_ref(), time.upcast_ref()]
            .iter()
            .for_each(|part| row.append(*part));
        let at = self.voices.borrow().get(&blob).map_or(0.0, |v| v.wave.at());
        let playing = self.player.borrow().as_ref().is_some_and(|(b, _)| *b == blob);
        show_playing(&button, playing);
        let voice = Voice { button, wave, time, ms };
        voice.show_at(at, playing);
        // Drawn anew, the bars are there at once.
        let known = self.waves.borrow().get(&blob).cloned();
        match known {
            Some(bars) => voice.wave.set_bars(bars.unwrap_or_default(), false),
            None => self.load_wave(blob),
        }
        // The page of everything sent lies over the chat, and a letter drawn anew under it must not take the sound from it.
        let over = |old: &Voice| old.button.ancestor(adw::Dialog::static_type()).is_some();
        let over = self.voices.borrow().get(&blob).is_some_and(over);
        if over && self.listed.borrow().contains(&blob) {
            return row.upcast();
        }
        self.voices.borrow_mut().insert(blob, voice);
        if playing {
            self.follow(blob);
        }
        row.upcast()
    }

    /// Only the picture is kept: the sound of a long chat would take tens of megabytes.
    fn load_wave(self: &Rc<Self>, blob: u64) {
        let (client, stay) = (self.weak(), self.chat.stay());
        self.waves.borrow_mut().insert(blob, None);
        let here = stay.clone();
        let work = move || {
            // For a chat that has been left nothing is read any more.
            here.upgrade()?;
            Some(bars(&decode_voice(&client.upgrade()?.media(blob).ok()??).ok()?))
        };
        self.background(work, move |app, bars| {
            let Some((bars, _)) = bars.zip(stay.upgrade()) else { return };
            // The letter may be gone, and its picture with it.
            let Some(place) =
                app.waves.borrow_mut().get_mut(&blob).map(|p| p.replace(bars.clone()))
            else {
                return;
            };
            drop(place);
            if let Some(voice) = app.voices.borrow().get(&blob) {
                voice.wave.set_bars(bars, true);
            }
        });
    }

    /// Plays a voice from where it was left; a second press leaves it there. `to` — another place was pointed at.
    pub(crate) fn play(self: &Rc<Self>, seq: u64, blob: u64, to: Option<f64>) {
        // A voice to be heard once is being opened: it would be lost.
        if self.wanted.borrow().is_some() {
            return;
        }
        if let Some(to) = to {
            self.go_to(blob, to);
            // It sounds from there already, or is about to. At the very end there is nothing to hear.
            if self.player.borrow().as_ref().is_some_and(|(b, _)| *b == blob)
                || self.opening.get() == Some(blob)
                || to >= 1.0
            {
                return;
            }
        } else if self.stop_sound() == Some(blob) {
            return;
        }
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        self.stop_sound();
        self.opening.set(Some(blob));
        let turn = self.hushed.get();
        let work =
            move || client.media(blob).and_then(|v| decode_voice(&v.ok_or(ClientError::NotFound)?));
        self.background(work, move |app, voice| {
            if app.hushed.get() != turn {
                return;
            }
            app.opening.set(None);
            // A recording may have started while decoding: the speaker would get into it.
            if !app.records()
                && app.here((id, seq))
                && let Some(samples) = app.check(voice)
            {
                app.begin_sound(Some((id, seq)), blob, samples);
            }
        });
    }

    fn begin_sound(
        self: &Rc<Self>,
        letter: Option<(u32, u64)>,
        blob: u64,
        samples: Zeroizing<Vec<i16>>,
    ) {
        match Player::start() {
            Ok(player) => self.sound(letter, blob, player, samples),
            Err(_) => self.toast(tr("Sound is unavailable")),
        }
    }

    /// Moves the place in a voice, and the sound with it if it is the one that sounds.
    fn go_to(&self, blob: u64, to: f64) {
        let voices = self.voices.borrow();
        let Some(voice) = voices.get(&blob) else { return };
        let player = self.player.borrow();
        let player = player.as_ref().filter(|(b, _)| *b == blob);
        voice.show_at(to, player.is_some());
        if let Some((_, player)) = player {
            let (from, till) = voice.wave.part();
            player.go_to((to - from) / (till - from));
        }
    }

    /// Cuts off the sound if there is one, and says which.
    pub(crate) fn stop_sound(&self) -> Option<u64> {
        self.hushed.set(self.hushed.get().wrapping_add(1));
        self.opening.set(None);
        self.heard.set(None);
        let (blob, _) = self.player.take()?;
        if let Some(voice) = self.voices.borrow().get(&blob) {
            show_playing(&voice.button, false);
        }
        Some(blob)
    }

    /// Whether the microphone is listening.
    pub(crate) fn records(&self) -> bool {
        self.recorder.borrow().as_ref().is_some_and(Recorder::live)
    }

    /// Whether this letter of this chat may still be shown and heard.
    pub(crate) fn here(&self, (chat, seq): (u32, u64)) -> bool {
        // A failed reading says nothing about the letter, and one opened once is nowhere else.
        let gone = |r| matches!(r, Ok(false) | Err(ClientError::NotFound));
        self.client().is_some_and(|client| !gone(client.is_here(chat, seq)))
    }

    /// `letter` — the one it belongs to: with it the sound ends.
    pub(crate) fn sound(
        self: &Rc<Self>,
        letter: Option<(u32, u64)>,
        blob: u64,
        (player, mut finished): (Player, mpsc::Receiver<()>),
        samples: Zeroizing<Vec<i16>>,
    ) {
        // Another recording may have started playing while this one was being decoded.
        self.stop_sound();
        let turn = self.hushed.get();
        let begin = self.voices.borrow().get(&blob).map(|voice| {
            show_playing(&voice.button, true);
            let ((from, till), at) = (voice.wave.part(), voice.wave.at());
            let at = if at < till { at } else { from };
            voice.show_at(at, true);
            (at - from) / (till - from)
        });
        player.say(samples, begin.unwrap_or(0.0));
        self.player.replace(Some((blob, player)));
        self.heard.set(letter);
        if begin.is_some() {
            self.follow(blob);
        }
        let app = self.clone();
        glib::spawn_future_local(async move {
            let (pause, mut last) = (Duration::from_secs(5), None);
            // An output that has died without a word must not look like a sound that goes on.
            while glib::future_with_timeout(pause, finished.recv()).await.is_err() {
                let now = app.player.borrow().as_ref().map(|(_, player)| player.heard());
                if app.hushed.get() != turn || last == now {
                    break;
                }
                last = now;
            }
            // Stopped earlier: something else may be playing by now.
            if app.hushed.get() == turn {
                app.stop_sound();
                // The next time it is heard from the beginning.
                if let Some(voice) = app.voices.borrow().get(&blob) {
                    voice.show_at(voice.wave.part().0, false);
                }
            }
        });
    }

    /// The picture goes along with the sound, frame by frame.
    fn follow(self: &Rc<Self>, blob: u64) {
        let Some(area) = self.voices.borrow().get(&blob).map(|v| v.wave.area.clone()) else {
            return;
        };
        let app = Rc::downgrade(self);
        area.add_tick_callback(move |area, _| {
            let Some(app) = app.upgrade() else { return glib::ControlFlow::Break };
            let (voices, player) = (app.voices.borrow(), app.player.borrow());
            let voice = voices.get(&blob).filter(|v| v.wave.area == *area);
            let player = player.as_ref().filter(|(b, _)| *b == blob);
            let (Some(voice), Some((_, player))) = (voice, player) else {
                return glib::ControlFlow::Break;
            };
            let (from, till) = voice.wave.part();
            voice.show_at(from + player.heard() * (till - from), true);
            glib::ControlFlow::Continue
        });
    }

    // --- our own ---

    /// The button by the field: it starts a recording, and the next press ends it.
    pub(crate) fn toggle_recording(self: &Rc<Self>) {
        let stopped = self.recorder.borrow_mut().as_mut().map(|r| {
            r.stop();
            r.short()
        });
        match stopped {
            None => self.start_recording(),
            Some(true) => {
                self.stop_recording();
                self.toast(tr("The recording is too short"));
            }
            Some(false) => self.show_recorded(None),
        }
    }

    fn start_recording(self: &Rc<Self>) {
        // A voice to be heard once is being opened: it would be lost. So would the previous recording, if it
        // does not go.
        if self.wanted.borrow().is_some() || self.sending.get() {
            return;
        }
        // The button to send was here a moment ago: the second press of a double one must not open the microphone.
        if just(&self.chat.sent) || just(&self.chat.wrote) {
            return;
        }
        self.stop_sound();
        self.hush();
        let Ok(recorder) = Recorder::start() else {
            return self.toast(tr("The microphone is unavailable"));
        };
        self.recorder.replace(Some(recorder));
        self.chat.wave.reset();
        self.chat.show_taking(Taking::Live);
        let act = self.act(Self::show_live);
        let tick = glib::timeout_add_local(TICK, move || {
            act();
            glib::ControlFlow::Continue
        });
        self.ticking.replace(Some(tick));
        // The microphone may be gone by now, and that stops the clock.
        self.show_live();
    }

    /// The next moment of the recording.
    fn show_live(self: &Rc<Self>) {
        let look = |r: &mut Recorder| {
            let full = r.full();
            if full {
                r.stop();
            }
            (r.ms(), r.level(), full, r.failed(), r.live(), r.short())
        };
        let Some((ms, level, full, failed, live, short)) =
            self.recorder.borrow_mut().as_mut().map(look)
        else {
            return;
        };
        if live {
            self.chat.wave.hear(level);
            return self.chat.show_time(ms, true);
        }
        if short {
            // The microphone has stopped before there was anything to send.
            self.stop_recording();
            return self.toast(tr("The microphone is unavailable"));
        }
        self.show_recorded(None);
        if full {
            self.toast(tr("The recording was cut to 5 minutes"));
        } else if failed {
            self.toast(tr("The microphone has stopped. What was recorded can still be sent"));
        }
    }

    fn no_ticking(&self) {
        if let Some(tick) = self.ticking.take() {
            tick.remove();
        }
    }

    /// The recording is over: it can be heard, cut, sent or thrown away. `part` was chosen before, if it has come back.
    fn show_recorded(self: &Rc<Self>, part: Option<(f64, f64)>) {
        self.no_ticking();
        let recorder = self.recorder.borrow();
        let Some(recorder) = recorder.as_ref() else { return };
        let (ms, bars) = (recorder.ms(), recorder.look(bars));
        let chat = &self.chat;
        chat.show_taking(Taking::Held);
        let share = part.map_or(1.0, |(from, till)| till - from);
        chat.show_time((share * f64::from(ms)) as u32, false);
        chat.wave.reset();
        chat.wave.set_bars(bars, true);
        chat.wave.let_cut(f64::from(LEAST_MS) / f64::from(ms.max(1)), part);
        self.show_own(ms);
    }

    fn show_own(&self, ms: u32) {
        let chat = &self.chat;
        show_playing(&chat.listen, false);
        let voice = Voice {
            button: chat.listen.clone(),
            wave: chat.wave.clone(),
            time: chat.recording.clone(),
            ms,
        };
        voice.show_at(voice.wave.part().0, false);
        self.voices.borrow_mut().insert(OWN, voice);
    }

    /// The sound of the file that waits by the field. It is only heard: the file goes as it is.
    pub(crate) fn show_sound(&self, sound: Arc<Zeroizing<Vec<i16>>>) {
        let ms = sound.len() as u64 * 1000 / u64::from(VOICE_RATE);
        self.chat.show_taking(Taking::File { sounds: true });
        self.chat.wave.reset();
        self.chat.wave.set_bars(bars(&sound), true);
        self.chat.sound.replace(Some(sound));
        self.show_own(u32::try_from(ms).unwrap_or(u32::MAX));
        // Not what was said of the last recording.
        let time = self.chat.recording.label();
        self.chat.recorded.update_property(&[gtk::accessible::Property::Label(&time)]);
    }

    /// What stood by the field is not to be heard any longer.
    pub(crate) fn forget_own(&self) {
        if self.player.borrow().as_ref().is_some_and(|(b, _)| *b == OWN) {
            self.stop_sound();
        }
        self.voices.borrow_mut().remove(&OWN);
        self.chat.wave.reset();
    }

    pub(crate) fn connect_voice(self: &Rc<Self>) {
        let hear = self.act(|app| {
            // A voice to be heard once is being opened: it would be lost.
            if app.wanted.borrow().is_some() {
                return;
            }
            if app.stop_sound() != Some(OWN) {
                app.hear_own();
            }
        });
        self.chat.listen.connect_clicked(move |_| hear());
        let app = Rc::downgrade(self);
        self.chat.wave.connect_sought(move |to| {
            let Some(app) = app.upgrade() else { return };
            app.go_to(OWN, to);
            let silent = app.player.borrow().as_ref().is_none_or(|(b, _)| *b != OWN);
            if silent && to < app.chat.wave.part().1 {
                app.hear_own();
            }
        });
        // Another part sounds from its own beginning.
        let cut = self.act(|app| {
            if app.player.borrow().as_ref().is_some_and(|(b, _)| *b == OWN) {
                app.stop_sound();
            }
            if let Some(voice) = app.voices.borrow().get(&OWN) {
                let (from, till) = voice.wave.part();
                voice.wave.set_at(from);
                app.chat.show_time(((till - from) * f64::from(voice.ms)) as u32, false);
            }
        });
        self.chat.wave.connect_cutting(cut);
    }

    fn hear_own(self: &Rc<Self>) {
        if self.wanted.borrow().is_some() {
            return;
        }
        let part = self.chat.wave.part();
        let sound = self.recorder.borrow().as_ref().map(|r| r.look(|all| cut(all, part)));
        let sound = sound.or_else(|| self.chat.sound.borrow().as_ref().map(|all| (**all).clone()));
        if let Some(sound) = sound {
            self.begin_sound(None, OWN, sound);
        }
    }

    pub(crate) fn send_recording(self: &Rc<Self>) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        // It may still be listening: then all of it goes.
        let (part, once) = (self.chat.wave.part(), self.chat.once.is_active());
        let once = once && self.channel().is_none();
        let Some(mut recorder) = self.stop_recording() else { return };
        if recorder.short() {
            return self.toast(tr("The recording is too short"));
        }
        recorder.stop();
        let (to, samples) = (self.quoted.get(), recorder.samples.clone());
        let work = move || {
            let samples = cut(&samples.lock().map_err(|_| ClientError::Internal)?, part);
            let (voice, kind) = encode_voice(&samples)?;
            client.answer_media(id, to, voice, kind, once)
        };
        self.sending.set(true);
        self.sends(work, move |app, result| {
            app.sending.set(false);
            let failed = result.is_err();
            app.answered(result, id, to);
            // It has not gone: the person decides whether to try again.
            if failed
                && app.current.get() == Some(id)
                && app.recorder.borrow().is_none()
                && app.chat.may_write()
            {
                app.recorder.replace(Some(recorder));
                app.chat.let_press_go();
                app.show_recorded(Some(part));
                app.chat.once.set_active(once);
            }
        });
    }

    pub(crate) fn discard_recording(&self) {
        if self.stop_recording().is_some() {
            self.toast(tr("Recording discarded"));
        }
    }

    /// Stops the recording if there is one, and takes it off the screen.
    pub(crate) fn stop_recording(&self) -> Option<Recorder> {
        let recorder = self.recorder.take()?;
        self.no_ticking();
        self.forget_own();
        self.chat.show_taking(Taking::No);
        Some(recorder)
    }

    /// Voices of letters that are not on the screen any more. Our own recording belongs to none.
    pub(crate) fn trim_voices(&self, here: impl Fn(&u64) -> bool) {
        self.voices.borrow_mut().retain(|blob, _| *blob == OWN || here(blob));
        self.waves.borrow_mut().retain(|blob, _| here(blob));
    }
}

/// The chosen part of a recording.
fn cut(all: &[i16], (from, till): (f64, f64)) -> Zeroizing<Vec<i16>> {
    let at = |part: f64| ((all.len() as f64 * part).round() as usize).min(all.len());
    Zeroizing::new(all.get(at(from)..at(till)).unwrap_or(all).to_vec())
}

impl super::chat::Chat {
    /// How long the recording is. What it is, is told to those who do not see the red dot.
    fn show_time(&self, ms: u32, live: bool) {
        self.recording.set_label(&seconds(ms));
        let words = if live { tr("Recording {time}") } else { tr("Recorded, not sent: {time}") };
        let words = fill(words, &[("time", &seconds(ms))]);
        self.recorded.update_property(&[gtk::accessible::Property::Label(&words)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_chosen_part_goes() {
        let all: Vec<i16> = (0..1000).collect();
        assert_eq!(cut(&all, (0.0, 1.0)).as_slice(), all);
        assert_eq!(cut(&all, (0.25, 0.5)).as_slice(), (250..500).collect::<Vec<i16>>());
        assert_eq!((seconds(0), seconds(65_999)), ("0:00".into(), "1:05".into()));
    }
}
