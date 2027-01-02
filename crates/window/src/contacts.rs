//! The left column: the chats, and what floats over them. It is either wide or shows only the photos.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::{gdk, gio, glib};
use msgr_core::channels::ChannelView;
use msgr_core::client::{Client, ClientError, ContactView, Status};
use msgr_core::groups::GroupView;
use msgr_core::model::{Body, Face, Message, Standing};
use msgr_net::net::State;

use crate::chat::{event, gist};
use crate::link::{online, seeking, short};
use crate::menu::{choices, choices_button, offer};
use crate::signs::{Beacon, tumbleweed};
use crate::tr::{fill, tr};
use crate::{App, channels, focus_in_place, groups, icon_button, leave_corner, put_away};

const WIDE: f64 = 300.0;
const NARROW: f64 = 92.0;

/// What kind of chat it is.
#[derive(Clone, Copy, PartialEq)]
enum Sort {
    /// Whether the person is online.
    Person(bool),
    Group,
    Channel,
}

/// Everything a row shows: one that looks the same is not drawn anew.
#[derive(Clone, PartialEq)]
struct Look {
    id: u32,
    sort: Sort,
    name: String,
    photo: Option<Face>,
    /// Whether the photo has been read already.
    face: bool,
    /// There are stories, and whether some of them are new.
    ring: Option<bool>,
    gist: String,
    unread: u32,
    pinned: bool,
    hidden: bool,
}

/// The name, the icon, the words and what happens.
type Deed = (&'static str, &'static str, &'static str, fn(&Rc<App>, u32));

pub struct Contacts {
    pub page: adw::NavigationPage,
    pub list: gtk::ListBox,
    /// The rows in the order they stand.
    rows: RefCell<Vec<(Look, gtk::ListBoxRow)>>,
    /// The last letter of every chat in one line. Read anew only when something happens there: with hundreds of chats all of
    /// them at every step of a file on its way would make the window stumble.
    gists: RefCell<HashMap<u32, Option<String>>>,
    scroll: gtk::ScrolledWindow,
    /// What the right button opens over a chat, and the chat.
    pub menu: gtk::Popover,
    fold: gtk::Button,
    /// The room for the buttons of the window where a Mac has them beside what is written from the right.
    corner: Option<gtk::WindowControls>,
    /// The buttons in a line while there is room, and one under another without it.
    top: gtk::Stack,
    banner: adw::Banner,
    /// What stands there without a single chat.
    empty: gtk::Stack,
    /// Only the photos are shown.
    pub narrow: Cell<bool>,
    way: RefCell<Option<adw::TimedAnimation>>,
    pub(crate) new: gtk::MenuButton,
    pub link: Link,
}

/// The way to Tor beside the round button: nothing once it has been found. In words it stands in the settings.
pub struct Link {
    all: gtk::Revealer,
    button: gtk::Button,
    beacon: Beacon,
}

fn tool(name: &str, icon: &str, label: &str, action: &str) -> gtk::Button {
    let button = icon_button(name, icon, label);
    button.set_action_name(Some(action));
    button.add_css_class("flat");
    button.set_halign(gtk::Align::Center);
    button
}

/// Search and settings.
fn tools(end: &str) -> [gtk::Button; 2] {
    [
        ("find", "edit-find-symbolic", tr("Search all chats"), "win.find"),
        ("settings", "preferences-system-symbolic", tr("Settings"), "win.settings"),
    ]
    .map(|(name, icon, label, action)| tool(&format!("{name}{end}"), icon, label, action))
}

impl Link {
    fn new() -> Self {
        let beacon = Beacon::new(36);
        let button = gtk::Button::builder().name("connection").child(&beacon.area);
        let button = button.css_classes(["afloat", "link"]).action_name("win.connection").build();
        let all = gtk::Revealer::builder().child(&button).valign(gtk::Align::End);
        let all = all.transition_type(gtk::RevealerTransitionType::Crossfade);
        let all = all.transition_duration(450).overflow(gtk::Overflow::Visible).build();
        Self { all, button, beacon }
    }

    pub fn show(&self, s: &Status) {
        let text = short(s);
        self.beacon.show(seeking(s), online(s));
        self.button.set_tooltip_text(Some(text));
        self.button.update_property(&[Property::Label(text)]);
        self.all.set_reveal_child(!online(s));
        // A faded one is still there, and would take the press from the chat under it.
        self.all.set_can_target(!online(s));
    }
}

impl Contacts {
    pub fn new() -> Self {
        let add = [
            ("win.invite", "contact-new-symbolic", tr("Invite…")),
            ("win.join", "insert-link-symbolic", tr("Open a link or QR code…")),
            ("win.group", "system-users-symbolic", tr("New group…")),
            ("win.channel", "application-rss+xml-symbolic", tr("New channel…")),
            ("win.stories", "starred-symbolic", tr("Stories…")),
        ];
        let new = choices_button("list-add-symbolic", tr("New contact, group or channel"), &add);
        new.set_widget_name("add");
        new.set_direction(gtk::ArrowType::Up);
        new.set_css_classes(&["afloat", "add"]);
        new.set_valign(gtk::Align::End);
        new.set_halign(gtk::Align::End);

        let header = adw::HeaderBar::builder().show_title(false).build();
        let icon = "sidebar-show-symbolic";
        let fold = tool("fold", icon, tr("Show only photos"), "win.fold");
        header.pack_start(&fold);
        let corner = leave_corner(&header);
        tools("").iter().rev().for_each(|button| header.pack_end(button));
        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4);
        let column = column.margin_top(7).margin_bottom(7).build();
        column.append(&tool("fold-small", icon, tr("Show names and messages"), "win.fold"));
        tools("-small").iter().for_each(|button| column.append(button));
        let strip = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // The window is moved by it like by any header.
        strip.append(&gtk::WindowHandle::builder().child(&column).build());
        let line = gtk::Separator::new(gtk::Orientation::Horizontal);
        line.set_margin_start(20);
        line.set_margin_end(20);
        strip.append(&line);
        let top = gtk::Stack::builder().hhomogeneous(false).vhomogeneous(false);
        let top = top.transition_type(gtk::StackTransitionType::Crossfade).transition_duration(260);
        let top = top.interpolate_size(true).build();
        top.add_named(&header, Some("wide"));
        top.add_named(&strip, Some("narrow"));

        let banner = adw::Banner::builder()
            .title(tr("The Tor network cannot be reached. Bridges may help"))
            .button_label(tr("Bridges…"))
            .action_name("win.network")
            .build();
        let nobody = tr("Nobody yet. Invite your first contact");
        let words = gtk::Label::builder().label(nobody).wrap(true).margin_top(24);
        let words = words.css_classes(["dim-label"]).build();
        let empty = gtk::Stack::builder().hhomogeneous(false).vhomogeneous(false);
        let empty = empty.transition_type(gtk::StackTransitionType::Crossfade).build();
        empty.add_named(&words, Some("wide"));
        // The narrow column has no room for words.
        empty.add_named(&tumbleweed(nobody), Some("narrow"));
        let list = gtk::ListBox::builder().name("contacts").css_classes(["navigation-sidebar"]);
        // The last chat can be pulled up from under the round button.
        let list = list.margin_bottom(84).build();
        list.set_placeholder(Some(&empty));
        // On the way from wide to narrow the rows are cut off, not squeezed.
        let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true);
        let scroll = scroll.hscrollbar_policy(gtk::PolicyType::External).build();
        let menu = choices();
        menu.set_parent(&scroll);
        let last = menu.clone();
        scroll.connect_destroy(move |_| last.unparent());

        let link = Link::new();
        let over = gtk::Overlay::builder().child(&scroll).build();
        over.add_overlay(&link.all);
        over.add_overlay(&new);
        let view = adw::ToolbarView::builder().content(&over).build();
        view.add_top_bar(&top);
        view.add_top_bar(&banner);
        let page = adw::NavigationPage::new(&view, tr("Contacts"));
        Self {
            page,
            list,
            rows: RefCell::default(),
            gists: RefCell::default(),
            scroll,
            menu,
            fold,
            corner,
            top,
            banner,
            empty,
            narrow: Cell::default(),
            way: RefCell::default(),
            new,
            link,
        }
    }

    /// Something has happened: in this chat, or it is not known where.
    pub fn forget(&self, chat: Option<u32>) {
        match chat {
            Some(id) => drop(self.gists.borrow_mut().remove(&id)),
            None => drop(self.gists.take()),
        }
    }

    fn gist(&self, client: &Client, chat: u32, name: &str, author: bool) -> Option<String> {
        if let Some(known) = self.gists.borrow().get(&chat) {
            return known.clone();
        }
        // What could not be read is asked for again the next time.
        let m = client.messages(chat, 1).ok()?.pop();
        let text = m.map(|m| last(&m, name, author));
        self.gists.borrow_mut().insert(chat, text.clone());
        text
    }

    pub fn clear(&self) {
        self.menu.popdown();
        self.rows.take();
        self.gists.take();
        self.list.remove_all();
    }
}

/// A round sign at the lower right of the photo.
fn sign(sort: Sort) -> gtk::Widget {
    let place = |w: &gtk::Widget| {
        w.set_halign(gtk::Align::End);
        w.set_valign(gtk::Align::End);
    };
    let sign: gtk::Widget = match sort {
        Sort::Person(online) => {
            let dot = gtk::Box::builder().css_classes(["dot"]).build();
            if online {
                dot.add_css_class("online");
            }
            dot.upcast()
        }
        Sort::Group | Sort::Channel => {
            let icon = if sort == Sort::Group {
                "system-users-symbolic"
            } else {
                "application-rss+xml-symbolic"
            };
            let badge = gtk::Image::builder().icon_name(icon).pixel_size(10);
            badge.css_classes(["badge"]).build().upcast()
        }
    };
    place(&sign);
    sign
}

fn count(unread: u32, classes: &[&str]) -> gtk::Label {
    let text = if unread > 99 { "99+".into() } else { unread.to_string() };
    gtk::Label::builder().label(text).css_classes(classes.to_vec()).visible(unread > 0).build()
}

/// What a row says to those who do not see it.
fn spoken(look: &Look) -> String {
    let state = match look.sort {
        Sort::Person(true) => tr("Online"),
        Sort::Person(false) => tr("Offline"),
        Sort::Group => tr("Group"),
        Sort::Channel => tr("Channel"),
    };
    let unread = (look.unread > 0)
        .then(|| fill(tr("Unread: {count}"), &[("count", &look.unread.to_string())]));
    let marks = [(look.pinned, tr("Pinned")), (look.hidden, tr("Hidden chat"))];
    let marks = marks.into_iter().filter(|(on, _)| *on).map(|(_, words)| words.to_owned());
    let all = [look.name.clone(), state.into()].into_iter().chain(marks).chain(unread);
    let gist = Some(look.gist.clone()).filter(|text| !text.is_empty());
    all.chain(gist).collect::<Vec<_>>().join(", ")
}

/// How a contact stands: what matters more than the last letter.
fn trouble(c: &ContactView) -> Option<&'static str> {
    if c.expired {
        Some(tr("The invitation has expired"))
    } else if !c.confirmed {
        Some(tr("Waiting for a reply"))
    } else {
        None
    }
}

/// The last letter in one line.
fn last(m: &Message, name: &str, author: bool) -> String {
    if let Some(text) = event(m, name) {
        return text;
    }
    // Its time runs from the moment it is read in the chat, and it must not stay here after that.
    let text = if m.fading.is_some() {
        tr("Disappearing message").into()
    } else if let Body::Media { once: true, .. } = m.body {
        format!("{} · {}", gist(&m.body), tr("to be seen once"))
    } else {
        gist(&m.body)
    };
    let who = m.from.as_ref().map(|(_, name)| name.as_str());
    let who = if m.outgoing { Some(tr("You")) } else { who }.filter(|_| author);
    who.map_or(text.clone(), |who| format!("{who}: {text}"))
}

impl App {
    pub(crate) fn connect_contacts(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        self.contacts.list.connect_row_activated(move |_, row| {
            let Some(app) = app.upgrade() else { return };
            let id = chat_of(row);
            app.select(id);
            // A draft that cannot be saved keeps the former chat open.
            if app.current.get() == id {
                app.ask_accept();
            }
        });
        self.connect_chat_menu();
        self.connect_dialogs();
        self.contacts.narrow.set(self.settings.borrow().narrow);
        self.show_width(false);
        let folded = self.act(|app| app.show_width(false));
        self.split.connect_collapsed_notify(move |_| folded());
    }

    /// The left column takes its other width.
    pub(crate) fn fold(self: &Rc<Self>) {
        // There is only one column now, and it takes the whole window.
        if self.split.is_collapsed() {
            return;
        }
        let narrow = !self.contacts.narrow.get();
        self.contacts.narrow.set(narrow);
        self.change_settings(|s| s.narrow = narrow);
        self.show_width(true);
    }

    /// Whether only the photos are on the screen.
    fn tight(&self) -> bool {
        self.contacts.narrow.get() && !self.split.is_collapsed()
    }

    fn show_width(self: &Rc<Self>, slowly: bool) {
        let (tight, side) = (self.tight(), &self.contacts);
        side.fold.set_visible(!self.split.is_collapsed());
        side.top.set_visible_child_name(if tight { "narrow" } else { "wide" });
        if tight {
            // Even folded away it asks for the width of its words.
            side.banner.set_visible(false);
        }
        // Where a system has the buttons of the window on the left, the narrow column has no room for them.
        let moved = tight && side.corner.is_none() && !self.chat.controls.is_empty();
        self.chat.controls.set_visible(moved);
        // Beside an open chat they lie over the chat.
        side.corner.iter().for_each(|corner| corner.set_visible(self.split.is_collapsed()));
        let to = if tight { NARROW } else { WIDE };
        let from = self.split.max_sidebar_width();
        if !tight {
            self.show_rows_tight();
        }
        if let Some(before) = side.way.take() {
            before.pause();
        }
        if !slowly || !adw::is_animations_enabled(&self.split) {
            self.split.set_min_sidebar_width(to);
            self.split.set_max_sidebar_width(to);
            return self.show_rows_tight();
        }
        let split = self.split.downgrade();
        let target = adw::CallbackAnimationTarget::new(move |now| {
            let Some(split) = split.upgrade() else { return };
            // In this order the least is never above the most.
            if now < split.min_sidebar_width() {
                split.set_min_sidebar_width(now);
                split.set_max_sidebar_width(now);
            } else {
                split.set_max_sidebar_width(now);
                split.set_min_sidebar_width(now);
            }
        });
        let way = adw::TimedAnimation::new(&self.split, from, to, 260, target);
        let act = self.act(Self::show_rows_tight);
        way.connect_done(move |_| act());
        way.play();
        side.way.replace(Some(way));
    }

    /// What of the rows there is room for.
    fn show_rows_tight(self: &Rc<Self>) {
        let (tight, side) = (self.tight(), &self.contacts);
        for (look, row) in side.rows.borrow().iter() {
            show_tight(look, row, tight);
        }
        for (widget, class) in
            [(side.list.upcast_ref::<gtk::Widget>(), "slim"), (side.new.upcast_ref(), "small")]
        {
            if tight {
                widget.add_css_class(class);
            } else {
                widget.remove_css_class(class);
            }
        }
        side.empty.set_visible_child_name(if tight { "narrow" } else { "wide" });
        let place = if tight { gtk::Align::Center } else { gtk::Align::End };
        side.new.set_halign(place);
        side.link.all.set_halign(place);
        // One above another, or side by side.
        side.link.all.set_margin_bottom(if tight { 72 } else { 18 });
        side.link.all.set_margin_end(if tight { 0 } else { 78 });
        side.list.set_margin_bottom(if tight { 132 } else { 84 });
        self.show_banner();
    }

    fn show_banner(&self) {
        let blocked = self.client().is_some_and(|client| client.status().net == State::Blocked);
        self.contacts.banner.set_visible(!self.tight());
        self.contacts.banner.set_revealed(blocked && !self.tight());
    }

    pub(crate) fn show_contacts(self: &Rc<Self>) {
        self.check(self.draw_contacts());
    }

    pub(crate) fn draw_contacts(self: &Rc<Self>) -> Result<(), ClientError> {
        let Some(client) = self.client() else { return Ok(()) };
        let (all, groups, channels) = (client.contacts()?, client.groups()?, client.channels()?);
        // The leader may take the invitation back while the person thinks it over.
        let waits = |id| groups.iter().any(|g| g.id == id && g.standing == Standing::Invited);
        // On its own line: closing a dialog calls back, and the cell must be free by then.
        let gone = self.invited.borrow_mut().take_if(|(id, _)| !waits(*id));
        if let Some((_, dialog)) = gone {
            put_away(&dialog);
        }
        let stories = client.stories().unwrap_or_default();
        self.trim_faces(&client, &all, &stories);
        let (none, side) = (|| tr("No messages yet").to_owned(), &self.contacts);
        let people = all.iter().map(|c| {
            let of = || stories.iter().filter(|s| s.contact == c.id);
            let gist =
                trouble(c).map(Into::into).or_else(|| side.gist(&client, c.id, &c.name, true));
            Look {
                id: c.id,
                sort: Sort::Person(c.online),
                name: c.name.clone(),
                photo: c.photo,
                face: c.photo.is_some_and(|f| self.face(f.blob).is_some()),
                ring: of().next().map(|_| of().any(|s| !s.seen)),
                gist: gist.unwrap_or_else(none),
                unread: c.unread,
                pinned: c.pinned,
                hidden: c.hidden,
            }
        });
        let plain = |id, sort, name: &str, gist, unread, (pinned, hidden)| Look {
            id,
            sort,
            name: name.to_owned(),
            photo: None,
            face: false,
            ring: None,
            gist,
            unread,
            pinned,
            hidden,
        };
        let crowds = groups.iter().map(|g: &GroupView| {
            let gist = groups::trouble(g).map(Into::into);
            let gist =
                gist.or_else(|| (g.standing != Standing::Member).then(|| groups::standing(g)));
            let gist = gist.or_else(|| side.gist(&client, g.id, &g.name, true));
            let marks = (g.pinned, g.hidden);
            plain(g.id, Sort::Group, &g.name, gist.unwrap_or_else(none), g.unread, marks)
        });
        let feeds = channels.iter().map(|c: &ChannelView| {
            let lost = c.broken || c.name.is_empty();
            let gist =
                Some(()).filter(|()| !lost).and_then(|()| side.gist(&client, c.id, &c.name, false));
            let gist = gist.unwrap_or_else(|| channels::standing(c).into());
            let marks = (c.pinned, c.hidden);
            plain(c.id, Sort::Channel, channels::title(c), gist, c.unread, marks)
        });
        let mut looks: Vec<_> = people.chain(crowds).chain(feeds).collect();
        // Pinned ones go first, the order of the rest is the same.
        looks.sort_by_key(|look| !look.pinned);
        // What is hidden by now must not stay in memory either.
        side.gists.borrow_mut().retain(|id, _| looks.iter().any(|look| look.id == *id));
        self.show_rows(looks);
        self.show_title(&all, &groups, &channels);
        self.show_members();
        let mut here = all.iter().map(|c| c.id).chain(groups.iter().map(|g| g.id));
        if let Some(id) = self.current.get()
            && !here.any(|other| other == id)
            && !channels.iter().any(|c| c.id == id)
        {
            self.chat_gone(id);
        }
        Ok(())
    }

    /// Only the rows that look different are drawn anew: the others keep the pointer and the keyboard.
    fn show_rows(self: &Rc<Self>, looks: Vec<Look>) {
        let (side, tight) = (&self.contacts, self.tight());
        let mut before = side.rows.take();
        let same = |now: &Look, (old, _): &(Look, gtk::ListBoxRow)| now == old;
        // The keyboard stays with its chat when the row is drawn anew.
        let focus = gtk::prelude::GtkWindowExt::focus(&self.window);
        let focus = before.iter().find(|(look, row)| {
            focus.as_ref().is_some_and(|f| f == row || f.is_ancestor(row))
                && !looks.iter().any(|now| now == look)
        });
        let focus = focus.map(|(look, _)| look.id);
        if focus.is_some() {
            gtk::prelude::GtkWindowExt::set_focus(&self.window, gtk::Widget::NONE);
        }
        before.retain(|row| {
            let stays = looks.iter().any(|look| same(look, row));
            if !stays {
                side.list.remove(&row.1);
            }
            stays
        });
        let mut rows = Vec::with_capacity(looks.len());
        for (at, look) in (0i32..).zip(looks) {
            let old = before.iter().position(|row| same(&look, row));
            let row = old.map_or_else(|| self.row(&look), |i| before.remove(i).1);
            if row.index() != at {
                if row.parent().is_some() {
                    side.list.remove(&row);
                }
                side.list.insert(&row, at);
            }
            show_tight(&look, &row, tight);
            if self.current.get() == Some(look.id) {
                side.list.select_row(Some(&row));
            }
            if focus == Some(look.id) {
                focus_in_place(&row);
            }
            rows.push((look, row));
        }
        if self.current.get().is_none() {
            side.list.unselect_all();
        }
        side.rows.replace(rows);
    }

    /// A chat: its photo with a sign, the name, the last letter and how many are unread. Names and letters come from people:
    /// markup in them is not parsed.
    fn row(self: &Rc<Self>, look: &Look) -> gtk::ListBoxRow {
        let photo = gtk::Overlay::builder().valign(gtk::Align::Center);
        let photo = photo.halign(gtk::Align::Center).build();
        photo.set_child(Some(&self.ring(look.id, &look.name, look.photo, look.ring)));
        photo.set_size_request(46, 46);
        photo.add_overlay(&sign(look.sort));
        let small = count(look.unread, &["unread", "small"]);
        small.set_halign(gtk::Align::End);
        small.set_valign(gtk::Align::Start);
        photo.add_overlay(&small);

        let name = gtk::Label::builder().label(&look.name).xalign(0.0).hexpand(true);
        let name = name.ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build();
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        head.append(&name);
        for (on, icon) in
            [(look.hidden, "view-conceal-symbolic"), (look.pinned, "view-pin-symbolic")]
        {
            let icon = gtk::Image::builder().icon_name(icon).pixel_size(12).visible(on);
            head.append(&icon.css_classes(["dim-label"]).build());
        }
        let gist = gtk::Label::builder().label(&look.gist).xalign(0.0).hexpand(true);
        let gist = gist.ellipsize(gtk::pango::EllipsizeMode::End).single_line_mode(true);
        let gist = gist.css_classes(["caption", "dim-label"]).build();
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        foot.append(&gist);
        foot.append(&count(look.unread, &["unread"]));
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2);
        let words = words.valign(gtk::Align::Center).hexpand(true).build();
        words.append(&head);
        words.append(&foot);

        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        line.append(&photo);
        line.append(&words);
        let row = gtk::ListBoxRow::builder().name(format!("contact-{}", look.id)).child(&line);
        let row = row.css_classes(["chat"]).build();
        row.update_property(&[Property::Label(&spoken(look))]);
        row
    }

    // --- the menu of a chat ---

    fn connect_chat_menu(self: &Rc<Self>) {
        let list = &self.contacts.list;
        let open = |app: &Rc<App>, x: f64, y: f64| {
            let row = app.contacts.list.row_at_y(y as i32);
            if let Some(row) = &row {
                app.chat_menu(row, Some((x, y)));
            }
            row.is_some()
        };
        // Before the row gets the press: it would open the chat.
        let click = gtk::GestureClick::builder().button(0).build();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = Rc::downgrade(self);
        click.connect_pressed(move |click, _, x, y| {
            let menu = click.current_event().is_some_and(|e| e.triggers_context_menu());
            if menu && app.upgrade().is_some_and(|app| open(&app, x, y)) {
                click.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        list.add_controller(click);
        let hold = gtk::GestureLongPress::builder().touch_only(true).build();
        hold.set_propagation_phase(gtk::PropagationPhase::Capture);
        let app = Rc::downgrade(self);
        hold.connect_pressed(move |hold, x, y| {
            if app.upgrade().is_some_and(|app| open(&app, x, y)) {
                hold.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        list.add_controller(hold);
        let keys = gtk::EventControllerKey::new();
        let app = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, held| {
            let menu = key == gdk::Key::Menu
                || key == gdk::Key::F10 && held.contains(gdk::ModifierType::SHIFT_MASK);
            let app = app.upgrade().filter(|_| menu);
            let row = app.as_ref().and_then(|app| {
                let row = gtk::prelude::GtkWindowExt::focus(&app.window)?;
                row.ancestor(gtk::ListBoxRow::static_type()).and_downcast::<gtk::ListBoxRow>()
            });
            let (Some(app), Some(row)) = (app, row) else { return glib::Propagation::Proceed };
            app.chat_menu(&row, None);
            glib::Propagation::Stop
        });
        list.add_controller(keys);
    }

    /// Whether a chat is pinned, and whether it is hidden.
    pub(crate) fn marks(&self, id: u32) -> Option<(bool, bool)> {
        let rows = self.contacts.rows.borrow();
        rows.iter().find(|(look, _)| look.id == id).map(|(look, _)| (look.pinned, look.hidden))
    }

    /// What can be done with a whole chat.
    fn deeds(&self, id: u32) -> Option<Vec<Deed>> {
        let (pinned, hidden) = self.marks(id)?;
        let rows = self.contacts.rows.borrow();
        let sort = rows.iter().find(|(look, _)| look.id == id)?.0.sort;
        let pin = if pinned { tr("Unpin") } else { tr("Pin") };
        let (eye, hide) = if hidden {
            ("view-reveal-symbolic", tr("Stop hiding"))
        } else {
            ("view-conceal-symbolic", tr("Hide…"))
        };
        let delete = match sort {
            Sort::Person(_) => tr("Delete contact…"),
            Sort::Group => tr("Delete group…"),
            Sort::Channel => tr("Delete channel…"),
        };
        let mut all: Vec<Deed> = vec![
            ("chat.pin", "view-pin-symbolic", pin, App::toggle_pin),
            ("chat.hide", eye, hide, App::ask_hide),
        ];
        if let Some(on) = self.blocked(id) {
            let words = if on { tr("Unblock") } else { tr("Block") };
            all.push(("chat.block", "action-unavailable-symbolic", words, App::ask_block));
        }
        if !self.own_channel(id) {
            let words = tr("Report");
            all.push(("chat.report", "dialog-warning-symbolic", words, |app, _| app.report()));
        }
        all.push(("chat.delete", "user-trash-symbolic", delete, App::ask_delete));
        Some(all)
    }

    /// The same as rows at the foot of the page of a chat. Drawn anew only when they change.
    pub(crate) fn draw_deeds(self: &Rc<Self>, place: &gtk::Box, id: u32) {
        let Some(deeds) = self.deeds(id) else { return };
        let now = deeds.iter().map(|(_, _, words, _)| *words).collect::<String>();
        if place.widget_name() == now {
            return;
        }
        place.set_widget_name(&now);
        // Pressed with the keyboard, it stays under it.
        let focus = place.root().and_then(|root| root.focus());
        let focus = focus.filter(|f| f.is_ancestor(place)).map(|f| f.widget_name());
        while let Some(old) = place.first_child() {
            place.remove(&old);
        }
        let (group, mut rows) = (adw::PreferencesGroup::new(), Vec::new());
        for (name, icon, words, run) in deeds {
            let row = adw::ActionRow::builder().name(name).title(words).activatable(true).build();
            row.add_prefix(&gtk::Image::from_icon_name(icon));
            if name == "chat.delete" {
                row.add_css_class("error");
            }
            let app = Rc::downgrade(self);
            row.connect_activated(move |row| {
                let Some(app) = app.upgrade() else { return };
                // The page speaks of a chat that may be gone after the answer.
                let page = row.ancestor(adw::Dialog::static_type()).and_downcast::<adw::Dialog>();
                if name != "chat.pin" {
                    page.iter().for_each(put_away);
                }
                run(&app, id);
            });
            group.add(&row);
            rows.push(row);
        }
        place.append(&group);
        let pressed = rows.iter().filter(|row| focus.as_ref() == Some(&row.widget_name()));
        pressed.for_each(focus_in_place);
    }

    pub(crate) fn chat_menu(self: &Rc<Self>, row: &gtk::ListBoxRow, at: Option<(f64, f64)>) {
        let Some(id) = chat_of(row) else { return };
        let Some(deeds) = self.deeds(id) else { return };
        let actions = gio::SimpleActionGroup::new();
        for (name, _, _, run) in deeds.iter().copied() {
            let action = gio::SimpleAction::new(name.trim_start_matches("chat."), None);
            let act = self.act(move |app| run(app, id));
            action.connect_activate(move |_, _| act());
            actions.add_action(&action);
        }
        let side = &self.contacts;
        let lines: Vec<_> =
            deeds.iter().map(|(name, icon, words, _)| (*name, *icon, *words)).collect();
        offer(&side.menu, &lines);
        side.menu.insert_action_group("chat", Some(&actions));
        let (from, place): (&gtk::Widget, _) = match at {
            Some(place) => (side.list.upcast_ref(), place),
            None => (row.upcast_ref(), (f64::from(row.width()) / 2.0, f64::from(row.height()))),
        };
        point(&side.menu, &side.scroll, from, place);
    }

    pub(crate) fn show_status(&self) {
        let Some(client) = self.client() else { return };
        self.contacts.link.show(&client.status());
        self.show_banner();
        self.show_link_page();
    }
}

/// Opens a menu over a point of something inside `frame`. The point may be out of sight, and GTK closes a menu at once if
/// there is no room for it.
pub(crate) fn point(
    menu: &gtk::Popover,
    frame: &gtk::ScrolledWindow,
    from: &gtk::Widget,
    (x, y): (f64, f64),
) {
    let place = gtk::graphene::Point::new(x as f32, y as f32);
    if let Some(to) = from.compute_point(frame, &place) {
        let x = (to.x() as i32).min(frame.width() - 1).max(0);
        let y = (to.y() as i32).min(frame.height() - 1).max(0);
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, 1)));
    }
    menu.popup();
}

fn chat_of(row: &gtk::ListBoxRow) -> Option<u32> {
    row.widget_name().strip_prefix("contact-")?.parse().ok()
}

fn show_tight(look: &Look, row: &gtk::ListBoxRow, tight: bool) {
    let Some(line) = row.child() else { return };
    if let Some(words) = line.last_child() {
        words.set_visible(!tight);
    }
    // Over the photo there is a number only where there is none beside it.
    if let Some(number) = line.first_child().and_then(|photo| photo.last_child()) {
        number.set_visible(tight && look.unread > 0);
    }
    let name = tight.then_some(look.name.as_str());
    // As plain text: a tooltip parses markup only when it is told to.
    row.set_tooltip_text(name);
    line.set_halign(if tight { gtk::Align::Center } else { gtk::Align::Fill });
}
