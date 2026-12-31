//! What a mouse, a finger and the menu key do with a letter. The letter itself shows only the smile.

use std::iter::successors;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use msgr_core::model::{Body, Message};
use zeroize::Zeroizing;

use crate::App;
use crate::chat::gist;
use crate::files::saved_name;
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
            // There is nobody to reply to in a channel, and a double click selects a word.
            } else if times == 2
                && click.current_button() == 1
                && !on_button(&under)
                && app.channel().is_none()
            {
                click.set_state(gtk::EventSequenceState::Claimed);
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
            let Some(app) = app.upgrade().filter(|app| app.channel().is_none()) else { return };
            let source = pull.device().map(|device| device.source());
            let finger = source == Some(gdk::InputSource::Touchscreen);
            let words = |w: &gtk::Widget| {
                w.downcast_ref::<gtk::Label>().is_some_and(gtk::Label::is_selectable)
            };
            let at = app.letter_at(x, y).filter(|(_, under)| finger || !words(under));
            letter.set(at.map(|(letter, _)| letter).as_ref());
        });
        let letter = held.clone();
        pull.connect_drag_update(move |pull, dx, dy| {
            let Some(letter) = letter.upgrade() else { return };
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

    fn answer(&self, letter: &gtk::Widget) {
        // There is nobody to reply to in a channel.
        if let Some(m) = self.message_of(letter).filter(|_| self.channel().is_none()) {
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
        let (menu, actions) = (gio::Menu::new(), gio::SimpleActionGroup::new());
        let add = |name: &str, label: &str, run: Run| {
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
            menu.append(Some(label), Some(&format!("letter.{name}")));
        };
        if self.channel().is_none() {
            add("reply", tr("Reply"), Box::new(|app, m| app.quote_letter(m)));
            if finger {
                add("react", tr("Reaction"), Box::new(|app, m| app.ask_reaction(m)));
            }
        }
        if let Body::Text(_) = m.body {
            // Only the place is taken now: the selection does not survive a chat that is drawn anew under the menu, and the
            // words must not outlive a hidden chat.
            let chosen = self.letter_text(&format!("text-{}", m.seq));
            let chosen = chosen.and_then(|label| label.selection_bounds());
            let copy = move |app: &Rc<App>, m: &Message| {
                let Body::Text(text) = &m.body else { return };
                let all = Zeroizing::new(text.plain());
                let (from, to) = chosen.unwrap_or((0, i32::MAX));
                let some = all.chars().skip(from as usize).take((to - from) as usize);
                let some = Zeroizing::new(some.collect::<String>());
                app.window.clipboard().set_text(&some);
            };
            add("copy", tr("Copy"), Box::new(copy));
        }
        if let Body::Media { ready: true, once: false, .. } = m.body {
            add("save", tr("Save to the device"), Box::new(|app, m| app.ask_save(m)));
        }
        add("erase", tr("Delete here"), Box::new(|app, m| app.ask_erase(m)));
        let popover = &self.chat.menu;
        popover.set_menu_model(Some(&menu));
        popover.insert_action_group("letter", Some(&actions));
        let point = match at {
            Some((x, y)) => (self.chat.list.upcast_ref::<gtk::Widget>(), x, y),
            None => (letter, f64::from(letter.width()) / 2.0, f64::from(letter.height()) / 2.0),
        };
        let from = gtk::graphene::Point::new(point.1 as f32, point.2 as f32);
        let scroll = &self.chat.scroll;
        if let Some(to) = point.0.compute_point(scroll, &from) {
            // The middle of a long letter may be out of sight, and GTK closes a menu at once if there is no room for it.
            let x = (to.x() as i32).min(scroll.width() - 1).max(0);
            let y = (to.y() as i32).min(scroll.height() - 1).max(0);
            popover.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, 1)));
        }
        popover.popup();
    }

    fn ask_save(self: &Rc<Self>, m: &Message) {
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

fn on_button(under: &gtk::Widget) -> bool {
    around(under).take_while(|w| !w.has_css_class("bubble")).any(|w| w.is::<gtk::Button>())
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
