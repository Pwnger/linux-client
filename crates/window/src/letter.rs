//! What a mouse, a finger and the menu key do with a letter. The letter itself shows only the smile.

use std::iter::successors;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use msgr_core::model::{Body, Kind, Message};
use zeroize::Zeroizing;

use crate::App;
use crate::chat::gist;
use crate::contacts::point;
use crate::files::saved_name;
use crate::menu::offer;
use crate::tongues::may_translate;
use crate::tr::tr;

/// Once pulled this far, letting go means a reply.
const PULL: f64 = 48.0;
/// From here on it is a pull: no longer a press, and not yet a scroll.
const START: f64 = 12.0;
type Run = Box<dyn Fn(&Rc<App>, &Message)>;

const LEFT: &str = "pulled-left";
const RIGHT: &str = "pulled-right";

impl App {
    /// One set of gestures for the whole chat: there may be thousands of letters in it.
    pub(crate) fn connect_letters(self: &Rc<Self>) {
        let list = &self.chat.list;
        // Before the words get the press: they would select a word at the second one and show a menu of their own.
        let click = gtk::GestureClick::builder().button(0).build();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = Rc::downgrade(self);
        click.connect_pressed(move |click, times, x, y| {
            let Some(app) = app.upgrade() else { return };
            let Some((letter, under)) = app.letter_at(x, y) else { return };
            if click.current_event().is_some_and(|e| e.triggers_context_menu()) {
                click.set_state(gtk::EventSequenceState::Claimed);
                app.letter_menu(&letter, Some((x, y)), false);
            // Where nobody can be replied to, a double click selects a word.
            } else if times == 2
                && click.current_button() == 1
                && !on_button(&under)
                && app.may_reply()
            {
                click.set_state(gtk::EventSequenceState::Claimed);
                app.doubles.set(app.doubles.get().wrapping_add(1));
                app.answer(&letter);
            }
        });
        list.add_controller(click);

        let hold = gtk::GestureLongPress::builder().touch_only(true).build();
        hold.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = Rc::downgrade(self);
        hold.connect_pressed(move |hold, x, y| {
            let Some(app) = app.upgrade() else { return };
            if let Some((letter, _)) = app.letter_at(x, y) {
                hold.set_state(gtk::EventSequenceState::Claimed);
                app.letter_menu(&letter, Some((x, y)), true);
            }
        });
        list.add_controller(hold);
        self.connect_pull();

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, held| {
            let menu = key == gdk::Key::Menu
                || key == gdk::Key::F10 && held.contains(gdk::ModifierType::SHIFT_MASK);
            let Some(app) = app.upgrade().filter(|_| menu) else {
                return glib::Propagation::Proceed;
            };
            let focus = gtk::prelude::GtkWindowExt::focus(&app.window);
            let Some(letter) = focus.as_ref().and_then(letter_of) else {
                return glib::Propagation::Proceed;
            };
            app.letter_menu(&letter, None, false);
            glib::Propagation::Stop
        });
        list.add_controller(keys);
    }

    /// A letter pulled aside is answered. The mouse selects words, so it pulls by anything but them; a finger by anything.
    fn connect_pull(self: &Rc<Self>) {
        let pull = gtk::GestureDrag::new();
        pull.set_propagation_phase(gtk::PropagationPhase::Capture);
        let held = Rc::new(glib::WeakRef::<gtk::Widget>::new());
        let (app, letter) = (Rc::downgrade(self), held.clone());
        pull.connect_drag_begin(move |pull, x, y| {
            letter.set(None);
            let Some(app) = app.upgrade().filter(|app| app.may_reply()) else { return };
            let source = pull.device().map(|device| device.source());
            let finger = source == Some(gdk::InputSource::Touchscreen);
            let words = |w: &gtk::Widget| {
                w.downcast_ref::<gtk::Label>().is_some_and(gtk::Label::is_selectable)
            };
            let at = app.letter_at(x, y).filter(|(_, under)| finger || !words(under));
            letter.set(at.map(|(letter, _)| letter).as_ref());
        });
        let (app, letter) = (Rc::downgrade(self), held.clone());
        pull.connect_drag_update(move |pull, dx, dy| {
            let Some(letter) = letter.upgrade() else { return };
            // On a phone a finger that goes to the right leads back to the list, in Arabic one that goes to the left.
            let finger = pull.device().is_some_and(|d| d.source() == gdk::InputSource::Touchscreen);
            let back =
                if letter.direction() == gtk::TextDirection::Rtl { dx < 0.0 } else { dx > 0.0 };
            if back && finger && app.upgrade().is_some_and(|app| app.split.is_collapsed()) {
                return aside(&letter, 0.0);
            }
            if dx.abs() < START || dx.abs() < 2.0 * dy.abs() {
                return aside(&letter, 0.0);
            }
            pull.set_state(gtk::EventSequenceState::Claimed);
            aside(&letter, dx);
        });
        let (app, letter) = (Rc::downgrade(self), held.clone());
        pull.connect_drag_end(move |_, _, _| {
            // Cancelled or drawn anew meanwhile: nobody is there to be answered.
            let Some(letter) = letter.upgrade() else { return };
            if let Some(app) = app.upgrade().filter(|_| is_aside(&letter)) {
                app.answer(&letter);
            }
            aside(&letter, 0.0);
        });
        pull.connect_cancel(move |_, _| {
            if let Some(letter) = held.upgrade() {
                aside(&letter, 0.0);
            }
            held.set(None);
        });
        self.chat.list.add_controller(pull);
    }

    /// The letter at a point of the list, and what exactly lies there.
    fn letter_at(&self, x: f64, y: f64) -> Option<(gtk::Widget, gtk::Widget)> {
        let under = self.chat.list.pick(x, y, gtk::PickFlags::DEFAULT)?;
        Some((letter_of(&under)?, under))
    }

    fn message_of(&self, letter: &gtk::Widget) -> Option<Message> {
        let seq = letter.widget_name().strip_prefix("letter-")?.parse::<u64>().ok()?;
        self.chat.letters.borrow().iter().find(|m| m.seq == seq).cloned()
    }

    /// There is nobody to reply to in a channel, and nothing goes to those we have blocked or left.
    fn may_reply(&self) -> bool {
        self.channel().is_none() && self.chat.may_write()
    }

    pub(crate) fn answer(&self, letter: &gtk::Widget) {
        if let Some(m) = self.message_of(letter).filter(|_| self.may_reply()) {
            self.quote_letter(&m);
        }
    }

    fn quote_letter(&self, m: &Message) {
        self.quoted.set(Some(m.seq));
        self.chat.show_quote(&gist(&m.body));
        // What is typed already must not be selected: the next key would replace it.
        self.chat.entry.grab_focus_without_selecting();
    }

    /// Everything that can be done with a letter. A finger has nothing to hover with, so it finds the smile here.
    pub(crate) fn letter_menu(
        self: &Rc<Self>,
        letter: &gtk::Widget,
        at: Option<(f64, f64)>,
        finger: bool,
    ) {
        let (Some(m), chat) = (self.message_of(letter), self.current.get()) else { return };
        let (mut lines, actions) = (Vec::new(), gio::SimpleActionGroup::new());
        let mut add = |name: &str, icon: &'static str, label: &'static str, run: Run| {
            let action = gio::SimpleAction::new(name, None);
            let (app, seq) = (Rc::downgrade(self), m.seq);
            action.connect_activate(move |_, _| {
                // The menu outlives a chat that is drawn anew, but not the letter and not the chat itself.
                let Some(app) = app.upgrade().filter(|app| app.current.get() == chat) else {
                    return;
                };
                // Newer ones may have pushed it off the list, or its time may have come.
                let now = app.client().zip(chat).and_then(|(c, id)| c.letters(id, [seq]).ok());
                if let Some(m) = now.and_then(|mut all| all.pop()) {
                    run(&app, &m);
                }
            });
            actions.add_action(&action);
            lines.push((format!("letter.{name}"), icon, label));
        };
        if self.may_reply() {
            let reply: Run = Box::new(|app, m| app.quote_letter(m));
            add("reply", "mail-reply-sender-symbolic", tr("Reply"), reply);
        }
        if finger && m.may_react() {
            let react: Run = Box::new(|app, m| app.ask_reaction(m));
            add("react", "face-smile-symbolic", tr("Reaction"), react);
        }
        // In a channel only its owner writes, and only the owner pins.
        if self.chat.may_write() {
            let on = !self.chat.pins.has(m.seq);
            let pin: Run = Box::new(move |app, m| app.pin_letter(m.seq, on));
            let label = if on { tr("Pin the message") } else { tr("Unpin the message") };
            add("pin", "view-pin-symbolic", label, pin);
        }
        if self.part_of(&format!("veil-{}", m.seq)).is_some() {
            let show: Run = Box::new(|app, m| app.reveal(m.seq));
            add("uncover", "view-reveal-symbolic", tr("Show the hidden text"), show);
        }
        if may_translate(&m) {
            let icon = "preferences-desktop-locale-symbolic";
            if m.translated().is_some() {
                let back: Run = Box::new(|app, m| app.show_original(m));
                add("original", icon, tr("Show the original"), back);
            } else {
                add("translate", icon, tr("Translate"), Box::new(|app, m| app.translate(m)));
            }
        }
        if let Body::List(_) = m.body {
            let copy = |app: &Rc<App>, m: &Message| {
                let Body::List(list) = &m.body else { return };
                app.window.clipboard().set_text(&Zeroizing::new(list.lines()));
            };
            add("copy", "edit-copy-symbolic", tr("Copy"), Box::new(copy));
        }
        if let Body::Text(_) = m.body {
            // Only the place is taken now: the selection does not survive a chat that is drawn anew under the menu, and the
            // words must not outlive a hidden chat.
            let chosen = self.letter_text(&format!("text-{}", m.seq));
            let chosen = chosen.and_then(|label| label.selection_bounds());
            let into =
                |m: &Message| m.translated().and(m.translation.as_ref()).map(|t| t.to.clone());
            let was = into(&m);
            let copy = move |app: &Rc<App>, m: &Message| {
                let Body::Text(text) = &m.body else { return };
                // It may have been translated under the open menu: words chosen in the original are taken from there.
                let text = match chosen {
                    Some(_) if was.is_none() => text,
                    Some(_) if was != into(m) => return,
                    _ => m.translated().unwrap_or(text),
                };
                // What is still under the sand is not given to the clipboard either.
                let seen = app.chat.uncovered.borrow().contains(&m.seq);
                let all = Zeroizing::new(if seen { text.plain() } else { text.veiled() });
                let (from, to) = chosen.unwrap_or((0, i32::MAX));
                let some = all.chars().skip(from as usize).take((to - from) as usize);
                let some = Zeroizing::new(some.collect::<String>());
                app.window.clipboard().set_text(&some);
            };
            add("copy", "edit-copy-symbolic", tr("Copy"), Box::new(copy));
        }
        // A set is saved from its own page, under its full name.
        let whole = matches!(m.body, Body::Media { ready: true, once: false, .. });
        if whole && !matches!(m.body, Body::Media { kind: Kind::Set { .. }, .. }) {
            let save: Run = Box::new(|app, m| app.ask_save(m));
            add("save", "document-save-symbolic", tr("Save to the device"), save);
        }
        let erase: Run = Box::new(|app, m| app.ask_erase(m));
        let stage = self.chat.stickers.borrow().get(&m.seq).cloned();
        if stage.is_some_and(|stage| stage.is_foggy()) {
            // What has not been seen is not kept, and there is no other way to it from the keyboard.
            let show: Run = Box::new(|app, m| {
                let stage = app.chat.stickers.borrow().get(&m.seq).cloned();
                stage.iter().for_each(|stage| _ = stage.bare());
            });
            add("show", "view-reveal-symbolic", tr("Show the sticker"), show);
        } else if matches!(m.body, Body::Media { kind: Kind::Sticker { .. }, ready: true, .. }) {
            let keep: Run = Box::new(|app, m| app.keep_sticker(m.seq));
            add("keep", "list-add-symbolic", tr("Add to my stickers"), keep);
        }
        if !m.outgoing && !self.current.get().is_some_and(|id| self.own_channel(id)) {
            add("report", "dialog-warning-symbolic", tr("Report"), Box::new(|app, _| app.report()));
        }
        add("erase", "user-trash-symbolic", tr("Delete here"), erase);
        let menu = &self.chat.menu;
        let lines: Vec<_> =
            lines.iter().map(|(action, icon, label)| (action.as_str(), *icon, *label)).collect();
        offer(menu, &lines);
        menu.insert_action_group("letter", Some(&actions));
        let (from, place): (&gtk::Widget, _) = match at {
            Some(place) => (self.chat.list.upcast_ref(), place),
            None => (letter, (f64::from(letter.width()) / 2.0, f64::from(letter.height()) / 2.0)),
        };
        point(menu, &self.chat.scroll, from, place);
    }

    pub(crate) fn ask_save(self: &Rc<Self>, m: &Message) {
        let Body::Media { kind, blob, name, .. } = &m.body else { return };
        let (blob, kind) = (*blob, *kind);
        let files = gtk::FileDialog::builder().initial_name(saved_name(kind, blob, name)).build();
        self.pick(&files, true, move |app, file| app.save_file(file, blob, kind));
    }
}

/// The widget itself and everything around it.
fn around(under: &gtk::Widget) -> impl Iterator<Item = gtk::Widget> {
    successors(Some(under.clone()), WidgetExt::parent)
}

pub(crate) fn letter_of(under: &gtk::Widget) -> Option<gtk::Widget> {
    around(under).find(|w| w.has_css_class("bubble"))
}

/// Whether it has its own use for a press: a button, or the picture of a voice.
fn on_button(under: &gtk::Widget) -> bool {
    let mut inside = around(under).take_while(|w| !w.has_css_class("bubble"));
    inside.any(|w| w.is::<gtk::Button>() || w.is::<gtk::CheckButton>() || w.has_css_class("wave"))
}

/// It gives way a little as soon as letting go would mean a reply.
fn aside(letter: &gtk::Widget, dx: f64) {
    for (class, on) in [(LEFT, dx <= -PULL), (RIGHT, dx >= PULL)] {
        if on {
            letter.add_css_class(class);
        } else {
            letter.remove_css_class(class);
        }
    }
}

fn is_aside(letter: &gtk::Widget) -> bool {
    letter.has_css_class(LEFT) || letter.has_css_class(RIGHT)
}
