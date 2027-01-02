//! The pinned letters: a bar over the chat that leads to them, one after another.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::accessible::Property;
use msgr_core::model::Message;

use crate::chat::gist;
use crate::tr::{fill, tr};
use crate::{App, icon_button};

/// How many of them the marks at the edge show at most.
const MARKS: usize = 4;

pub struct Pins {
    pub bar: gtk::Revealer,
    open: gtk::Button,
    marks: gtk::Box,
    title: gtk::Label,
    words: adw::Bin,
    pub(crate) off: gtk::Button,
    /// The letters and what the bar says of them, in the order they came.
    all: RefCell<Vec<(u64, String)>>,
    /// Which of them is shown.
    at: Cell<usize>,
}

impl Pins {
    pub fn new() -> Self {
        let marks = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2);
        let marks = marks.homogeneous(true).css_classes(["marks"]).build();
        let title = gtk::Label::builder().xalign(0.0).css_classes(["caption-heading"]).build();
        let words = adw::Bin::new();
        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true);
        let column = column.valign(gtk::Align::Center).build();
        column.append(&title);
        column.append(&words);
        let row = gtk::Box::builder().spacing(10).build();
        row.append(&marks);
        row.append(&column);
        let open = gtk::Button::builder().name("pinned").child(&row).hexpand(true);
        let open = open.css_classes(["flat"]).build();
        let off = icon_button("unpin", "window-close-symbolic", tr("Unpin"));
        off.add_css_class("flat");
        off.set_valign(gtk::Align::Center);
        let line = gtk::Box::builder().spacing(4).css_classes(["pinned"]).build();
        line.append(&open);
        line.append(&off);
        let bar = gtk::Revealer::builder().child(&line).build();
        let (all, at) = (RefCell::default(), Cell::default());
        Self { bar, open, marks, title, words, off, all, at }
    }

    /// Nothing of the former chat stays here.
    pub fn leave(&self) {
        self.all.take();
        self.bar.set_reveal_child(false);
        self.words.set_child(gtk::Widget::NONE);
        self.open.reset_property(gtk::AccessibleProperty::Label);
    }

    pub fn has(&self, seq: u64) -> bool {
        self.all.borrow().iter().any(|(pin, _)| *pin == seq)
    }

    fn shown(&self) -> Option<u64> {
        self.all.borrow().get(self.at.get()).map(|(seq, _)| *seq)
    }

    fn renew(&self, pins: &[Message]) {
        let all: Vec<_> = pins.iter().map(|m| (m.seq, gist(&m.body))).collect();
        if *self.all.borrow() == all {
            return;
        }
        let shown = self.shown().and_then(|seq| all.iter().position(|(pin, _)| *pin == seq));
        let before = self.all.take();
        // What has just been pinned is shown first, and in a chat that has been opened the last of them.
        let new = all.iter().rposition(|(seq, _)| before.iter().all(|(old, _)| old != seq));
        self.at.set(new.or(shown).unwrap_or(all.len().saturating_sub(1)));
        self.all.replace(all);
        self.draw();
    }

    fn draw(&self) {
        let (all, at) = (self.all.borrow(), self.at.get());
        self.bar.set_reveal_child(!all.is_empty());
        let Some((_, words)) = all.get(at) else { return };
        while let Some(mark) = self.marks.first_child() {
            self.marks.remove(&mark);
        }
        let marks = all.len().min(MARKS);
        for i in 0..marks {
            let mark = gtk::Box::builder().css_classes(["mark"]).build();
            if i == at * marks / all.len() {
                mark.add_css_class("now");
            }
            self.marks.append(&mark);
        }
        let title = if all.len() == 1 {
            tr("Pinned message").to_owned()
        } else {
            let (at, all) = ((at + 1).to_string(), all.len().to_string());
            fill(tr("Pinned message {number} of {all}"), &[("number", &at), ("all", &all)])
        };
        self.title.set_label(&title);
        // A new one each time: it comes with a movement.
        let label = gtk::Label::builder().label(words).xalign(0.0).single_line_mode(true);
        let label = label.ellipsize(gtk::pango::EllipsizeMode::End);
        self.words.set_child(Some(&label.css_classes(["comes"]).build()));
        self.open.update_property(&[Property::Label(&format!("{title}: {words}"))]);
    }
}

impl App {
    pub(crate) fn connect_pins(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        self.chat.pins.open.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            let pins = &app.chat.pins;
            let Some(seq) = pins.shown() else { return };
            app.jump(seq);
            // The next press leads to the one before it, and from the first to the last.
            let count = pins.all.borrow().len();
            // The last one has just been taken off.
            if count == 0 {
                return;
            }
            pins.at.set((pins.at.get() + count - 1) % count);
            pins.draw();
        });
        let app = Rc::downgrade(self);
        self.chat.pins.off.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            let Some(seq) = app.chat.pins.shown() else { return };
            let text = tr("It will leave the top of the chat for everyone.");
            app.sure(tr("Unpin the message?"), text, tr("Unpin"), move |app, _| {
                app.pin_letter(seq, false);
            });
        });
    }

    pub(crate) fn pin_letter(self: &Rc<Self>, seq: u64, on: bool) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        self.check(client.pin_letter(id, seq, on));
    }

    pub(crate) fn show_pins(self: &Rc<Self>) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        let pins = self.check(client.pinned(id)).unwrap_or_default();
        self.chat.pins.off.set_visible(self.chat.may_write());
        self.chat.pins.renew(&pins);
    }

    /// The line that says who has pinned a letter: a press leads to it.
    pub(crate) fn pin_line(self: &Rc<Self>, m: &Message, seq: u64, text: &str) -> gtk::Widget {
        let label = gtk::Label::builder().label(text).wrap(true).css_classes(["caption"]);
        let label = label.wrap_mode(gtk::pango::WrapMode::WordChar).build();
        let button = gtk::Button::builder().name(format!("pin-line-{}", m.seq)).child(&label);
        let button = button.css_classes(["flat", "dim-label", "event"]);
        let button = button.halign(gtk::Align::Center).build();
        let app = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            let (Some(client), Some(id)) = (app.client(), app.current.get()) else { return };
            match app.check(client.is_here(id, seq)) {
                Some(true) => app.jump(seq),
                Some(false) => app.toast(tr("The original message is gone")),
                None => {}
            }
        });
        button.upcast()
    }
}
