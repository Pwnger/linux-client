//! Stickers: in the chat, in the panel by the field, and one made from a picture.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::{gdk, gio, glib};
use msgr_core::client::{Client, ClientError};
use msgr_core::media::{MAX_PICTURE, read_most};
use msgr_core::model::{Body, Kind, Message};
use msgr_core::styled::Link;
use msgr_pack::{Frame, Player, Shape, prepare};
use msgr_stickers::{MAKER, Moving, Shelf, Source, matching, named, shelves};

use crate::chat::{fogged, within};
use crate::dialogs::{dialog, main_button};
use crate::tr::{fill, tr};
use crate::{App, GOING, files, icon_button, put_away};

/// The longer side in the chat and in the panel, in points.
const SIDE: i32 = 176;
pub(crate) const SMALL: i32 = 64;
/// So many begin to move by themselves at once, and each plays so many times.
const MOST: usize = 4;
const ROUNDS: u32 = 3;
/// The side of a tab with a set.
const TAB: i32 = 30;
/// So many of those that are off the screen keep their picture.
const KEPT: usize = 40;

type Open = Arc<dyn Fn() -> Option<Moving> + Send + Sync>;

/// A sticker on the screen. It outlives its letter, which is built anew at every change.
pub(crate) struct Stage {
    open: Open,
    side: i32,
    picture: glib::WeakRef<gtk::Picture>,
    now: RefCell<Option<gdk::Texture>>,
    /// How many times it has still to play.
    rounds: Cell<u32>,
    running: Cell<bool>,
    /// It has already moved by itself.
    played: Cell<bool>,
    foggy: Cell<bool>,
    /// Somebody has pressed it, and it is not in the fog any more.
    bared: Cell<bool>,
}

impl Stage {
    pub(crate) fn new(
        side: i32,
        open: impl Fn() -> Option<Moving> + Send + Sync + 'static,
    ) -> Rc<Self> {
        Rc::new(Self {
            open: Arc::new(open),
            side,
            picture: glib::WeakRef::new(),
            now: RefCell::default(),
            rounds: Cell::default(),
            running: Cell::default(),
            played: Cell::default(),
            foggy: Cell::default(),
            bared: Cell::default(),
        })
    }

    /// A new place for it, `width` × `height`.
    pub(crate) fn place(
        &self,
        (width, height): (i32, i32),
        label: &str,
        name: &str,
    ) -> gtk::Overlay {
        let picture = gtk::Picture::builder().alternative_text(label).name(name).build();
        self.picture.set(Some(&picture));
        self.paint();
        // A picture asks for as much height as the whole width of the chat would need, and what lies over is not asked.
        let room = gtk::Box::builder().width_request(width).height_request(height).build();
        let place = gtk::Overlay::builder().child(&room).halign(gtk::Align::Center);
        let place = place.valign(gtk::Align::Center).build();
        place.add_overlay(&picture);
        place
    }

    fn paint(&self) {
        let (Some(picture), now) = (self.picture.upgrade(), self.now.borrow()) else { return };
        match &*now {
            Some(texture) if self.foggy.get() => picture.set_paintable(Some(&fogged(texture))),
            texture => picture.set_paintable(texture.as_ref()),
        }
    }

    /// In the fog if it `is` strange and nobody has pressed it yet.
    pub(crate) fn veil(&self, is: bool) {
        self.foggy.set(is && !self.bared.get());
    }

    pub(crate) fn is_foggy(&self) -> bool {
        self.foggy.get()
    }

    /// Whether somebody has lifted the fog.
    pub(crate) fn is_bared(&self) -> bool {
        self.bared.get()
    }

    /// Lifts the fog. `false`: there was none.
    pub(crate) fn bare(self: &Rc<Self>) -> bool {
        let was = self.foggy.replace(false);
        if was {
            self.bared.set(true);
            self.paint();
            self.run(1);
        }
        was
    }

    /// Drawn once, not moving. `false`: it could not be read.
    pub(crate) async fn draw(&self, side: i32) -> bool {
        let (open, side) = (self.open.clone(), u32::try_from(side).unwrap_or(64));
        let still = gio::spawn_blocking(move || open()?.still(side)).await;
        let Ok(Some(frame)) = still else { return false };
        self.now.replace(texture(frame));
        self.paint();
        true
    }

    /// Moves while the pointer is on `what`.
    pub(crate) fn move_under(self: &Rc<Self>, what: &impl IsA<gtk::Widget>) {
        let pointer = gtk::EventControllerMotion::new();
        let (on, off) = (self.clone(), self.clone());
        pointer.connect_enter(move |pointer, _, _| {
            if pointer.widget().is_some_and(|what| adw::is_animations_enabled(&what)) {
                on.run(u32::MAX);
            }
        });
        pointer.connect_leave(move |_| off.rounds.set(0));
        what.add_controller(pointer);
    }

    /// Plays it so many times, and then it stands as it does without moving.
    pub(crate) fn run(self: &Rc<Self>, rounds: u32) {
        self.rounds.set(rounds);
        if !self.running.replace(true) {
            let stage = self.clone();
            glib::spawn_future_local(async move {
                stage.play().await;
                stage.running.set(false);
            });
        }
    }

    async fn play(&self) -> Option<()> {
        let open = self.open.clone();
        let mut moving = gio::spawn_blocking(move || open()).await.ok()??;
        loop {
            let picture = self.picture.upgrade()?;
            // Minimised, a window keeps everything mapped, and nobody tells the picture.
            let window = picture.root().and_downcast::<gtk::Window>();
            if self.rounds.get() > 0 && window.is_some_and(|window| window.is_suspended()) {
                drop(picture);
                glib::timeout_future_seconds(1).await;
                continue;
            }
            let side = u32::try_from(self.side * picture.scale_factor()).ok()?;
            let moves = adw::is_animations_enabled(&picture);
            let go = self.rounds.get() > 0 && moves && seen(&picture);
            drop(picture);
            let begun = Instant::now();
            // The frames are drawn on demand: all of them would take tens of megabytes.
            let work = move || {
                let frame = if go { moving.next(side) } else { moving.still(side) };
                (frame, moving)
            };
            let (frame, back) = gio::spawn_blocking(work).await.ok()?;
            moving = back;
            let Some(frame) = frame else {
                if !go {
                    return None;
                }
                self.rounds.set(self.rounds.get().saturating_sub(1));
                continue;
            };
            let stays = Duration::from_millis(frame.ms.into());
            self.now.replace(Some(texture(frame)?));
            self.paint();
            // The only frame has no time of its own: there is nothing to wait for.
            if !go || stays.is_zero() {
                return Some(());
            }
            glib::timeout_future(stays.saturating_sub(begun.elapsed())).await;
        }
    }
}

fn texture(frame: Frame) -> Option<gdk::Texture> {
    let (width, height) = (frame.width.try_into().ok()?, frame.height.try_into().ok()?);
    let (bytes, format) =
        (glib::Bytes::from_owned(frame.rgba), gdk::MemoryFormat::R8g8b8a8Premultiplied);
    Some(gdk::MemoryTexture::new(width, height, format, &bytes, frame.width as usize * 4).upcast())
}

/// Draws them one after another as long as somebody looks at `page`, and if it scrolls, only those that are in sight.
pub(crate) fn draw_while_seen(page: &impl IsA<gtk::Widget>, stages: Vec<Rc<Stage>>) {
    let left = Rc::new(RefCell::new(stages));
    let (busy, moved) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let weak = page.upcast_ref::<gtk::Widget>().downgrade();
    let draw = move || {
        moved.set(true);
        // Closed and opened again: what was begun goes on.
        if busy.replace(true) {
            return;
        }
        let (page, left) = (weak.clone(), left.clone());
        let (busy, moved) = (busy.clone(), moved.clone());
        glib::spawn_future_local(async move {
            while moved.replace(false) {
                laid_out(&page).await;
                let mut unread = Vec::new();
                while let Some((stage, side)) =
                    page.upgrade().and_then(|page| next_of(&page, &left))
                {
                    if !stage.draw(side).await {
                        unread.push(stage);
                    }
                }
                // The disk may have refused only this time: the next look tries again.
                left.borrow_mut().append(&mut unread);
            }
            busy.set(false);
        });
    };
    if let Some(scroll) = page.upcast_ref::<gtk::Widget>().downcast_ref::<gtk::ScrolledWindow>() {
        let (scrolled, grown) = (draw.clone(), draw.clone());
        scroll.vadjustment().connect_value_changed(move |_| scrolled());
        scroll.vadjustment().connect_changed(move |_| grown());
    }
    page.connect_map(move |_| draw());
}

/// What has just been scrolled gets its new place with a frame, and the second call of this comes after the first frame.
async fn laid_out(page: &glib::WeakRef<gtk::Widget>) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        // Without the page nobody would answer.
        let Some(page) = page.upgrade() else { return };
        let (tx, seen) = (Cell::new(Some(tx)), Cell::new(false));
        page.add_tick_callback(move |_, _| {
            if !seen.replace(true) {
                return glib::ControlFlow::Continue;
            }
            tx.take().map(|tx| tx.send(()));
            glib::ControlFlow::Break
        });
    }
    let _ = rx.await;
}

/// Takes the next one that is to be drawn, with the size it has on this screen.
fn next_of(page: &gtk::Widget, left: &RefCell<Vec<Rc<Stage>>>) -> Option<(Rc<Stage>, i32)> {
    let scrolls = page.is::<gtk::ScrolledWindow>();
    let near = |p: gtk::Picture| {
        // A tab lies outside, and it is always there. Before the first layout nothing has a place.
        !scrolls || !p.is_ancestor(page) || p.height() > 0 && within(&p, page)
    };
    let mut left = left.borrow_mut();
    let at = left.iter().position(|stage| stage.picture.upgrade().is_some_and(near));
    let at = at.filter(|_| page.is_mapped())?;
    let stage = left.remove(at);
    let side = stage.side * page.scale_factor();
    Some((stage, side))
}

/// Whether there is anybody to play for. A letter that has just been built anew has no place yet.
fn seen(picture: &gtk::Picture) -> bool {
    let frame = picture.ancestor(gtk::ScrolledWindow::static_type());
    picture.is_mapped()
        && (picture.height() == 0 || frame.is_none_or(|frame| within(picture, &frame)))
}

/// The word of a sticker in its set, and the emoji that bring it up. A single one has neither.
pub(crate) fn spoken(sticker: &msgr_pack::Sticker) -> String {
    if sticker.word.is_empty() {
        return tr("Sticker").into();
    }
    format!("{} {}", sticker.word, sticker.emoji.join(""))
}

/// What a shelf of the panel is called.
fn called(shelf: &Shelf) -> &str {
    if shelf.source == Source::Mine { tr("My stickers") } else { &shelf.name }
}

/// A set in the name of a widget.
fn mark(source: Source) -> String {
    match source {
        Source::Ours(set) => set.to_string(),
        Source::Kept(id) => format!("k{id}"),
        Source::Mine => "mine".into(),
    }
}

/// Room for a sticker of such a size: no larger than others and no larger than it is.
fn room(width: u16, height: u16) -> (i32, i32) {
    let (w, h) = (i32::from(width.max(1)), i32::from(height.max(1)));
    let most = w.max(h).max(SIDE);
    ((w * SIDE / most).max(1), (h * SIDE / most).max(1))
}

impl App {
    /// What stands in the letter instead of words.
    pub(crate) fn sticker(self: &Rc<Self>, m: &Message) -> gtk::Widget {
        let (size, label) = match &m.body {
            Body::Sticker(s) if named(s.set, s.number).is_some() => {
                let language = self.settings.borrow().language;
                let name = msgr_emoji::find(&s.emoji).map_or("", |emoji| emoji.name(language));
                ((SIDE, SIDE), fill(tr("Sticker: {name}"), &[("name", name)]))
            }
            // A newer version of the program has more of them.
            Body::Sticker(s) => {
                let big = gtk::Label::builder().label(&s.emoji).css_classes(["instead"]).build();
                return big.upcast();
            }
            Body::Media { kind: Kind::Sticker { width, height, .. }, .. } => {
                (room(*width, *height), tr("Sticker").into())
            }
            _ => return gtk::Label::default().upcast(),
        };
        let stage = self.chat.stickers.borrow().get(&m.seq).cloned();
        let stage = stage.unwrap_or_else(|| {
            let (client, chat, seq) = (self.weak(), self.current.get(), m.seq);
            let stage = match &m.body {
                Body::Sticker(s) => {
                    let (set, number) = (s.set, s.number);
                    Stage::new(SIDE, move || Moving::ours(set, number))
                }
                _ => Stage::new(SIDE, move || {
                    client.upgrade()?.sticker(chat?, seq).ok().map(Moving::Theirs)
                }),
            };
            self.chat.stickers.borrow_mut().insert(seq, stage.clone());
            stage
        });
        // A picture from somebody may show anything. One's own and those of the program are known.
        let strange = matches!(m.body, Body::Media { .. }) && self.strange(m);
        stage.veil(strange && self.settings.borrow().blur);
        let place = stage.place(size, &label, &format!("sticker-{}", m.seq));
        // One of the program and one's own are only looked at.
        if strange {
            let press = gtk::GestureClick::new();
            let (app, seq, asked) = (Rc::downgrade(self), m.seq, Rc::new(Cell::new(0)));
            // Not claimed: a double click still answers the letter.
            press.connect_released(move |press, times, _, _| {
                asked.set(asked.get() + 1);
                if stage.bare() {
                    return;
                }
                let state = |app: &Rc<App>| (app.current.get(), app.doubles.get());
                let before = app.upgrade().map(|app| state(&app));
                let (app, asked, now) = (app.clone(), asked.clone(), asked.get());
                let wait = press.widget().map_or(400, |w| w.settings().gtk_double_click_time());
                let wait = Duration::from_millis(wait.try_into().unwrap_or(400));
                glib::timeout_add_local_once(wait, move || {
                    let alone = times == 1 && asked.get() == now;
                    // The second press never gets here: the whole chat takes it and answers the letter.
                    let same = |app: &Rc<App>| alone && Some(state(app)) == before;
                    if let Some(app) = app.upgrade().filter(same) {
                        app.offer_to_keep(seq);
                    }
                });
            });
            place.add_controller(press);
        }
        place.upcast()
    }

    /// Somebody else has sent it. The posts of one's own channel do not count as sent by us.
    pub(crate) fn strange(&self, m: &Message) -> bool {
        !m.outgoing && self.channel().is_none_or(|channel| !channel.mine)
    }

    /// The sets or one's own stickers are not what they were: the panel and the row over the field are filled anew.
    pub(crate) fn sets_changed(self: &Rc<Self>) {
        self.chat.renew_panel();
        self.offer_stickers();
    }

    /// Asks whether to keep somebody's sticker. Of one that is kept already nothing is asked.
    fn offer_to_keep(self: &Rc<Self>, seq: u64) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        self.background(
            move || client.has_sticker(id, seq),
            move |app, has| {
                if app.check(has) == Some(false) && app.current.get() == Some(id) {
                    let (title, yes) = (tr("Add the sticker to yours?"), tr("Add"));
                    let text = tr("It will be in the panel by the field, under “My stickers”.");
                    let look = adw::ResponseAppearance::Suggested;
                    app.ask(title, text, (yes, look), move |app| app.keep_sticker(seq));
                }
            },
        );
    }

    pub(crate) fn keep_sticker(self: &Rc<Self>, seq: u64) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        self.background(
            move || client.add_sticker(id, seq),
            |app, added| {
                if app.check(added).is_some() {
                    app.sets_changed();
                    app.toast(tr("The sticker is among yours"));
                }
            },
        );
    }

    /// One of the single stickers in the panel is taken away by the other button, by holding it or with Delete.
    fn connect_removal(
        self: &Rc<Self>,
        button: &gtk::Button,
        id: u64,
        sent: Rc<impl Fn() + 'static>,
    ) {
        let app = Rc::downgrade(self);
        let ask = Rc::new(move || {
            let Some(app) = app.upgrade() else { return };
            sent();
            let (title, text) =
                (tr("Remove the sticker?"), tr("Stickers sent earlier stay in the chats."));
            app.sure(title, text, tr("Remove"), move |app, client| {
                app.check(client.remove_my_sticker(id));
                app.sets_changed();
            });
        });
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let other = ask.clone();
        click.connect_pressed(move |_, _, _, _| other());
        button.add_controller(click);
        let hold = gtk::GestureLongPress::new();
        // Before the button, which would send it when it is let go.
        hold.set_propagation_phase(gtk::PropagationPhase::Capture);
        let other = ask.clone();
        hold.connect_pressed(move |hold, _, _| {
            hold.set_state(gtk::EventSequenceState::Claimed);
            other();
        });
        button.add_controller(hold);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key != gdk::Key::Delete {
                return glib::Propagation::Proceed;
            }
            ask();
            glib::Propagation::Stop
        });
        button.add_controller(keys);
    }

    /// Those that have come to the screen are drawn and move for a while.
    pub(crate) fn play_stickers(&self) {
        let all = self.chat.stickers.borrow();
        let mut letters: Vec<_> = all.iter().collect();
        letters.sort_by_key(|(seq, _)| std::cmp::Reverse(**seq));
        // One that has left the screen stops before its rounds are over.
        let shown = |stage: &Stage| stage.picture.upgrade().is_some_and(|p| seen(&p));
        let plays = |s: &&Rc<Stage>| s.running.get() && s.rounds.get() > 0 && shown(s);
        let mut moving = all.values().filter(plays).count();
        let mut kept = 0;
        for (_, stage) in letters {
            let Some(picture) = stage.picture.upgrade() else { continue };
            if !seen(&picture) {
                kept += usize::from(stage.now.borrow().is_some());
                if kept > KEPT && !stage.running.get() {
                    stage.now.take();
                    stage.paint();
                }
                continue;
            }
            let may = !stage.foggy.get() && adw::is_animations_enabled(&picture);
            if may && moving < MOST && !stage.played.replace(true) {
                moving += 1;
                stage.run(ROUNDS);
            } else if stage.now.borrow().is_none() && !stage.running.get() {
                stage.run(0);
            }
        }
    }

    /// The page of the panel with stickers, set by set: ours and those the person has added. `sent` comes after a choice.
    pub(crate) fn sticker_board(self: &Rc<Self>, sent: impl Fn() + 'static) -> gtk::Box {
        let sent = Rc::new(sent);
        let all = self.client().and_then(|client| self.check(shelves(&client))).unwrap_or_default();
        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
        let scroll = gtk::ScrolledWindow::builder().child(&column).vexpand(true);
        let scroll = scroll.hscrollbar_policy(gtk::PolicyType::Never).build();
        let tabs = gtk::Box::builder().spacing(2).build();
        let mut stages = Vec::new();
        for shelf in &all {
            let head = self.head(shelf, sent.clone());
            column.append(&head);
            let grid = gtk::Grid::builder().column_homogeneous(true).build();
            for (at, (number, sticker)) in (0..).zip(&shelf.stickers) {
                let place = (shelf.source, *number);
                let (button, stage) = self.sticker_button("sticker", place, sticker, sent.clone());
                if shelf.source == Source::Mine {
                    self.connect_removal(&button, *number, sent.clone());
                }
                grid.attach(&button, at % 4, at / 4, 1, 1);
                stages.push(stage);
            }
            // Two of them are no wider than four.
            for at in (0..4).skip(shelf.stickers.len()) {
                grid.attach(&gtk::Box::default(), at, 0, 1, 1);
            }
            column.append(&grid);
            let (tab, stage) = self.tab(shelf, &scroll, &head);
            tabs.append(&tab);
            stages.push(stage);
        }
        // Drawn when they are looked at for the first time, one after another, the tabs before the rest.
        stages.sort_by_key(|stage| stage.side);
        draw_while_seen(&scroll, stages);
        let tabs = gtk::ScrolledWindow::builder().child(&tabs).hexpand(true);
        let tabs = tabs.vscrollbar_policy(gtk::PolicyType::Never).build();
        let foot = gtk::Box::builder().spacing(4).css_classes(["sets"]).build();
        foot.append(&tabs);
        let deed = |name, icon, spoken, deed: fn(&Rc<Self>)| {
            let button = icon_button(name, icon, spoken);
            button.add_css_class("flat");
            button.set_valign(gtk::Align::Center);
            let (app, sent) = (Rc::downgrade(self), sent.clone());
            button.connect_clicked(move |_| {
                sent();
                app.upgrade().iter().for_each(deed);
            });
            foot.append(&button);
        };
        deed("pack-file", "list-add-symbolic", tr("Add a set from a file"), Self::choose_pack);
        let make = tr("Create a set in the browser");
        deed("pack-make", "document-edit-symbolic", make, |app| {
            let address = MAKER.to_owned();
            app.ask_site(&Link { start: 0, end: 0, address, name: None, own: false });
        });
        let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        page.append(&scroll);
        page.append(&foot);
        page
    }

    /// The name of a set. One that the person has added opens.
    fn head(self: &Rc<Self>, shelf: &Shelf, sent: Rc<impl Fn() + 'static>) -> gtk::Widget {
        let name = gtk::Label::builder().label(called(shelf)).xalign(0.0).hexpand(true);
        let name = name.css_classes(["caption-heading", "dim-label"]).build();
        let Source::Kept(id) = shelf.source else {
            name.set_margin_start(8);
            name.set_margin_top(6);
            return name.upcast();
        };
        let row = gtk::Box::builder().spacing(8).build();
        row.append(&name);
        row.append(&gtk::Image::from_icon_name("view-more-symbolic"));
        let open = gtk::Button::builder().child(&row).name(format!("pack-{id}"));
        let open = open.tooltip_text(tr("Open the set")).css_classes(["flat"]).build();
        let app = Rc::downgrade(self);
        open.connect_clicked(move |_| {
            sent();
            app.upgrade().iter().for_each(|app| app.show_pack(None, move |client| client.set(id)));
        });
        open.upcast()
    }

    /// The first sticker of a set leads to all of it.
    fn tab(
        self: &Rc<Self>,
        shelf: &Shelf,
        scroll: &gtk::ScrolledWindow,
        head: &gtk::Widget,
    ) -> (gtk::Button, Rc<Stage>) {
        let first = shelf.stickers.first().map_or(0, |(number, _)| *number);
        let stage = self.stage(TAB, (shelf.source, first));
        let (mark, name) = (mark(shelf.source), called(shelf));
        let place = stage.place((TAB, TAB), name, &format!("look-tab-{mark}"));
        let tab = gtk::Button::builder().child(&place).name(format!("tab-{mark}"));
        let tab = tab.tooltip_text(name).css_classes(["flat", "one-sticker"]).build();
        tab.update_property(&[Property::Label(name)]);
        let (scroll, head) = (scroll.downgrade(), head.downgrade());
        tab.connect_clicked(move |_| {
            let (Some(scroll), Some(head)) = (scroll.upgrade(), head.upgrade()) else { return };
            let Some(column) = head.parent() else { return };
            if let Some(place) = head.compute_bounds(&column) {
                scroll.vadjustment().set_value(place.y().into());
            }
        });
        (tab, stage)
    }

    fn stage(&self, side: i32, (source, number): (Source, u64)) -> Rc<Stage> {
        let client = self.weak();
        Stage::new(side, move || Moving::at(client.upgrade()?.as_ref(), source, number).ok())
    }

    /// For a picture: it must not hold the database open after the window.
    pub(crate) fn weak(&self) -> Weak<Client> {
        self.client().as_ref().map_or_else(Weak::new, Arc::downgrade)
    }

    /// It moves while the pointer is on it, and a press sends it.
    fn sticker_button(
        self: &Rc<Self>,
        kind: &str,
        (source, number): (Source, u64),
        sticker: &msgr_pack::Sticker,
        sent: Rc<impl Fn() + 'static>,
    ) -> (gtk::Button, Rc<Stage>) {
        let stage = self.stage(SMALL, (source, number));
        let label = spoken(sticker);
        let mark = mark(source);
        let place = stage.place((SMALL, SMALL), &label, &format!("look-{kind}-{mark}-{number}"));
        let button = gtk::Button::builder().child(&place).tooltip_text(&label);
        let button = button.name(format!("{kind}-{mark}-{number}"));
        let button = button.css_classes(["flat", "one-sticker"]).build();
        button.update_property(&[Property::Label(&label)]);
        stage.move_under(&button);
        let app = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            let (Some(client), Some(id)) = (app.client(), app.current.get()) else { return };
            let to = app.quoted.get();
            let done = msgr_stickers::send(&client, id, to, source, number);
            // The emoji it stands for stays in the field if it has not gone.
            if done.is_ok() {
                sent();
            }
            app.answered(done, id, to);
        });
        (button, stage)
    }

    /// One emoji alone in the field brings up the stickers that go with it, and the chosen one goes instead of it.
    pub(crate) fn offer_stickers(self: &Rc<Self>) {
        let (hints, entry) = (&self.chat.hints, &self.chat.entry);
        let text = entry.text();
        // Not even the list of sets is read for anything else.
        let one = self.chat.may_write() && msgr_emoji::find(text.trim()).is_some();
        let all = self.client().filter(|_| one).and_then(|client| shelves(&client).ok());
        let all = all.unwrap_or_default();
        let found = matching(&all, &text);
        hints.set_reveal_child(!found.is_empty());
        // The second press of a double one would send the sticker again while the row goes away.
        hints.set_can_target(!found.is_empty());
        if found.is_empty() {
            return;
        }
        let row = gtk::Box::builder().margin_start(12).margin_end(12).build();
        let entry = entry.downgrade();
        let sent = Rc::new(move || {
            if let Some(entry) = entry.upgrade() {
                entry.set_text("");
                entry.grab_focus();
            }
        });
        for (source, number, sticker) in found {
            let place = (source, number);
            let (button, stage) = self.sticker_button("hint", place, sticker, sent.clone());
            button.connect_map(move |_| stage.run(0));
            row.append(&button);
        }
        let scroll = gtk::ScrolledWindow::builder().child(&row).css_classes(["comes"]);
        let scroll = scroll.vscrollbar_policy(gtk::PolicyType::Never).build();
        hints.set_child(Some(&scroll));
    }

    pub(crate) fn choose_sticker(self: &Rc<Self>) {
        let (Some(id), to) = (self.current.get(), self.quoted.get()) else { return };
        let files = gtk::FileDialog::builder().title(tr("Sticker from a picture"));
        let files = files.default_filter(&files::pictures()).build();
        self.pick(&files, false, move |app, file| {
            if let Some(path) = file.path().filter(|_| app.current.get() == Some(id)) {
                app.make_sticker(move || Ok(prepare(&read_most(&path, MAX_PICTURE)?)?), id, to);
            }
        });
    }

    /// Shows what the others will see before it is sent.
    pub(crate) fn make_sticker(
        self: &Rc<Self>,
        make: impl FnOnce() -> Result<(Vec<u8>, Shape), ClientError> + Send + 'static,
        id: u32,
        to: Option<u64>,
    ) {
        let (window, body) = dialog("own-sticker", tr("Sticker from a picture"));
        let stand = gtk::Box::builder().height_request(SIDE).halign(gtk::Align::Center).build();
        let wait = gtk::Spinner::builder().spinning(true).width_request(32).build();
        stand.append(&wait);
        body.append(&stand);
        let send = main_button(&window, "sticker-send", tr("Send"));
        send.set_sensitive(false);
        body.append(&send);
        window.present(Some(&self.window));
        let window = window.downgrade();
        self.background(make, move |app, made| {
            // Closed while it was being made: nobody wants it. But the whole window may only be hidden.
            let open = |w: &adw::Dialog| w.parent().is_some() && !w.has_css_class(GOING);
            let Some(window) = window.upgrade().filter(open) else { return };
            if made.is_err() {
                // First: the error would be written into what is about to close.
                put_away(&window);
            }
            let Some((file, shape)) = app.check(made) else { return };
            let file = Arc::new(file);
            let raw = file.clone();
            let stage = Stage::new(SIDE, move || {
                Player::open(raw.to_vec(), shape, true).map(Moving::Theirs)
            });
            let place = stage.place(room(shape.width, shape.height), tr("Sticker"), "sticker-made");
            let moves = shape.ms > 0 && adw::is_animations_enabled(&place);
            place.connect_map(move |_| stage.run(if moves { u32::MAX } else { 0 }));
            stand.remove(&wait);
            stand.append(&place);
            let (app, window) = (Rc::downgrade(app), window.downgrade());
            send.connect_clicked(move |send| {
                let Some(app) = app.upgrade() else { return };
                // A dialog that is going away still takes presses.
                send.set_sensitive(false);
                window.upgrade().iter().for_each(put_away);
                let Some(client) = app.client() else { return };
                let file = file.clone();
                let work = move || client.answer_media(id, to, file.to_vec(), shape.into(), false);
                app.sends(work, move |app, done| app.answered(done, id, to));
            });
            send.set_sensitive(true);
        });
    }
}
