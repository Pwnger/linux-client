//! Stories, who is shown them, and what people say about themselves.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Weak};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use msgr_core::client::{Client, ClientError, ContactView};
use msgr_core::content::{ABOUT, MessageId, OWN_NAME};
use msgr_core::media::{MAX_PICTURE, prepare_photo, preview_photo, read_most};
use msgr_core::model::{Card, Face, Kind, Message, Scene};
use msgr_core::reactions;
use msgr_core::stories::{Loaded, Mine, Theirs};
use msgr_core::styled::Styled;

use crate::chat::{clock, fogged, moment, within};
use crate::dialogs::{dialog, main_button, note, rows};
use crate::emphasis::Emphasis;
use crate::prefs::leads;
use crate::tr::{fill, tr};
use crate::{App, files, icon_button, put_away};

/// Twice the side of a round photo in the list, for sharp screens.
const SMALL: u32 = 128;
const BIG: u32 = 1600;

/// The picture on the screen and its file.
type Big = (u64, Look);

/// What stands in the viewer.
type Drawn = (MessageId, Loaded, Option<Look>);

#[derive(Clone, PartialEq)]
enum Look {
    Opens,
    Broken,
    Open(gdk::Texture),
}

/// What an open dialog does when the stories change.
pub type Renew = RefCell<HashMap<&'static str, Rc<dyn Fn()>>>;

pub(crate) fn round(name: &str, size: i32, face: Option<&gdk::Texture>) -> adw::Avatar {
    let avatar = adw::Avatar::new(size, Some(name), true);
    avatar.set_custom_image(face);
    avatar
}

pub(crate) fn texture(client: &Client, blob: u64, side: u32) -> Option<gdk::Texture> {
    picture(&client.media(blob).ok()??, side)
}

pub(crate) fn picture(raw: &[u8], side: u32) -> Option<gdk::Texture> {
    let p = preview_photo(raw, side).ok()?;
    let (w, h) = (i32::try_from(p.width).ok()?, i32::try_from(p.height).ok()?);
    let bytes = glib::Bytes::from_owned(p.rgba);
    let format = gdk::MemoryFormat::R8g8b8a8;
    Some(gdk::MemoryTexture::new(w, h, format, &bytes, p.width as usize * 4).upcast())
}

/// A line about oneself, and how much of it is taken.
pub(crate) fn limited(name: &str, words: &'static str, most: usize) -> adw::EntryRow {
    let row = adw::EntryRow::builder().name(name).build();
    if let Some(text) = row.delegate().and_downcast::<gtk::Text>() {
        text.set_max_length(i32::try_from(most).unwrap_or(i32::MAX));
    }
    let count = move |row: &adw::EntryRow| {
        let (now, most) = (row.text().chars().count().to_string(), most.to_string());
        row.set_title(&fill(words, &[("count", &now), ("most", &most)]));
    };
    count(&row);
    row.connect_changed(count);
    row
}

fn date(secs: u32) -> String {
    moment(u64::from(secs) * 1000, "%d.%m.%Y")
}

fn since(face: Option<Face>) -> String {
    face.map_or_else(
        || tr("No photo").into(),
        |f| fill(tr("The photo was set on {date}"), &[("date", &date(f.since))]),
    )
}

/// Names come from people: markup in them is not interpreted.
fn switch(name: &str, title: &str, on: bool) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().name(name).use_markup(false).active(on).build();
    row.set_title(title);
    row
}

fn clear(body: &gtk::Box) {
    while let Some(child) = body.first_child() {
        body.remove(&child);
    }
}

/// How many contacts would see a story published now.
fn how_many(client: &Client) -> String {
    client.readers().map_or("?".into(), |all| all.len().to_string())
}

/// Contact, name, how many stories, how many of them are new.
fn people_with_stories(client: &Client, theirs: &[Theirs]) -> Vec<(u32, String, usize, usize)> {
    let names = client.contacts().unwrap_or_default().into_iter().map(|c| (c.id, c.name));
    let mut names: HashMap<u32, String> = names.collect();
    let mut out: Vec<(u32, String, usize, usize)> = Vec::new();
    for s in theirs {
        let new = usize::from(!s.seen);
        if let Some(p) = out.iter_mut().find(|p| p.0 == s.contact) {
            (p.2, p.3) = (p.2 + 1, p.3 + new);
        } else {
            out.push((s.contact, names.remove(&s.contact).unwrap_or_default(), 1, new));
        }
    }
    out
}

impl App {
    /// A small picture. `None` until it is there: then everything that shows it is drawn anew.
    pub(crate) fn face(self: &Rc<Self>, blob: u64) -> Option<gdk::Texture> {
        if let Some(face) = self.faces.borrow().get(&blob) {
            return face.clone();
        }
        let client = self.client()?;
        self.faces.borrow_mut().insert(blob, None);
        self.background(
            move || client.media(blob).map(|raw| picture(&raw?, SMALL)),
            move |app, face| {
                let Ok(face) = face else {
                    // The disk has failed, and not the picture: the next drawing tries again.
                    app.faces.borrow_mut().remove(&blob);
                    return;
                };
                if face.is_none() {
                    return;
                }
                if let Some(place) = app.faces.borrow_mut().get_mut(&blob) {
                    *place = face;
                }
                app.show_contacts();
                app.show_ticks();
                // Nobody may see it any more: drawing it anew would only read it again.
                if app.faces.borrow().contains_key(&blob) {
                    app.stories_changed();
                }
            },
        );
        None
    }

    /// Pictures of what may no longer be seen leave the memory.
    pub(crate) fn trim_faces(&self, client: &Client, all: &[ContactView], theirs: &[Theirs]) {
        let people = all.iter().filter_map(|c| c.photo);
        let card = client.card().ok().and_then(|c| c.photo);
        let mut used: HashSet<u64> = people.chain(card).map(|f| f.blob).collect();
        used.extend(client.my_stories().unwrap_or_default().iter().map(|s| s.blob));
        used.extend(theirs.iter().filter_map(|s| match s.state {
            Loaded::Ready(blob) => Some(blob),
            _ => None,
        }));
        self.faces.borrow_mut().retain(|blob, _| used.contains(blob));
    }

    /// Everything open that shows stories is drawn anew.
    pub(crate) fn stories_changed(self: &Rc<Self>) {
        if self.tales.get() {
            self.show_messages();
        }
        self.renew_open();
    }

    /// The same for the dialogs alone.
    pub(crate) fn renew_open(&self) {
        // Outside the borrow: a dialog without anything to show closes itself.
        let all: Vec<_> = self.renew.borrow().values().cloned().collect();
        all.iter().for_each(|draw| draw());
    }

    /// Draws a dialog now and after every change, until it is closed.
    pub(crate) fn keep(
        self: &Rc<Self>,
        name: &'static str,
        dialog: &adw::Dialog,
        draw: Rc<dyn Fn()>,
    ) {
        self.renew.borrow_mut().insert(name, draw.clone());
        let (app, own) = (Rc::downgrade(self), Rc::downgrade(&draw));
        dialog.connect_closed(move |_| {
            let (Some(app), Some(own)) = (app.upgrade(), own.upgrade()) else { return };
            // Another one with the same name may have been opened already.
            app.renew.borrow_mut().retain(|_, draw| !Rc::ptr_eq(draw, &own));
        });
        // Filled first: an open dialog no longer grows.
        draw();
        dialog.present(Some(&self.window));
    }

    /// The round photo at the head of a row. With a ring there are stories behind it: a bright one, if some are new.
    pub(crate) fn ring(
        self: &Rc<Self>,
        contact: u32,
        name: &str,
        photo: Option<Face>,
        new: Option<bool>,
    ) -> gtk::Widget {
        let face = photo.and_then(|f| self.face(f.blob));
        let avatar = round(name, 36, face.as_ref());
        let Some(new) = new else { return avatar.upcast() };
        let label = if new { tr("New story") } else { tr("Stories") };
        let button = gtk::Button::builder().name(format!("ring-{contact}")).child(&avatar);
        let button = button.valign(gtk::Align::Center).tooltip_text(label);
        let button = button.css_classes(["flat", "circular", "ring"]).build();
        if new {
            button.add_css_class("new");
        }
        button.update_property(&[gtk::accessible::Property::Label(label)]);
        // The window holds the list, and it must not be held by it.
        let app = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(app) = app.upgrade() {
                app.watch_stories(contact);
            }
        });
        button.upcast()
    }

    /// The line over a letter about a story, with a picture from our own copy while there is one.
    pub(crate) fn about_story(self: &Rc<Self>, m: &Message) -> Option<gtk::Widget> {
        let reaction = m.story.as_ref()?.reaction;
        let words = match (reaction, m.outgoing) {
            (true, false) => tr("A reaction to your story"),
            (true, true) => tr("Your reaction to the story"),
            (false, false) => tr("A reply to your story"),
            (false, true) => tr("Your reply to the story"),
        };
        let row = gtk::Box::builder().spacing(8).css_classes(["quote"]).build();
        row.set_widget_name(&format!("about-story-{}", m.seq));
        if let Some(Scene { kind, blob }) = m.scene {
            let face = if matches!(kind, Kind::Photo { .. }) { self.face(blob) } else { None };
            row.append(&self.thumb(face.as_ref(), kind));
        }
        row.append(&gtk::Label::builder().label(words).xalign(0.0).build());
        Some(row.upcast())
    }

    /// A small picture of a story, blurred if photos are. A video has none here.
    fn thumb(&self, face: Option<&gdk::Texture>, kind: Kind) -> gtk::Widget {
        let Some(face) = face else {
            let video = !matches!(kind, Kind::Photo { .. });
            let icon = if video { "video-x-generic-symbolic" } else { "image-x-generic-symbolic" };
            return gtk::Image::builder().icon_name(icon).pixel_size(32).build().upcast();
        };
        let face = if self.settings.borrow().blur { fogged(face) } else { face.clone().upcast() };
        let picture = gtk::Picture::builder().paintable(&face).content_fit(gtk::ContentFit::Cover);
        let picture = picture.can_shrink(true).alternative_text(files::sort(kind)).build();
        picture.set_size_request(48, 64);
        let clamp = adw::Clamp::builder().maximum_size(48).child(&picture).build();
        clamp.set_valign(gtk::Align::Center);
        clamp.upcast()
    }

    /// Shows the stories of one contact, the first new one before the others. Only now they are loaded.
    pub(crate) fn watch_stories(self: &Rc<Self>, contact: u32) {
        // A failed reading says nothing about the stories, and a reply may have been begun: then all stays as it is.
        let read = move |app: &Rc<Self>| -> Option<Vec<Theirs>> {
            let all = app.check(app.client()?.stories())?;
            Some(all.into_iter().filter(|s| s.contact == contact).collect())
        };
        let Some(all) = read(self) else { return };
        let Some(first) = all.iter().find(|s| !s.seen).or(all.first()).map(|s| s.id) else {
            return;
        };
        let name = self.name_of(contact).unwrap_or_default();
        let (dialog, body) = dialog("story", &name);
        dialog.set_content_width(560);
        dialog.set_content_height(680);
        let bar = gtk::Box::builder().spacing(6).build();
        let back = icon_button("story-back", "go-previous-symbolic", tr("Previous story"));
        let next = icon_button("story-next", "go-next-symbolic", tr("Next story"));
        let when = gtk::Label::builder().name("story-when").hexpand(true).build();
        [back.upcast_ref::<gtk::Widget>(), when.upcast_ref(), next.upcast_ref()]
            .iter()
            .for_each(|w| bar.append(*w));
        let place = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12);
        let place = place.vexpand(true).valign(gtk::Align::Center).build();
        let smiles = gtk::Box::builder().spacing(2).halign(gtk::Align::Center).build();
        let entry = gtk::Entry::builder().name("story-text").hexpand(true);
        let entry = entry.placeholder_text(tr("Reply")).build();
        entry.update_property(&[gtk::accessible::Property::Label(tr("Reply"))]);
        let emphasis = Emphasis::of(&entry);
        let send = icon_button("story-send", "mail-send-symbolic", tr("Send"));
        let write = gtk::Box::builder().spacing(6).build();
        write.append(&entry);
        write.append(&send);
        [&bar, &place, &smiles, &write].iter().for_each(|w| body.append(*w));

        let at: Rc<Cell<MessageId>> = Rc::new(Cell::new(first));
        // One picture at a time is enough.
        let big: Rc<RefCell<Option<Big>>> = Rc::default();
        // What stands there now: a button must not be replaced under the hand.
        let drawn: Rc<RefCell<Option<Drawn>>> = Rc::default();
        // Whether we are waiting for it to be painted in front of the person.
        let awaited: Rc<Cell<bool>> = Rc::default();
        // What has been begun about the other stories.
        let begun: RefCell<HashMap<MessageId, Styled>> = RefCell::default();
        let begun = Rc::new(begun);
        let show: Rc<dyn Fn(Vec<Theirs>)> = Rc::new({
            let (app, window) = (Rc::downgrade(self), dialog.downgrade());
            let (at, big, back, next) = (at.clone(), big.clone(), back.clone(), next.clone());
            let place = place.clone();
            move |all| {
                let (Some(app), Some(window)) = (app.upgrade(), window.upgrade()) else { return };
                let Some(client) = app.client() else { return };
                // It is over, or its author has taken it back. What was being written was not about another one.
                let Some(number) = all.iter().position(|s| s.id == at.get()) else {
                    window.close();
                    return app.toast(tr("The story is gone"));
                };
                let Some(s) = all.get(number) else { return };
                back.set_sensitive(number > 0);
                next.set_sensitive(number + 1 < all.len());
                // The first name of somebody without one may come only now.
                window.set_title(&app.name_of(contact).unwrap_or_default());
                let count = if all.len() > 1 {
                    format!(" · {}/{}", number + 1, all.len())
                } else {
                    String::new()
                };
                when.set_label(&format!("{}{count}", clock(s.time_ms)));
                // The person looks at it: that is the wish to load it. If the disk refuses, they try again themselves.
                let mut s = s.clone();
                if s.state == Loaded::No {
                    let tried = drawn.borrow().as_ref().is_some_and(|(id, ..)| *id == s.id);
                    let comes = !tried && app.check(client.open_story(contact, &s.id)).is_some();
                    // Drawn at once: the one before it must not stay under its name.
                    s.state =
                        if comes { Loaded::Comes { here: 0, all: 1 } } else { Loaded::Failed };
                }
                let s = &s;
                let mut look = None;
                if let Loaded::Ready(blob) = s.state
                    && matches!(s.kind, Kind::Photo { .. })
                {
                    let known = big.borrow().clone().filter(|(b, _)| *b == blob);
                    look = Some(known.map_or(Look::Opens, |(_, look)| look));
                    if big.borrow().as_ref().is_none_or(|(b, _)| *b != blob) {
                        big.replace(Some((blob, Look::Opens)));
                        let big = big.clone();
                        app.background(
                            move || texture(&client, blob, BIG),
                            move |app, texture| {
                                if let Some(p) = big.borrow_mut().as_mut().filter(|p| p.0 == blob) {
                                    p.1 = texture.map_or(Look::Broken, Look::Open);
                                }
                                app.stories_changed();
                            },
                        );
                    }
                }
                let open = matches!(look, Some(Look::Open(_)));
                let now = Some((s.id, s.state, look.clone()));
                if drawn.replace(now.clone()) != now {
                    clear(&place);
                    app.draw_story(&place, s, look);
                    awaited.set(false);
                }
                let wants = open && !s.seen && app.window.is_active() && !awaited.get();
                if let Some(picture) = place.first_child().filter(|_| wants) {
                    awaited.set(true);
                    let (app, id, awaited) = (Rc::downgrade(&app), s.id, awaited.clone());
                    let (window, first) = (window.downgrade(), Cell::new(true));
                    picture.add_tick_callback(move |picture, _| {
                        let Some(app) = app.upgrade() else { return glib::ControlFlow::Break };
                        // The next look at the window begins anew: it may be scrolled away by then.
                        if !app.window.is_active() {
                            awaited.set(false);
                            return glib::ControlFlow::Break;
                        }
                        let top = app.top_dialog() == window.upgrade();
                        let frame = picture.ancestor(gtk::ScrolledWindow::static_type());
                        // The first one comes before the frame is drawn, the next one after it. In a small window the
                        // picture may have to be scrolled to.
                        if first.replace(false)
                            || !top
                            || !frame.is_some_and(|f| within(picture, &f))
                        {
                            return glib::ControlFlow::Continue;
                        }
                        awaited.set(false);
                        // Seen means that it was on the screen in front of the person.
                        app.check(app.client().map_or(Ok(()), |c| c.watch_story(contact, &id)));
                        glib::ControlFlow::Break
                    });
                }
            }
        });
        for (button, forward) in [(&back, false), (&next, true)] {
            let (app, at, show) = (Rc::downgrade(self), at.clone(), Rc::downgrade(&show));
            let (entry, begun) = (entry.downgrade(), begun.clone());
            let emphasis = emphasis.clone();
            button.connect_clicked(move |_| {
                let (Some(app), Some(show), Some(entry)) =
                    (app.upgrade(), show.upgrade(), entry.upgrade())
                else {
                    return;
                };
                let Some(all) = read(&app) else { return };
                // Taken back this very moment: `show` says so.
                if let Some(here) = all.iter().position(|s| s.id == at.get()) {
                    let to = if forward { here + 1 } else { here.saturating_sub(1) };
                    if let Some(s) = all.get(to) {
                        let old = at.replace(s.id);
                        begun.borrow_mut().insert(old, emphasis.read(&entry));
                        let words = begun.borrow_mut().remove(&s.id).unwrap_or_default();
                        emphasis.put(&entry, &words);
                        // Closing by a stray press would lose it.
                        let begun = begun.borrow().values().any(|words| !words.is_empty());
                        if let Some(window) = entry.ancestor(adw::Dialog::static_type()) {
                            window.remove_css_class("begun");
                            if begun {
                                window.add_css_class("begun");
                            }
                        }
                    }
                }
                show(all);
            });
        }
        let answer = {
            let (app, at) = (Rc::downgrade(self), at.clone());
            move |text: Styled, reaction: bool| {
                let Some(app) = app.upgrade() else { return false };
                let Some(client) = app.client() else { return false };
                let sent = app.check(client.answer_story(contact, &at.get(), text, reaction));
                if sent.is_some() {
                    app.toast(tr("Sent to the chat"));
                }
                sent.is_some()
            }
        };
        for emoji in reactions::USUAL.iter().take(8) {
            let button = gtk::Button::builder().name(format!("smile-{emoji}")).label(*emoji);
            let button = button.css_classes(["flat", "emoji"]).build();
            let answer = answer.clone();
            button.connect_clicked(move |_| {
                answer(emoji.into(), true);
            });
            smiles.append(&button);
        }
        let say = {
            let entry = entry.downgrade();
            move || {
                let Some(entry) = entry.upgrade() else { return };
                let text = emphasis.read(&entry);
                if !text.trim().is_empty() && answer(text, false) {
                    entry.set_text("");
                }
            }
        };
        let press = say.clone();
        send.connect_clicked(move |_| press());
        entry.connect_activate(move |_| say());
        let app = Rc::downgrade(self);
        let draw = move || {
            let app = app.upgrade();
            app.as_ref().and_then(read).into_iter().for_each(|all| show(all));
        };
        self.keep("story", &dialog, Rc::new(draw));
    }

    fn draw_story(self: &Rc<Self>, place: &gtk::Box, s: &Theirs, look: Option<Look>) {
        let (contact, id, kind) = (s.contact, s.id, s.kind);
        match s.state {
            Loaded::Failed => {
                place.append(&note(tr(
                    "It cannot be loaded now: neither the mailbox of the author nor the author answers.",
                )));
                let again = gtk::Button::builder().name("story-again").label(tr("Try again"));
                let again = again.halign(gtk::Align::Center).build();
                let app = self.clone();
                again.connect_clicked(move |_| {
                    if let Some(client) = app.client() {
                        app.check(client.open_story(contact, &id));
                    }
                });
                place.append(&again);
            }
            Loaded::Ready(blob) if !matches!(kind, Kind::Photo { .. }) => {
                // shortcut: there is no player here, and saving stands for watching; needs GStreamer.
                place.append(&note(&fill(
                    tr("{kind}: this program cannot show it. Save it to watch; the author will see that you did."),
                    &[("kind", files::sort(kind))],
                )));
                let label = tr("Save to the device");
                let save = gtk::Button::builder().name("story-save").label(label);
                let save = save.halign(gtk::Align::Center).build();
                let app = self.clone();
                save.connect_clicked(move |_| {
                    let name = files::saved_name(kind, blob, "");
                    let files = gtk::FileDialog::builder().initial_name(name).build();
                    app.pick(&files, true, move |app, file| {
                        app.save_story(file, blob, (contact, id))
                    });
                });
                place.append(&save);
            }
            Loaded::Ready(_) => match look {
                Some(Look::Open(texture)) => {
                    let photo =
                        gtk::Picture::builder().name("story-photo").alternative_text(tr("Photo"));
                    let photo = photo.paintable(&texture).height_request(160).vexpand(true);
                    place.append(&photo.build());
                }
                Some(Look::Broken) => place.append(&note(tr("This picture cannot be shown"))),
                _ => place.append(&gtk::Spinner::builder().spinning(true).build()),
            },
            Loaded::No | Loaded::Comes { .. } => {
                let (here, all) = match s.state {
                    Loaded::Comes { here, all } => (here, all),
                    _ => (0, 1),
                };
                let done = here as f64 / all.max(1) as f64;
                let text = format!("{}: {:.0} %", tr("Loading"), done * 100.0);
                let bar = gtk::ProgressBar::builder().name("story-progress").show_text(true);
                place.append(&bar.text(text).fraction(done).build());
            }
        }
    }

    pub(crate) fn save_story(
        self: &Rc<Self>,
        to: &gio::File,
        blob: u64,
        (contact, id): (u32, MessageId),
    ) {
        let (Some(client), Some(path)) = (self.client(), to.path()) else { return };
        let work = move || {
            client.save_file(blob, &path)?;
            Ok(client.watch_story(contact, &id))
        };
        let lost = tr("Something could not be saved while the window was locked");
        self.tells(lost, work, |app, result| {
            let Some(told) = app.check(result) else { return };
            let saved = tr("Saved. This file is no longer encrypted");
            // It may have ended this very moment: the file is there all the same. Of an error too the person learns together
            // with that: one notice takes the place of another.
            match told.err().filter(|e| *e != ClientError::NotFound) {
                None => app.toast(saved),
                Some(e) => app.toast(&format!("{saved}. {}", crate::tr::error(e))),
            }
        });
    }

    /// Our own stories and those of the contacts.
    pub(crate) fn ask_stories(self: &Rc<Self>) {
        let (dialog, body) = dialog("stories", tr("Stories"));
        let add = main_button(&dialog, "story-add", tr("Show a photo for 24 hours…"));
        let app = self.clone();
        add.connect_clicked(move |_| {
            app.pick(&photos(tr("Show a photo for 24 hours")), false, App::publish_photo);
        });
        let whom = gtk::Button::builder().name("story-audience").css_classes(["flat"]).build();
        let app = self.clone();
        whom.connect_clicked(move |_| app.ask_audience());
        let list = gtk::Box::new(gtk::Orientation::Vertical, 12);
        // Stories come while it is open, and they need their place at once.
        body.set_height_request(420);
        body.append(&add);
        body.append(&whom);
        body.append(&list);
        let drawn: RefCell<String> = RefCell::default();
        let app = Rc::downgrade(self);
        let draw = move || {
            let Some(app) = app.upgrade() else { return };
            let Some(client) = app.client() else { return };
            let (Ok(mine), Ok(theirs)) = (client.my_stories(), client.stories()) else { return };
            let count = how_many(&client);
            whom.set_label(&fill(tr("Shown to contacts: {count}. Change…"), &[("count", &count)]));
            let faces = mine.iter().map(|s| app.face(s.blob)).collect::<Vec<_>>();
            let lines: Vec<_> = mine.iter().map(Self::told).collect();
            // A button must not be replaced under the hand.
            let people = people_with_stories(&client, &theirs);
            let ready = faces.iter().filter(|f| f.is_some()).count();
            let now = format!("{lines:?} {people:?} {ready}");
            if drawn.replace(now.clone()) == now {
                return;
            }
            clear(&list);
            let ours = adw::PreferencesGroup::builder().title(tr("Yours")).build();
            for ((s, line), face) in
                mine.iter().rev().zip(lines.iter().rev()).zip(faces.iter().rev())
            {
                ours.add(&app.own_row(s, line, face.as_ref()));
            }
            if mine.is_empty() {
                ours.set_description(Some(tr("Nothing yet")));
            }
            list.append(&ours);
            if people.is_empty() {
                return;
            }
            let others = adw::PreferencesGroup::builder().title(tr("From your contacts")).build();
            for (contact, name, all, new) in people {
                let words = match new {
                    0 => fill(tr("All seen: {count}"), &[("count", &all.to_string())]),
                    _ => fill(tr("New: {count}"), &[("count", &new.to_string())]),
                };
                let row = adw::ActionRow::builder().use_markup(false).activatable(true);
                let row = row.name(format!("stories-of-{contact}")).build();
                row.set_title(&name);
                row.set_subtitle(&words);
                let app = Rc::downgrade(&app);
                row.connect_activated(move |_| {
                    if let Some(app) = app.upgrade() {
                        app.watch_stories(contact);
                    }
                });
                others.add(&row);
            }
            list.append(&others);
        };
        self.keep("stories", &dialog, Rc::new(draw));
    }

    /// Everybody who has seen this story of ours. The one chosen is written to.
    fn ask_viewers(self: &Rc<Self>, seq: u64) {
        let Some(client) = self.client() else { return };
        // Its day may be over while the row is still there.
        if !self.check(client.my_stories()).is_some_and(|all| all.iter().any(|s| s.seq == seq)) {
            return;
        }
        let (dialog, body) = dialog("viewers", tr("Who has seen it"));
        let words = gtk::SearchEntry::builder().name("viewers-find").placeholder_text(tr("Name"));
        let words = words.build();
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None);
        let list = list.css_classes(["boxed-list"]).build();
        let typed = words.downgrade();
        list.set_filter_func(move |row| {
            let name = row.downcast_ref::<adw::ActionRow>().map(|r| r.title().to_lowercase());
            let typed = typed.upgrade().map(|w| w.text().trim().to_lowercase());
            name.unwrap_or_default().contains(&typed.unwrap_or_default())
        });
        let found = list.downgrade();
        words.connect_search_changed(move |_| {
            found.upgrade().iter().for_each(gtk::ListBox::invalidate_filter);
        });
        // Fewer are left while one types: the dialog keeps its height.
        body.set_height_request(420);
        body.append(&words);
        body.append(&list);
        let drawn = RefCell::new(None);
        let (app, window) = (Rc::downgrade(self), dialog.downgrade());
        let draw = move || {
            let Some(app) = app.upgrade() else { return };
            let Some(client) = app.client() else { return };
            let (Ok(mine), Ok(contacts)) = (client.my_stories(), client.contacts()) else { return };
            let Some(story) = mine.into_iter().find(|s| s.seq == seq) else {
                window.upgrade().iter().for_each(put_away);
                return;
            };
            let known: HashMap<_, _> = contacts.into_iter().map(|c| (c.id, c)).collect();
            let all = story.seen.iter().filter_map(|(id, at)| Some((known.get(id)?, *at)));
            let all: Vec<_> = all.collect();
            // A row must not be replaced under the hand, only when there is something new to see on it.
            let ready = |c: &ContactView| c.photo.map(|p| (p.blob, app.face(p.blob).is_some()));
            let now = all.iter().map(|(c, at)| (c.id, c.name.clone(), *at, ready(c)));
            let now: Vec<_> = now.collect();
            if drawn.replace(Some(now.clone())) == Some(now) {
                return;
            }
            // This throws out what stands there when nothing is found as well.
            list.remove_all();
            list.set_placeholder(Some(&note(tr("Nothing found"))));
            for (c, at) in all {
                let row = adw::ActionRow::builder().use_markup(false).activatable(true);
                let row = row.name(format!("viewer-{}", c.id)).build();
                row.set_title(&c.name);
                row.set_subtitle(&clock(at));
                row.add_prefix(&app.ring(c.id, &c.name, c.photo, None));
                let (app, id) = (Rc::downgrade(&app), c.id);
                row.connect_activated(move |_| {
                    let Some(app) = app.upgrade() else { return };
                    app.close_dialogs();
                    app.select(Some(id));
                });
                list.append(&row);
            }
        };
        self.keep("viewers", &dialog, Rc::new(draw));
    }

    /// What there is to say about a story of ours: how many have seen it, or how it gets to the mailbox.
    fn told(s: &Mine) -> String {
        if !s.told {
            let (here, all) = s.placed.unwrap_or_default();
            let done = (100 * here / all.max(1)).to_string();
            return fill(tr("On its way to the mailbox: {percent} %"), &[("percent", &done)]);
        }
        let (seen, all) = (s.seen.len().to_string(), s.people.to_string());
        fill(tr("Seen by {seen} of {all}"), &[("seen", &seen), ("all", &all)])
    }

    fn own_row(
        self: &Rc<Self>,
        s: &Mine,
        line: &str,
        face: Option<&gdk::Texture>,
    ) -> adw::ActionRow {
        let row = adw::ActionRow::builder().name(format!("my-story-{}", s.seq)).use_markup(false);
        let row = row.subtitle_lines(0).build();
        row.set_title(&format!("{} · {}", files::sort(s.kind), clock(s.time_ms)));
        row.set_subtitle(line);
        row.add_prefix(&self.thumb(face, s.kind));
        row.set_activatable(!s.seen.is_empty());
        let (app, seq) = (Rc::downgrade(self), s.seq);
        row.connect_activated(move |_| {
            app.upgrade().iter().for_each(|app| app.ask_viewers(seq));
        });
        let label = tr("Delete the story");
        let drop = icon_button(&format!("unstory-{}", s.seq), "user-trash-symbolic", label);
        drop.set_valign(gtk::Align::Center);
        drop.add_css_class("flat");
        let (app, seq) = (self.clone(), s.seq);
        drop.connect_clicked(move |_| {
            let text = tr("It disappears from the mailbox and from everybody who is online. Those who have already \
                 seen it may have kept it.");
            app.sure(tr("Delete the story?"), text, tr("Delete"), move |app, client| {
                app.check(client.drop_story(seq));
            });
        });
        row.add_suffix(&drop);
        row
    }

    pub(crate) fn publish_photo(self: &Rc<Self>, file: &gio::File) {
        let (Some(client), Some(path)) = (self.client(), file.path()) else { return };
        let Some(to) = self.check(client.who_sees()) else { return };
        let work = move || {
            let (photo, kind) = prepare_photo(&read_most(&path, MAX_PICTURE)?)?;
            client.publish_photo(&photo, kind, &to)
        };
        self.sends(work, |app, result| {
            if app.check(result).is_some() {
                app.toast(tr("Your contacts will see it for 24 hours"));
            }
        });
    }

    /// Who is shown our stories: people and lists of them. It never leaves this device.
    pub(crate) fn ask_audience(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        // Without the contacts the marks on them would be lost with the next change.
        let read = || Ok((client.audience()?, client.lists()?, client.contacts()?));
        let Some((now, lists, contacts)) = self.check(read()) else { return };
        let (dialog, body) = dialog("audience", tr("Who sees your stories"));
        let count = note("");
        count.set_widget_name("audience-count");
        let kinds = [tr("All contacts except those marked"), tr("Only those marked")];
        let kind = adw::ComboRow::builder().name("audience-kind").title(tr("Show to"));
        let kind = kind.model(&gtk::StringList::new(&kinds)).selected(u32::from(!now.all)).build();
        let top = adw::PreferencesGroup::new();
        top.add(&kind);
        body.append(&top);
        body.append(&count);
        type Marks = Rc<RefCell<Vec<(u32, adw::SwitchRow)>>>;
        let (people, circles): (Marks, Marks) = Default::default();
        let on = |marks: &Marks| -> Vec<u32> {
            marks.borrow().iter().filter(|(_, row)| row.is_active()).map(|(id, _)| *id).collect()
        };
        let tell = {
            let (app, count) = (Rc::downgrade(self), count.clone());
            move || {
                let Some(client) = app.upgrade().and_then(|app| app.client()) else { return };
                count.set_label(&fill(
                    tr("A story published now will be seen by: {count}. Those already published do not change."),
                    &[("count", &how_many(&client))],
                ));
            }
        };
        // The marks are being read again: nobody has changed them.
        let reading = Rc::new(Cell::new(false));
        let save = {
            let (app, kind, tell) = (Rc::downgrade(self), kind.downgrade(), tell.clone());
            let reading = reading.clone();
            let window = dialog.downgrade();
            let (people, circles) = (people.clone(), circles.clone());
            move || {
                if reading.get() {
                    return;
                }
                let (Some(app), Some(kind)) = (app.upgrade(), kind.upgrade()) else { return };
                let Some(client) = app.client() else { return };
                let all = kind.selected() == 0;
                let done = client.set_audience(all, &on(&people), &on(&circles));
                if done.is_ok() {
                    return tell();
                }
                // The marks would show what was not saved.
                if let Some(window) = window.upgrade() {
                    put_away(&window);
                }
                app.ask_audience();
                app.check(done);
            }
        };
        let change = save.clone();
        kind.connect_selected_notify(move |_| change());

        let group = adw::PreferencesGroup::builder().title(tr("Your lists")).build();
        group.set_description(Some(tr("Only you see them")));
        for l in lists {
            let row =
                switch(&format!("audience-list-{}", l.id), &l.name, now.lists.contains(&l.id));
            let edit = icon_button(
                &format!("list-{}", l.id),
                "document-edit-symbolic",
                tr("Change the list"),
            );
            edit.set_valign(gtk::Align::Center);
            edit.add_css_class("flat");
            let (app, id) = (self.clone(), l.id);
            edit.connect_clicked(move |_| app.ask_list(Some(id)));
            row.add_prefix(&edit);
            let change = save.clone();
            row.connect_active_notify(move |_| change());
            group.add(&row);
            circles.borrow_mut().push((l.id, row));
        }
        let new = gtk::Button::builder().name("list-new").label(tr("New list…"));
        let new = new.halign(gtk::Align::Start).css_classes(["flat"]).build();
        let app = self.clone();
        new.connect_clicked(move |_| app.ask_list(None));
        group.add(&new);
        body.append(&group);

        let group = adw::PreferencesGroup::builder().title(tr("Contacts")).build();
        body.append(&group);
        // The rows hold the marks, and the marks hold the rows.
        let (rows, marks) = (people.clone(), circles);
        dialog.connect_closed(move |_| {
            rows.take();
            marks.take();
        });
        let (app, first) = (Rc::downgrade(self), RefCell::new(Some((contacts, now.people))));
        // Somebody may become a contact, or cease to be one, while it is open.
        let draw = move || {
            tell();
            let read = || {
                let client = app.upgrade()?.client()?;
                Some((client.contacts().ok()?, client.audience().ok()?.people))
            };
            let Some((all, named)) = first.take().or_else(read) else { return };
            reading.set(true);
            people.borrow_mut().retain(|(id, row)| {
                let c = all.iter().find(|c| c.id == *id);
                match c {
                    Some(c) => {
                        row.set_title(&c.name);
                        // With one of two contacts of the same person its mark goes over to the other.
                        row.set_active(named.contains(id));
                    }
                    None => group.remove(row),
                }
                c.is_some()
            });
            reading.set(false);
            for c in all {
                // One who has not answered the invitation yet may have been marked in the console.
                let marked = named.contains(&c.id);
                let there = people.borrow().iter().any(|(id, _)| *id == c.id);
                if there || !c.confirmed && !marked {
                    continue;
                }
                let row = switch(&format!("audience-{}", c.id), &c.name, marked);
                let change = save.clone();
                row.connect_active_notify(move |_| change());
                group.add(&row);
                people.borrow_mut().push((c.id, row));
            }
        };
        self.keep("audience", &dialog, Rc::new(draw));
    }

    fn ask_list(self: &Rc<Self>, id: Option<u32>) {
        let Some(client) = self.client() else { return };
        let read = || Ok((client.lists()?, client.contacts()?));
        let Some((lists, contacts)) = self.check(read()) else { return };
        let old = lists.into_iter().find(|l| Some(l.id) == id);
        let (dialog, body) = dialog("circle", tr("A list of contacts"));
        let name = adw::EntryRow::builder().name("list-name").title(tr("Title")).build();
        let inside = old.map_or_else(Vec::new, |old| {
            name.set_text(&old.name);
            old.people
        });
        let save = main_button(&dialog, "list-save", tr("Save"));
        body.append(&rows(&[&name]));
        let group = adw::PreferencesGroup::new();
        let mut marks = Vec::new();
        for c in contacts.into_iter().filter(|c| c.confirmed || inside.contains(&c.id)) {
            let row = switch(&format!("member-{}", c.id), &c.name, inside.contains(&c.id));
            group.add(&row);
            marks.push((c.id, row));
        }
        body.append(&group);
        body.append(&save);
        // The choice under it has been drawn with the former lists.
        let done = |app: &Rc<Self>, dialog: &adw::Dialog| {
            put_away(dialog);
            let under = app.top_dialog().filter(|d| d.widget_name() == "audience");
            under.iter().for_each(put_away);
            app.ask_audience();
        };
        let (app, window) = (self.clone(), dialog.clone());
        save.connect_clicked(move |_| {
            let Some(client) = app.client().filter(|_| app.named(&name)) else { return };
            let people: Vec<u32> =
                marks.iter().filter(|(_, row)| row.is_active()).map(|(id, _)| *id).collect();
            if app.check(client.put_list(id, &name.text(), &people)).is_some() {
                done(&app, &window);
            }
        });
        if let Some(id) = id {
            let drop = gtk::Button::builder().name("list-drop").label(tr("Delete the list"));
            let drop = drop.halign(gtk::Align::Center).css_classes(["flat"]).build();
            let (app, window) = (self.clone(), dialog.clone());
            drop.connect_clicked(move |_| {
                let Some(client) = app.client() else { return };
                if app.check(client.drop_list(id)).is_some() {
                    done(&app, &window);
                }
            });
            body.append(&drop);
        }
        dialog.present(Some(&self.window));
    }

    /// What we say about ourselves.
    pub(crate) fn ask_profile(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        let Some(card) = self.check(client.card()) else { return };
        let (dialog, body) = dialog("profile", tr("Your profile"));
        let look = gtk::Box::new(gtk::Orientation::Vertical, 6);
        body.append(&look);
        let buttons = gtk::Box::builder().spacing(6).halign(gtk::Align::Center).build();
        let choose =
            gtk::Button::builder().name("profile-choose").label(tr("Choose a photo…")).build();
        let remove =
            gtk::Button::builder().name("profile-remove").label(tr("Remove the photo")).build();
        buttons.append(&choose);
        buttons.append(&remove);
        body.append(&buttons);
        type Said = (
            &'static str,
            usize,
            &'static str,
            fn(&Client, &str) -> Result<(), ClientError>,
            fn(Card) -> String,
        );
        let said: [Said; 2] = [
            (
                "profile-name",
                OWN_NAME,
                tr("Your name: {count} of {most}"),
                Client::set_name,
                |card| card.name,
            ),
            (
                "profile-about",
                ABOUT,
                tr("A line about yourself: {count} of {most}"),
                Client::set_about,
                |card| card.about,
            ),
        ];
        let group = adw::PreferencesGroup::new();
        for (name, most, words, set, get) in said {
            let row = limited(name, words, most);
            row.set_text(&get(card.clone()));
            row.set_show_apply_button(true);
            let app = self.clone();
            row.connect_apply(move |row| {
                let Some(client) = app.client() else { return };
                let set = app.check(set(&client, &row.text())).is_some();
                if set {
                    row.remove_css_class("error")
                } else {
                    row.add_css_class("error")
                }
                if set {
                    // What did not fit or is not plain text is gone.
                    if let Some(card) = app.check(client.card()) {
                        row.set_text(&get(card));
                    }
                }
            });
            group.add(&row);
        }
        body.append(&group);
        body.append(&note(tr("Your contacts see the name, the photo, the day you set it and the line about yourself. \
             Whoever has named you themselves keeps that name. People you know only through a group see none of this.")));
        let app = self.clone();
        choose.connect_clicked(move |_| {
            app.pick(&photos(tr("Choose a photo")), false, |app, file| app.set_face(Some(file)));
        });
        let app = self.clone();
        remove.connect_clicked(move |_| app.set_face(None));
        let app = Rc::downgrade(self);
        let draw = move || {
            let Some(app) = app.upgrade() else { return };
            let Some(card) = app.client().and_then(|client| client.card().ok()) else { return };
            buttons.set_sensitive(!app.facing.get());
            remove.set_visible(card.photo.is_some());
            app.portrait(&look, tr("You"), card.photo);
        };
        self.keep("profile", &dialog, Rc::new(draw));
    }

    pub(crate) fn set_face(self: &Rc<Self>, file: Option<&gio::File>) {
        // One after another: a big photo that is ready later must not undo what was chosen after it.
        let Some(client) = self.client().filter(|_| !self.facing.get()) else { return };
        let path = file.and_then(|file| file.path());
        let own = Arc::downgrade(&client);
        let work = move || {
            let raw = path.map(|path| read_most(&path, MAX_PICTURE)).transpose()?;
            client.set_photo(raw.as_deref())
        };
        self.facing.set(true);
        self.stories_changed();
        let late = self.later(tr("Something could not be saved while the window was locked"));
        let (app, before) = (self.clone(), self.turns.get());
        glib::spawn_future_local(async move {
            let done: Result<Result<(), ClientError>, _> = gio::spawn_blocking(work).await;
            // Not `background`: after a lock too the next photo waits for this one. Another session has its own.
            if !app.resident().is_some_and(|now| Weak::ptr_eq(&Arc::downgrade(&now), &own)) {
                return;
            }
            app.facing.set(false);
            match done {
                Ok(result) if app.turns.get() == before => drop(app.check(result)),
                Ok(Err(_)) => late(&app),
                _ => (),
            }
            app.stories_changed();
        });
    }

    fn portrait(self: &Rc<Self>, look: &gtk::Box, name: &str, photo: Option<Face>) {
        clear(look);
        let face = photo.and_then(|f| self.face(f.blob));
        look.append(&round(name, 128, face.as_ref()));
        let when = gtk::Label::builder().name("photo-since").label(since(photo));
        look.append(&when.css_classes(["dim-label"]).build());
    }

    /// The name over the chat was pressed.
    pub(crate) fn show_about(self: &Rc<Self>) {
        if self.group().is_some() {
            self.ask_members();
        } else if self.channel().is_some() {
            self.show_link();
        } else {
            self.show_person();
        }
    }

    /// The page of a contact: what they say about themselves, whether the code was compared, and what can be done.
    fn show_person(self: &Rc<Self>) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        // With a disk that fails there is nothing to show.
        if !self.check(client.contacts()).is_some_and(|all| all.iter().any(|c| c.id == id)) {
            return;
        }
        let (dialog, body) = dialog("person", &self.name_of(id).unwrap_or_default());
        let look = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let about = gtk::Label::builder().name("person-about").wrap(true).build();
        about.set_justify(gtk::Justification::Center);
        about.add_css_class("title-4");
        let small = |name: &str| {
            let label = gtk::Label::builder().name(name).wrap(true);
            let label = label.justify(gtk::Justification::Center);
            label.css_classes(["caption", "dim-label"]).build()
        };
        // Right under the name we have given them, and only told: a new one is typed by hand.
        let calls = small("person-calls");
        // Where they come from, and whether we know them by another name already.
        let known = small("person-known");
        let code = adw::ActionRow::builder().name("person-code").title(tr("Security code"));
        let code = code.activatable(true).action_name("win.code").build();
        let lock = gtk::Image::from_icon_name("channel-secure-symbolic");
        code.add_prefix(&lock);
        code.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let rename = leads("win.rename", "document-edit-symbolic", tr("Rename…"));
        let stories = leads("win.stories-of", "starred-symbolic", tr("Stories"));
        stories.set_widget_name("person-stories");
        let media = self.media_row(id);
        let group = adw::PreferencesGroup::new();
        [&code, &rename, &stories].iter().for_each(|row| group.add(*row));
        group.add(&self.tongue_choice(id));
        let deeds = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let parts: [&gtk::Widget; 7] = [
            calls.upcast_ref(),
            look.upcast_ref(),
            about.upcast_ref(),
            known.upcast_ref(),
            &media,
            group.upcast_ref(),
            deeds.upcast_ref(),
        ];
        parts.iter().for_each(|part| body.append(*part));
        let (app, window) = (Rc::downgrade(self), dialog.downgrade());
        let draw = move || {
            let (Some(app), Some(window)) = (app.upgrade(), window.upgrade()) else { return };
            let Some(client) = app.client() else { return };
            let all = client.contacts().unwrap_or_default();
            let Some(c) = all.into_iter().find(|c| c.id == id) else {
                // Removed or hidden: at once, a closing window would still show them for a moment.
                put_away(&window);
                return;
            };
            app.portrait(&look, &c.name, c.photo);
            window.set_title(&c.name);
            let name = c.calls.unwrap_or_default();
            calls.set_label(&fill(tr("Goes by “{name}”"), &[("name", &name)]));
            calls.set_visible(!name.is_empty());
            about.set_label(&c.about);
            about.set_visible(!c.about.is_empty());
            let same =
                c.same_as.map(|other| fill(tr("same identity as {name}"), &[("name", &other)]));
            let via = c.via.filter(|_| !c.verified);
            let via =
                via.map(|group| fill(tr("through the group “{group}”"), &[("group", &group)]));
            let all: Vec<String> = via.into_iter().chain(same).collect();
            known.set_label(&all.join(" · "));
            known.set_visible(!all.is_empty());
            // There is nothing to compare until they have replied.
            code.set_sensitive(c.confirmed);
            let (words, class) = match (c.confirmed, c.verified) {
                (_, true) => (tr("Code verified"), "success"),
                (true, false) => (tr("Code not verified. Press to compare it"), "warning"),
                (false, false) => (tr("Waiting for a reply"), "dim-label"),
            };
            code.set_subtitle(words);
            lock.set_css_classes(&[class]);
            let any = client.stories().is_ok_and(|all| all.iter().any(|s| s.contact == id));
            stories.set_visible(any);
            app.draw_deeds(&deeds, id);
        };
        self.keep("person", &dialog, Rc::new(draw));
    }
}

pub(crate) fn photos(title: &str) -> gtk::FileDialog {
    gtk::FileDialog::builder().title(title).default_filter(&files::photos_only()).build()
}
