//! The left column: contacts, menu and the state of the connection.

use std::rc::Rc;

use adw::prelude::*;
use gtk::gio;
use msgr_core::channels::ChannelView;
use msgr_core::client::ContactView;
use msgr_core::groups::GroupView;
use msgr_core::model::Standing;
use msgr_net::net::State;

use crate::link::{Corner, online, words};
use crate::tr::{fill, tr};
use crate::{App, channels, groups, icon_button, menu_button, put_away};

pub struct Contacts {
    pub page: adw::NavigationPage,
    list: gtk::ListBox,
    banner: adw::Banner,
    state: gtk::Label,
    corner: Corner,
}

impl Contacts {
    pub fn new() -> Self {
        let add = gio::Menu::new();
        add.append(Some(tr("Invite…")), Some("win.invite"));
        add.append(Some(tr("Open a link or QR code…")), Some("win.join"));
        add.append(Some(tr("New group…")), Some("win.group"));
        add.append(Some(tr("New channel…")), Some("win.channel"));
        add.append(Some(tr("New story…")), Some("win.stories"));
        let menu = gio::Menu::new();
        menu.append(Some(tr("Search all chats…")), Some("win.find"));
        menu.append(Some(tr("Stories…")), Some("win.stories"));
        menu.append(Some(tr("Your profile…")), Some("win.profile"));
        menu.append(Some(tr("Without internet…")), Some("win.offline"));
        menu.append(Some(tr("Network…")), Some("win.network"));
        menu.append(Some(tr("Recovery words…")), Some("win.words"));
        menu.append(Some(tr("Backup…")), Some("win.backup"));
        menu.append(Some(tr("Change password…")), Some("win.password"));
        menu.append(Some(tr("Duress password…")), Some("win.duress"));
        menu.append(Some(tr("Settings…")), Some("win.settings"));
        menu.append(Some(tr("Lock")), Some("win.lock"));
        let header = adw::HeaderBar::new();
        let label = tr("New contact, group or channel");
        let new = menu_button("list-add-symbolic", label, &add);
        header.pack_start(&new);
        header.pack_end(&menu_button("open-menu-symbolic", tr("Menu"), &menu));
        let corner = Corner::new();
        header.pack_end(&corner.button);
        let label = tr("Search all chats");
        let find = icon_button("find", "edit-find-symbolic", label);
        find.set_action_name(Some("win.find"));
        header.pack_end(&find);

        let banner = adw::Banner::builder()
            .title(tr("The Tor network cannot be reached. Bridges may help"))
            .button_label(tr("Bridges…"))
            .action_name("win.network")
            .build();
        let empty = gtk::Label::builder()
            .label(tr("Nobody yet. Invite your first contact"))
            .wrap(true)
            .margin_top(24)
            .css_classes(["dim-label"])
            .build();
        let list = gtk::ListBox::builder().name("contacts").css_classes(["navigation-sidebar"]);
        let list = list.build();
        list.set_placeholder(Some(&empty));

        let state = gtk::Label::builder()
            .name("state")
            .xalign(0.0)
            .wrap(true)
            .hexpand(true)
            .css_classes(["caption"])
            .accessible_role(gtk::AccessibleRole::Status)
            .build();
        let bar = gtk::Box::builder().spacing(8).margin_start(12).margin_end(12).margin_top(6);
        let bar = bar.margin_bottom(6).build();
        bar.append(&state);
        let view = adw::ToolbarView::builder()
            .content(&gtk::ScrolledWindow::builder().child(&list).vexpand(true).build())
            .build();
        view.add_top_bar(&header);
        view.add_top_bar(&banner);
        view.add_bottom_bar(&bar);
        let page = adw::NavigationPage::new(&view, tr("Contacts"));
        Self { page, list, banner, state, corner }
    }

    pub fn clear(&self) {
        self.list.remove_all();
    }
}

/// A chat row. Names come from people: markup in them is not parsed.
fn row(id: u32, name: &str, about: &str, unread: u32) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .name(format!("contact-{id}"))
        .use_markup(false)
        .title_lines(1)
        .activatable(true)
        .build();
    // Only after building: otherwise the title gets parsed as markup first.
    row.set_title(name);
    row.set_subtitle(about);
    if unread > 0 {
        let label = gtk::Label::builder()
            .label(unread.to_string())
            .valign(gtk::Align::Center)
            .css_classes(["accent", "heading"])
            .tooltip_text(tr("Unread"))
            .build();
        let spoken = fill(tr("Unread: {count}"), &[("count", &unread.to_string())]);
        label.update_property(&[gtk::accessible::Property::Label(&spoken)]);
        row.add_suffix(&label);
    }
    row
}

/// Pinned ones go first, the order of the rest is the same.
fn stand(row: adw::ActionRow, id: u32, pinned: bool, hidden: bool) -> (bool, u32, adw::ActionRow) {
    if hidden {
        mark(&row, "view-conceal-symbolic", tr("Hidden chat"));
    }
    if pinned {
        mark(&row, "view-pin-symbolic", tr("Pinned"));
    }
    (!pinned, id, row)
}

fn group_row(g: &GroupView) -> adw::ActionRow {
    let about = groups::trouble(g).map_or_else(|| groups::standing(g), Into::into);
    let row = row(g.id, &g.name, &about, g.unread);
    mark(&row, "system-users-symbolic", tr("Group"));
    row
}

fn channel_row(c: &ChannelView) -> adw::ActionRow {
    let row = row(c.id, channels::title(c), channels::standing(c), c.unread);
    mark(&row, "application-rss+xml-symbolic", tr("Channel"));
    row
}

fn mark(row: &adw::ActionRow, icon: &str, spoken: &str) {
    let icon = gtk::Image::builder().icon_name(icon).build();
    icon.update_property(&[gtk::accessible::Property::Label(spoken)]);
    row.add_prefix(&icon);
}

fn contact_row(c: &ContactView) -> adw::ActionRow {
    let state = if c.expired {
        tr("The invitation has expired")
    } else if !c.confirmed {
        tr("Waiting for a reply")
    } else if c.verified {
        tr("Code verified")
    } else {
        tr("Code not verified")
    };
    let online = c.online.then(|| tr("Online").to_owned());
    let same =
        c.same_as.as_ref().map(|other| fill(tr("same identity as {name}"), &[("name", other)]));
    let via = c
        .via
        .as_ref()
        .filter(|_| !c.verified)
        .map(|group| fill(tr("through the group “{group}”"), &[("group", group)]));
    let about: Vec<String> =
        online.into_iter().chain([state.to_owned()]).chain(via).chain(same).collect();
    row(c.id, &c.name, &about.join(" · "), c.unread)
}

impl App {
    pub(crate) fn connect_contacts(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        self.contacts.list.connect_row_activated(move |_, row| {
            let Some(app) = app.upgrade() else { return };
            let name = row.widget_name();
            let id = name.strip_prefix("contact-").and_then(|n| n.parse().ok());
            app.select(id);
            app.ask_accept();
        });
        self.connect_dialogs();
    }

    pub(crate) fn show_contacts(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        let Some(all) = self.check(client.contacts()) else { return };
        let Some(groups) = self.check(client.groups()) else { return };
        let Some(channels) = self.check(client.channels()) else { return };
        // The leader may take the invitation back while the person thinks it over.
        let waits = |id| groups.iter().any(|g| g.id == id && g.standing == Standing::Invited);
        // On its own line: closing a dialog calls back, and the cell must be free by then.
        let gone = self.invited.borrow_mut().take_if(|(id, _)| !waits(*id));
        if let Some((_, dialog)) = gone {
            put_away(&dialog);
        }
        self.contacts.list.remove_all();
        let stories = client.stories().unwrap_or_default();
        self.trim_faces(&client, &all, &stories);
        let people = all.iter().map(|c| {
            let of = || stories.iter().filter(|s| s.contact == c.id);
            let ring = of().next().map(|_| of().any(|s| !s.seen));
            let row = stand(contact_row(c), c.id, c.pinned, c.hidden);
            row.2.add_prefix(&self.ring(c.id, &c.name, c.photo, ring));
            row
        });
        let crowds = groups.iter().map(|g| stand(group_row(g), g.id, g.pinned, g.hidden));
        let feeds = channels.iter().map(|c| stand(channel_row(c), c.id, c.pinned, c.hidden));
        let mut rows: Vec<_> = people.chain(crowds).chain(feeds).collect();
        rows.sort_by_key(|(place, ..)| *place);
        for (_, id, row) in rows {
            self.contacts.list.append(&row);
            if self.current.get() == Some(id) {
                self.contacts.list.select_row(Some(&row));
            }
        }
        self.show_title(&all, &groups, &channels);
        self.show_members();
        let mut here = all.iter().map(|c| c.id).chain(groups.iter().map(|g| g.id));
        if let Some(id) = self.current.get()
            && !here.any(|other| other == id)
            && !channels.iter().any(|c| c.id == id)
        {
            self.chat_gone(id);
        }
    }

    pub(crate) fn show_status(&self) {
        let Some(client) = self.client() else { return };
        let s = client.status();
        let text = words(&s);
        self.contacts.corner.show(&s, &text);
        self.contacts.state.set_label(&text);
        // All is well, so there is nothing to say: the icon at the top reminds of the connection.
        self.contacts.state.set_visible(!online(&s, &text));
        self.contacts.banner.set_revealed(s.net == State::Blocked);
        self.show_link_page();
    }
}
