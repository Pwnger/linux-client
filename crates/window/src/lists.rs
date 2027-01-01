//! Lists that everybody in a chat ticks: in a letter, before they are sent, and who has ticked a point.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::accessible::{Property, State};
use gtk::glib;
use msgr_core::client::ClientError;
use msgr_core::content::{MAX_POINTS, POINT};
use msgr_core::model::{Checklist, Face, Message, Ticked};

use crate::dialogs::{dialog, main_button, note};
use crate::signs::flow;
use crate::stories::round;
use crate::tr::{fill, tr};
use crate::{App, icon_button, put_away};

/// So many faces stand by a point, and a plus if there are more people.
const FACES: usize = 2;
const STEP: f64 = 16.0;
/// The ring around each of them: `gtk::Fixed` cuts off what is outside of it.
const RING: f64 = 2.0;

/// What of a list in a letter changes when somebody ticks it.
pub(crate) struct Points {
    done: gtk::Label,
    way: adw::TimedAnimation,
    rows: Vec<Row>,
}

struct Row {
    tick: gtk::CheckButton,
    who: gtk::Button,
    /// The people that stand there.
    shown: RefCell<Option<Vec<Person>>>,
}

/// Somebody who has ticked a point: the name, the photo, and whether it has been read already.
#[derive(Clone, PartialEq)]
struct Person {
    mine: bool,
    name: String,
    face: Option<Face>,
    ready: bool,
}

impl Person {
    fn called(&self) -> &str {
        if self.mine {
            tr("You")
        } else if self.name.is_empty() {
            tr("A former member")
        } else {
            &self.name
        }
    }

    fn avatar(&self, app: &Rc<App>, side: i32) -> adw::Avatar {
        round(&self.name, side, self.face.and_then(|face| app.face(face.blob)).as_ref())
    }
}

fn has(ticked: &Ticked, point: usize) -> bool {
    ticked.marks >> point & 1 != 0
}

impl App {
    /// A list in a letter.
    pub(crate) fn points(self: &Rc<Self>, m: &Message, list: &Checklist) -> gtk::Widget {
        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2);
        let column = column.name(format!("list-{}", m.seq)).width_request(240).build();
        let words = |text: &str| {
            let label = gtk::Label::builder().label(text).wrap(true).xalign(0.0).hexpand(true);
            label.wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(48).build()
        };
        let title = if list.title.is_empty() { tr("List") } else { &list.title };
        let title = words(title);
        title.add_css_class("heading");
        let done = gtk::Label::builder().name(format!("done-{}", m.seq)).build();
        done.set_css_classes(&["caption", "numeric", "dim-label"]);
        let head = gtk::Box::builder().spacing(12).build();
        head.append(&title);
        head.append(&done);
        column.append(&head);
        let bar = gtk::ProgressBar::builder().margin_top(4).margin_bottom(4).build();
        bar.set_accessible_role(gtk::AccessibleRole::Presentation);
        column.append(&bar);
        let target = adw::PropertyAnimationTarget::new(&bar, "fraction");
        let way = adw::TimedAnimation::new(&bar, 0.0, 0.0, 320, target);
        let mut rows = Vec::with_capacity(list.points.len());
        for (i, point) in list.points.iter().enumerate() {
            let tick = gtk::CheckButton::builder().name(format!("tick-{}-{i}", m.seq));
            let tick = tick.child(&words(point)).hexpand(true).css_classes(["point"]).build();
            let (app, seq) = (Rc::downgrade(self), m.seq);
            tick.connect_toggled(move |tick| {
                // We show what is so, and this is not a press of a person.
                if let Some(app) = app.upgrade().filter(|_| !tick.has_css_class("told")) {
                    app.tick(seq, i);
                }
            });
            let who = gtk::Button::builder().name(format!("who-{}-{i}", m.seq)).visible(false);
            let who = who.valign(gtk::Align::Center).css_classes(["flat", "circular", "who"]);
            let who = who.build();
            let app = Rc::downgrade(self);
            who.connect_clicked(move |_| {
                app.upgrade().iter().for_each(|app| app.ask_who(seq, i));
            });
            let row = gtk::Box::builder().spacing(6).build();
            row.append(&tick);
            row.append(&who);
            column.append(&row);
            rows.push(Row { tick, who, shown: RefCell::default() });
        }
        self.chat.points.borrow_mut().insert(m.seq, Points { done, way, rows });
        column.upcast()
    }

    /// Puts our own tick or takes it away: others keep theirs.
    fn tick(self: &Rc<Self>, seq: u64, point: usize) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        let mine = |m: &Message| m.ticks.iter().any(|t| t.mine && has(t, point));
        let on = client.letters(id, [seq]).map(|all| all.first().is_some_and(mine));
        self.check(on.and_then(|on| client.tick(id, seq, point, !on)));
        // The box has turned over by itself, and it may be ticked by somebody else still.
        self.renew_messages();
    }

    /// Everybody who has ticked a point, the earliest first.
    fn people(self: &Rc<Self>, m: &Message, point: usize, faces: &Faces) -> Vec<Person> {
        let of = |t: &Ticked| {
            if t.mine { faces.mine.1 } else { faces.theirs.get(&t.contact?).copied()? }
        };
        let all = m.ticks.iter().filter(|t| has(t, point)).map(|t| {
            let face = of(t);
            let ready = face.is_some_and(|face| self.face(face.blob).is_some());
            let name = if t.mine { &faces.mine.0 } else { &t.name };
            Person { mine: t.mine, name: name.clone(), face, ready }
        });
        all.collect()
    }

    /// Who has ticked what, in the lists that are on the screen.
    pub(crate) fn show_ticks(self: &Rc<Self>) {
        if self.chat.points.borrow().is_empty() {
            return;
        }
        let Some(faces) = self.faces_of_all() else { return };
        for (seq, list) in self.chat.points.borrow().iter() {
            let letters = self.chat.letters.borrow();
            let Some(m) = letters.iter().find(|m| m.seq == *seq) else { continue };
            let done = (0..list.rows.len()).filter(|i| m.ticks.iter().any(|t| has(t, *i))).count();
            let (count, all) = (done.to_string(), list.rows.len().to_string());
            list.done.set_label(&fill(tr("{count} of {all}"), &[("count", &count), ("all", &all)]));
            flow(&list.way, done as f64 / list.rows.len().max(1) as f64);
            for (i, row) in list.rows.iter().enumerate() {
                row.show(self, self.people(m, i, &faces));
            }
        }
    }

    fn faces_of_all(&self) -> Option<Faces> {
        let client = self.client()?;
        let theirs = client.contacts().ok()?.into_iter().map(|c| (c.id, c.photo)).collect();
        let card = client.card().ok()?;
        Some(Faces { mine: (card.name, card.photo), theirs })
    }

    /// Everybody who has ticked this point.
    fn ask_who(self: &Rc<Self>, seq: u64, point: usize) {
        let (dialog, body) = dialog("ticked", tr("Who has ticked it"));
        let words = note("");
        words.add_css_class("dim-label");
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None);
        let list = list.css_classes(["boxed-list"]).build();
        body.append(&words);
        body.append(&list);
        let shown = RefCell::new(None);
        let (app, window) = (Rc::downgrade(self), dialog.downgrade());
        let draw = move || {
            let (Some(app), Some(window)) = (app.upgrade(), window.upgrade()) else { return };
            let letters = app.chat.letters.borrow();
            let m = letters.iter().find(|m| m.seq == seq).cloned();
            drop(letters);
            let Some((m, faces)) = m.zip(app.faces_of_all()) else { return put_away(&window) };
            if let msgr_core::model::Body::List(list) = &m.body {
                words.set_label(list.points.get(point).map_or("", |point| point));
            }
            let people = app.people(&m, point, &faces);
            if people.is_empty() {
                return put_away(&window);
            }
            if shown.replace(Some(people.clone())).as_ref() == Some(&people) {
                return;
            }
            list.remove_all();
            for person in people {
                let row = adw::ActionRow::builder().use_markup(false).title(person.called());
                let row = row.build();
                row.add_prefix(&person.avatar(&app, 36));
                list.append(&row);
            }
        };
        self.keep("ticked", &dialog, Rc::new(draw));
    }

    /// Writes a list. What is written waits for the next time if it is not sent.
    pub(crate) fn ask_new_list(self: &Rc<Self>) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        if self.channel().is_some() || !self.chat.may_write() {
            return;
        }
        let Some(draft) = self.check(client.draft(id)) else { return };
        let refused = self.unlisted.borrow_mut().remove(&id);
        let draft = refused.or(draft.list).unwrap_or_default();
        let (dialog, body) = dialog("new-list", tr("New list"));
        dialog.set_content_height(560);
        let title = field("list-title", tr("Title, if it needs one"));
        title.set_text(&draft.title);
        title.add_css_class("title-4");
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let left = gtk::Label::builder().name("list-count").xalign(1.0).build();
        left.set_css_classes(&["caption", "numeric", "dim-label"]);
        let send = main_button(&dialog, "list-send", tr("Send"));
        body.append(&title);
        body.append(&column);
        body.append(&left);
        body.append(&send);
        let paper = Rc::new(Paper { title, column, left, send, rows: RefCell::default() });
        draft.points.iter().for_each(|point| paper.add(point, None));
        paper.tidy();
        let first = paper.rows.borrow().first().map(|(_, entry)| entry.clone());
        let own = Rc::downgrade(&paper);
        paper.title.connect_activate(move |_| {
            // The line that was the first may have been removed.
            let next = own.upgrade().and_then(|p| Some(p.rows.borrow().first()?.1.clone()));
            next.iter().for_each(|entry| {
                entry.grab_focus();
            });
        });
        let (app, sent) = (Rc::downgrade(self), Rc::new(Cell::new(false)));
        let answered = Cell::new(self.quoted.get());
        let (own, window, gone) = (Rc::downgrade(&paper), dialog.downgrade(), sent.clone());
        paper.send.connect_clicked(move |_| {
            let (Some(app), Some(paper)) = (app.upgrade(), own.upgrade()) else { return };
            // A dialog that is going away still takes presses.
            let Some(client) = app.client().filter(|_| !gone.get()) else { return };
            let to = answered.get();
            let done = client.send_list(id, to, &paper.read());
            // Its time has come meanwhile: the next press sends the list without it.
            if done == Err(ClientError::NotFound) && answered.take().is_some() {
                return app.toast(tr("The message you were answering is gone"));
            }
            if done.is_ok() {
                gone.set(true);
                window.upgrade().iter().for_each(put_away);
            }
            app.answered(done, id, to);
        });
        let app = Rc::downgrade(self);
        dialog.connect_closed(move |_| {
            // Locking closes it too, and what was written has to be there afterwards.
            let Some(app) = app.upgrade().filter(|_| !sent.get()) else { return };
            let Some(client) = app.resident() else { return };
            let list = paper.read();
            let empty = list.title.is_empty() && list.points.is_empty();
            let done = client.draft_list(id, (!empty).then(|| list.clone()));
            // The chat may have been deleted under it.
            if let Err(why) =
                done.or_else(|e| if e == ClientError::NotFound { Ok(()) } else { Err(e) })
            {
                app.unlisted.borrow_mut().insert(id, list);
                app.toast(crate::tr::error(why));
            }
        });
        dialog.set_focus(first.as_ref());
        dialog.present(Some(&self.window));
    }
}

struct Faces {
    mine: (String, Option<Face>),
    theirs: HashMap<u32, Option<Face>>,
}

impl Row {
    fn show(&self, app: &Rc<App>, people: Vec<Person>) {
        let (any, mine) = (!people.is_empty(), people.iter().any(|p| p.mine));
        let set = |class, on| {
            if on { self.tick.add_css_class(class) } else { self.tick.remove_css_class(class) }
        };
        set("told", true);
        self.tick.set_active(any);
        set("told", false);
        // Ticked only by others it is pale: a press adds our own.
        set("theirs", any && !mine);
        self.tick.update_state(&[State::Checked(if any {
            gtk::AccessibleTristate::True
        } else {
            gtk::AccessibleTristate::False
        })]);
        if self.shown.borrow().as_ref() == Some(&people) {
            return;
        }
        let names: Vec<_> = people.iter().map(Person::called).collect();
        let names = names.join(", ");
        self.who.set_tooltip_text(Some(&names));
        let label = fill(tr("Ticked by: {names}"), &[("names", &names)]);
        self.who.update_property(&[Property::Label(&label)]);
        self.who.set_visible(any);
        // One lies a little over another.
        let faces = gtk::Fixed::builder().valign(gtk::Align::Center).build();
        let before = self.shown.borrow();
        let was = |p: &Person| {
            let same = |old: &Person| (old.mine, &old.name) == (p.mine, &p.name);
            before.as_ref().is_none_or(|all| all.iter().any(same))
        };
        for (n, person) in people.iter().take(FACES).enumerate() {
            let avatar = person.avatar(app, 22);
            avatar.set_css_classes(if was(person) { &["face"] } else { &["face", "pops"] });
            faces.put(&avatar, RING + n as f64 * STEP, RING);
        }
        if people.len() > FACES {
            let more = gtk::Label::builder().label("+").css_classes(["more-faces"]).build();
            faces.put(&more, RING + FACES as f64 * STEP, RING);
        }
        // `gtk::Fixed` asks for no more than its children take, and the ring of the last one is beside it.
        let last = people.len().min(FACES + 1).saturating_sub(1) as f64;
        faces
            .set_size_request((last * STEP + 22.0 + 2.0 * RING) as i32, (22.0 + 2.0 * RING) as i32);
        drop(before);
        self.who.set_child(Some(&faces));
        self.shown.replace(Some(people));
    }
}

fn field(name: &str, words: &str) -> gtk::Entry {
    let most = i32::try_from(POINT).unwrap_or(i32::MAX);
    let entry = gtk::Entry::builder().name(name).placeholder_text(words).hexpand(true);
    let entry = entry.max_length(most).build();
    entry.update_property(&[Property::Label(words)]);
    entry
}

/// A list that is being written. There is always an empty line at its end, until there is no more room.
struct Paper {
    title: gtk::Entry,
    column: gtk::Box,
    left: gtk::Label,
    send: gtk::Button,
    rows: RefCell<Vec<(gtk::Revealer, gtk::Entry)>>,
}

impl Paper {
    fn read(&self) -> Checklist {
        let points = self.rows.borrow().iter().map(|(_, entry)| entry.text().into()).collect();
        Checklist { title: self.title.text().into(), points }.clean()
    }

    fn place(&self, entry: &gtk::Entry) -> Option<usize> {
        self.rows.borrow().iter().position(|(_, other)| other == entry)
    }

    /// `after` — the line it follows; the last one if there is none.
    fn add(self: &Rc<Self>, text: &str, after: Option<usize>) {
        let at = after.map_or(self.rows.borrow().len(), |after| after + 1);
        let entry = field("list-point", tr("Point"));
        entry.set_text(text);
        let remove = icon_button("list-remove", "window-close-symbolic", tr("Remove the point"));
        remove.add_css_class("flat");
        let row = gtk::Box::builder().spacing(6).margin_top(3).margin_bottom(3).build();
        row.append(&gtk::Box::builder().css_classes(["box"]).valign(gtk::Align::Center).build());
        row.append(&entry);
        row.append(&remove);
        let slide = gtk::Revealer::builder().child(&row).build();
        let before = at.checked_sub(1).and_then(|i| Some(self.rows.borrow().get(i)?.0.clone()));
        self.column.insert_child_after(&slide, before.as_ref());
        self.rows.borrow_mut().insert(at, (slide.clone(), entry.clone()));
        slide.set_reveal_child(true);

        let paper = Rc::downgrade(self);
        entry.connect_changed(move |_| paper.upgrade().iter().for_each(|paper| paper.tidy()));
        let paper = Rc::downgrade(self);
        entry.connect_activate(move |entry| {
            let Some(paper) = paper.upgrade() else { return };
            let Some(at) = paper.place(entry) else { return };
            if entry.text().trim().is_empty() {
                // Enter on an empty line: the list is over.
                paper.send.grab_focus();
                return;
            }
            let next = paper.rows.borrow().get(at + 1).map(|(_, next)| next.clone());
            next.iter().for_each(|next| {
                next.grab_focus();
            });
        });
        let paper = Rc::downgrade(self);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let own = entry.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            let (Some(paper), Some(entry)) = (paper.upgrade(), own.upgrade()) else {
                return glib::Propagation::Proceed;
            };
            if key == gtk::gdk::Key::BackSpace && entry.text().is_empty() {
                paper.remove(&entry);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        entry.add_controller(keys);
        let (paper, own) = (Rc::downgrade(self), entry.downgrade());
        remove.connect_clicked(move |_| {
            if let (Some(paper), Some(entry)) = (paper.upgrade(), own.upgrade()) {
                paper.remove(&entry);
            }
        });
    }

    fn remove(self: &Rc<Self>, entry: &gtk::Entry) {
        let Some(at) = self.place(entry) else { return };
        // The keyboard goes to the line above, or to the one that takes its place.
        let next = {
            let rows = self.rows.borrow();
            let other = at.checked_sub(1).unwrap_or(1);
            rows.get(other).map(|(_, entry)| entry.clone())
        };
        let Some(next) = next else { return entry.set_text("") };
        next.grab_focus();
        next.set_position(-1);
        let (slide, _) = self.rows.borrow_mut().remove(at);
        slide.connect_child_revealed_notify(|slide| {
            let column = slide.parent().and_downcast::<gtk::Box>();
            column.iter().for_each(|column| column.remove(slide));
        });
        slide.set_reveal_child(false);
        self.tidy();
    }

    /// The empty line at the end, how many there are, and whether there is something to send.
    fn tidy(self: &Rc<Self>) {
        let last = self.rows.borrow().last().map(|(_, entry)| entry.text());
        if last.is_none_or(|text| !text.trim().is_empty()) && self.rows.borrow().len() < MAX_POINTS
        {
            self.add("", None);
        }
        let count = self.read().points.len();
        let (now, most) = (count.to_string(), MAX_POINTS.to_string());
        self.left.set_label(&fill(tr("{count} of {all}"), &[("count", &now), ("all", &most)]));
        self.send.set_sensitive(count > 0);
    }
}
