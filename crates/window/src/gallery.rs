//! What has been sent in a chat: photos, videos, sounds and files, each on a page of its own and the earliest first.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::{gdk, glib};
use msgr_core::model::{Body, Kind, Message};

use crate::App;
use crate::chat::{fogged, moment};
use crate::dialogs::{note, shell};
use crate::files::{sort, weight};
use crate::stories::texture;
use crate::tr::tr;

/// So much is built at once.
const STEP: usize = 60;
/// The side of a small picture on the screen and in memory.
const SIDE: i32 = 116;
const SMALL: u32 = 256;
/// So many photos are read at once: whole they take tens of megabytes each.
const LANES: usize = 3;

/// Pictures that wait to be read.
type Queue = Rc<RefCell<VecDeque<(u64, glib::WeakRef<gtk::Picture>)>>>;
/// A letter that is shown here, and how to take it away.
type Shown = Rc<RefCell<Vec<(u64, Box<dyn Fn()>)>>>;

fn shelves() -> [(&'static str, &'static str, &'static str); 4] {
    [
        ("photos", "image-x-generic-symbolic", tr("Photos")),
        ("videos", "video-x-generic-symbolic", tr("Videos")),
        ("sounds", "audio-input-microphone-symbolic", tr("Audio")),
        ("files", "text-x-generic-symbolic", tr("Files")),
    ]
}

fn shelf_of(m: &Message) -> Option<usize> {
    let Body::Media { kind, .. } = m.body else { return None };
    match kind {
        Kind::Photo { .. } => Some(0),
        Kind::Video { .. } | Kind::Circle { .. } => Some(1),
        Kind::Voice { .. } => Some(2),
        Kind::File => Some(3),
        Kind::Spot | Kind::Sticker { .. } | Kind::Set { .. } => None,
    }
}

fn sorted(all: Vec<Message>) -> [Vec<Message>; 4] {
    let mut out: [Vec<Message>; 4] = Default::default();
    for m in all {
        if let Some(shelf) = shelf_of(&m).and_then(|i| out.get_mut(i)) {
            shelf.push(m);
        }
    }
    out
}

fn length(ms: u32) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

fn when(m: &Message) -> String {
    moment(m.time_ms, "%d.%m.%Y %H:%M")
}

/// A button of the row, its number and what it leads to.
type Counted = (glib::WeakRef<gtk::Button>, glib::WeakRef<gtk::Label>, &'static str);

impl App {
    /// The way to them from the page of a chat, with how many there are.
    pub(crate) fn media_row(self: &Rc<Self>, id: u32) -> gtk::Widget {
        let row = gtk::Box::builder().name("media").spacing(8).homogeneous(true).build();
        let mut all = Vec::new();
        for (i, (name, icon, title)) in shelves().into_iter().enumerate() {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
            column.append(&gtk::Image::from_icon_name(icon));
            column.append(&gtk::Label::builder().label(title).css_classes(["caption"]).build());
            let count = gtk::Label::builder().css_classes(["caption", "numeric", "dim-label"]);
            let count = count.label(" ").build();
            column.append(&count);
            let button = gtk::Button::builder().name(format!("media-{name}")).child(&column);
            let button = button.css_classes(["shelf"]).sensitive(false).build();
            let app = Rc::downgrade(self);
            button.connect_clicked(move |button| {
                app.upgrade().iter().for_each(|app| app.ask_gallery(id, i, button.downgrade()));
            });
            row.append(&button);
            all.push((button.downgrade(), count.downgrade(), title));
        }
        // A long chat is looked through whole: once more after a change, but not twice at the same time.
        let (app, all) = (Rc::downgrade(self), Rc::new(all));
        let (looks, again) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let count: Rc<dyn Fn()> = Rc::new(move || {
            let Some(app) = app.upgrade() else { return };
            // Its page is closed.
            if all.iter().all(|(button, ..)| button.upgrade().is_none()) {
                return;
            }
            if looks.replace(true) {
                return again.set(true);
            }
            app.count_media(id, all.clone(), looks.clone(), again.clone());
        });
        count();
        self.renew.borrow_mut().insert("media", count);
        row.upcast()
    }

    fn count_media(
        self: &Rc<Self>,
        id: u32,
        all: Rc<Vec<Counted>>,
        looks: Rc<Cell<bool>>,
        again: Rc<Cell<bool>>,
    ) {
        let Some(client) = self.client() else { return };
        let work = move || client.gallery(id).map(|all| sorted(all).map(|shelf| shelf.len()));
        self.background(work, move |app, found| {
            // What could not be read is no zero.
            for ((button, count, title), many) in all.iter().zip(found.into_iter().flatten()) {
                let Some((button, count)) = button.upgrade().zip(count.upgrade()) else { return };
                button.set_sensitive(many > 0);
                count.set_label(&many.to_string());
                button.update_property(&[Property::Label(&format!("{title}: {many}"))]);
            }
            if again.take() {
                app.count_media(id, all, looks, again);
            } else {
                looks.set(false);
            }
        });
    }

    fn ask_gallery(self: &Rc<Self>, id: u32, first: usize, from: glib::WeakRef<gtk::Button>) {
        let Some(client) = self.client() else { return };
        let (veils, visit) = (client.veils(), self.chat.visit.get());
        let work = move || client.gallery(id).map(sorted);
        self.background(work, move |app, all| {
            // It may name people who have been hidden since.
            if app.client().is_some_and(|client| client.veils() != veils) {
                return;
            }
            // A long search: the page it was asked for on may be closed, and the chat left and opened anew.
            if app.chat.visit.get() != visit || !from.upgrade().is_some_and(|b| b.is_mapped()) {
                return;
            }
            let Some(all) = app.check(all) else { return };
            if app.current.get() == Some(id) && !app.holds("gallery") {
                app.show_gallery(id, all, first);
            }
        });
    }

    fn show_gallery(self: &Rc<Self>, id: u32, all: [Vec<Message>; 4], first: usize) {
        let sounds = all.iter().flatten().filter_map(|m| match m.body {
            Body::Media { kind: Kind::Voice { .. }, blob, .. } => Some(blob),
            _ => None,
        });
        self.listed.replace(sounds.collect());
        let (stack, shown) = (adw::ViewStack::new(), Shown::default());
        for ((name, icon, title), letters) in shelves().into_iter().zip(all) {
            let page = self.shelf(name, id, letters, &shown);
            stack.add_titled_with_icon(&page, Some(name), title, icon);
        }
        if let Some((name, ..)) = shelves().get(first) {
            stack.set_visible_child_name(name);
        }
        let tabs = adw::ViewSwitcher::builder().stack(&stack).build();
        let view = adw::ToolbarView::builder().content(&stack).build();
        view.add_top_bar(&adw::HeaderBar::builder().title_widget(&tabs).build());
        let dialog = shell("gallery", tr("What has been sent here"), &view);
        dialog.set_content_width(620);
        dialog.set_content_height(620);
        // The bars of a voice are drawn in one place only.
        let app = Rc::downgrade(self);
        dialog.connect_closed(move |_| {
            let Some(app) = app.upgrade() else { return };
            let sounds: HashSet<u64> = app.listed.take();
            let its =
                |m: &Message| matches!(&m.body, Body::Media { blob, .. } if sounds.contains(blob));
            app.renew_letters(its);
        });
        // The time of a letter may come while it is looked at here.
        let app = Rc::downgrade(self);
        let draw = move || {
            let Some(client) = app.upgrade().and_then(|app| app.client()) else { return };
            shown.borrow_mut().retain(|(seq, away)| {
                let here = client.is_here(id, *seq) != Ok(false);
                if !here {
                    away();
                }
                here
            });
        };
        self.keep("gallery", &dialog, Rc::new(draw));
    }

    /// One page: the first of them, and more when asked.
    fn shelf(
        self: &Rc<Self>,
        name: &str,
        id: u32,
        letters: Vec<Message>,
        shown: &Shown,
    ) -> gtk::Widget {
        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12);
        let column = column.margin_top(12).margin_bottom(12).margin_start(18).margin_end(18);
        let column = column.build();
        let page = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never);
        let page = page.child(&column).build();
        if letters.is_empty() {
            let nothing = note(tr("There is nothing here yet"));
            nothing.add_css_class("dim-label");
            column.append(&nothing);
            return page.upcast();
        }
        if name == "videos" {
            column.append(&note(tr("This program cannot play videos yet: a press saves one.")));
        }
        let tiles = ["photos", "videos"].contains(&name);
        let grid = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None);
        let grid = grid.min_children_per_line(2).max_children_per_line(5).homogeneous(true);
        let grid = grid.column_spacing(6).row_spacing(6).build();
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None);
        let list = list.css_classes(["boxed-list"]).build();
        column.append(if tiles { grid.upcast_ref::<gtk::Widget>() } else { list.upcast_ref() });
        let more = gtk::Button::builder().name(format!("more-{name}")).label(tr("Show more"));
        let more = more.css_classes(["flat"]).halign(gtk::Align::Center).build();
        column.append(&more);
        let (app, shown, done) = (Rc::downgrade(self), shown.clone(), Cell::new(0));
        let next = move |more: &gtk::Button| {
            let Some(app) = app.upgrade() else { return };
            let from = done.replace(done.get() + STEP);
            let (queue, client) = (Queue::default(), app.client());
            // Some may have gone since the page was opened.
            let here = |m: &&Message| {
                client.as_ref().is_some_and(|client| client.is_here(id, m.seq) != Ok(false))
            };
            for m in letters.iter().skip(from).take(STEP).filter(here) {
                let away: Box<dyn Fn()> = if tiles {
                    let child = gtk::FlowBoxChild::builder().focusable(false).build();
                    child.set_child(Some(&app.tile(m, &queue)));
                    grid.append(&child);
                    let grid = grid.downgrade();
                    Box::new(move || grid.upgrade().iter().for_each(|grid| grid.remove(&child)))
                } else {
                    let row = app.sent_row(m);
                    list.append(&row);
                    let list = list.downgrade();
                    Box::new(move || list.upgrade().iter().for_each(|list| list.remove(&row)))
                };
                shown.borrow_mut().push((m.seq, away));
            }
            (0..LANES).for_each(|_| app.load_tiles(&queue));
            more.set_visible(done.get() < letters.len());
        };
        next(&more);
        more.connect_clicked(next);
        page.upcast()
    }

    /// A photo or a video as a square.
    fn tile(self: &Rc<Self>, m: &Message, queue: &Queue) -> gtk::Widget {
        let Body::Media { kind, blob, size, .. } = m.body else {
            return gtk::Box::default().upcast();
        };
        let ground = gtk::Box::builder().width_request(SIDE).height_request(SIDE).build();
        let square = gtk::Overlay::builder().child(&ground).build();
        square.set_overflow(gtk::Overflow::Hidden);
        square.add_css_class("tile");
        let button = gtk::Button::builder().name(format!("tile-{blob}")).child(&square);
        let button = button.css_classes(["flat", "picture"]).tooltip_text(when(m)).build();
        let label = format!("{}, {}", sort(kind), when(m));
        button.update_property(&[Property::Label(&label)]);
        let (app, letter) = (Rc::downgrade(self), m.clone());
        if let Kind::Video { ms, .. } | Kind::Circle { ms } = kind {
            // shortcut: no picture of it, there is no decoder here; the first frame, once there is GStreamer.
            let play = gtk::Image::from_icon_name("media-playback-start-symbolic");
            play.set_pixel_size(32);
            square.add_overlay(&play);
            let about = format!("{} · {}", length(ms), weight(size.into()));
            let about = gtk::Label::builder().label(about).css_classes(["caption", "numeric"]);
            let about = about.valign(gtk::Align::End).margin_bottom(6).build();
            square.add_overlay(&about);
            button.connect_clicked(move |_| {
                app.upgrade().iter().for_each(|app| app.ask_save(&letter));
            });
            return button.upcast();
        }
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Cover).build();
        square.add_overlay(&picture);
        queue.borrow_mut().push_back((blob, picture.downgrade()));
        button.connect_clicked(move |_| {
            let Some((app, paint)) = app.upgrade().zip(picture.paintable()) else { return };
            match paint.downcast::<gdk::Texture>() {
                Ok(small) => {
                    // The photo opens under dialogs.
                    app.close_dialogs();
                    app.view_photo(&letter, blob, &small);
                }
                // Blurred: the first press only shows it, here and in the chat.
                Err(_) => {
                    app.opened.borrow_mut().insert(blob);
                    app.renew_photo(blob);
                    let one = VecDeque::from([(blob, picture.downgrade())]);
                    app.load_tiles(&Rc::new(RefCell::new(one)));
                }
            }
        });
        button.upcast()
    }

    /// One after another, as long as somebody looks at them.
    fn load_tiles(self: &Rc<Self>, queue: &Queue) {
        let next = std::iter::from_fn(|| queue.borrow_mut().pop_front());
        let next = { next }.find(|(_, picture)| picture.upgrade().is_some());
        let (Some((blob, picture)), Some(client)) = (next, self.client()) else { return };
        let queue = queue.clone();
        let work = move || texture(&client, blob, SMALL);
        self.background(work, move |app, small| {
            match (picture.upgrade(), small) {
                (Some(picture), Some(small)) => {
                    let covered =
                        app.settings.borrow().blur && !app.opened.borrow().contains(&blob);
                    let paint = if covered { fogged(&small) } else { small.upcast() };
                    picture.set_paintable(Some(&paint));
                }
                (Some(picture), None) => {
                    let sign = gtk::Image::from_icon_name("image-missing-symbolic");
                    sign.set_tooltip_text(Some(tr("Damaged photo")));
                    let square = picture.parent().and_downcast::<gtk::Overlay>();
                    square.iter().for_each(|square| square.add_overlay(&sign));
                }
                (None, _) => {}
            }
            app.load_tiles(&queue);
        });
    }

    /// A voice with its bars, or a file.
    fn sent_row(self: &Rc<Self>, m: &Message) -> gtk::ListBoxRow {
        let Body::Media { kind, blob, size, ref name, .. } = m.body else {
            return gtk::ListBoxRow::new();
        };
        let who = match &m.from {
            _ if m.outgoing => tr("You").to_owned(),
            Some((_, name)) => name.clone(),
            None => self.chat.title.title().into(),
        };
        let about = format!("{who} · {}", when(m));
        if let Kind::Voice { ms } = kind {
            let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4);
            let column = column.margin_top(8).margin_bottom(8).margin_start(12).margin_end(12);
            let column = column.build();
            column.append(&self.voice(m.seq, blob, ms, false));
            let about = gtk::Label::builder().label(about).xalign(0.0).wrap(true);
            column.append(&about.css_classes(["caption", "dim-label"]).build());
            return gtk::ListBoxRow::builder().child(&column).activatable(false).build();
        }
        let row = adw::ActionRow::builder().name(format!("sent-{blob}")).use_markup(false);
        let row = row.title(name).subtitle(format!("{} · {about}", weight(size.into())));
        let row = row.activatable(true).tooltip_text(tr("Save to the device")).build();
        row.add_prefix(&gtk::Image::from_icon_name("text-x-generic-symbolic"));
        row.add_suffix(&gtk::Image::from_icon_name("document-save-symbolic"));
        let (app, letter) = (Rc::downgrade(self), m.clone());
        row.connect_activated(move |_| {
            app.upgrade().iter().for_each(|app| app.ask_save(&letter));
        });
        row.upcast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_is_minutes_and_seconds() {
        assert_eq!((length(999), length(61_000), length(600_500)), {
            ("0:00".into(), "1:01".into(), "10:00".into())
        });
    }
}
