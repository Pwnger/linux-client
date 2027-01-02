//! Groups: creation, consent to an invitation, members.

use std::rc::Rc;

use adw::prelude::*;
use msgr_core::client::{Client, ContactView};
use msgr_core::groups::{GroupView, MemberView};
use msgr_core::model::Standing;

use crate::dialogs::{dialog, main_button, note, outlive_layout, rows};
use crate::tr::{fill, tr};
use crate::{App, GOING, icon_button, put_away};

/// The open member list and what it shows: it is not redrawn without changes, otherwise the keyboard
/// would lose its place.
pub struct Members {
    group: u32,
    body: gtk::Box,
    /// What can be done with the whole group. Last on the page.
    deeds: gtk::Box,
    shown: Option<(GroupView, Vec<ContactView>)>,
}

pub fn standing(g: &GroupView) -> String {
    match g.standing {
        Standing::Invited => fill(tr("{name} invites you to the group"), &[("name", &g.leader)]),
        Standing::Agreed => tr("Waiting for the leader").into(),
        Standing::Member => {
            let count = g.members.len().to_string();
            fill(tr("Members: {count}"), &[("count", &count)])
        }
        Standing::Out => tr("You are no longer in the group").into(),
    }
}

/// What is wrong with the member list.
pub fn trouble(g: &GroupView) -> Option<&'static str> {
    if g.unsure {
        Some(tr("The group came back from a backup: look through its members and confirm the list"))
    } else if g.split {
        Some(tr(
            "Members have different lists. Check with the leader in person who is in the group",
        ))
    } else if g.stale {
        Some(tr("Waiting for a new list from the leader"))
    } else {
        None
    }
}

fn who(m: &MemberView) -> String {
    let state = if m.me {
        tr("You")
    } else if m.blocked {
        tr("You have blocked this person")
    } else if m.contact.is_none() {
        tr("Not connected yet")
    } else if m.verified {
        tr("Code verified")
    } else {
        tr("Code not verified")
    };
    if m.leader { format!("{state} · {}", tr("leader")) } else { state.into() }
}

/// Names come from people: markup in them is not parsed.
fn person(name: &str, about: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder().use_markup(false).title_lines(1).build();
    row.set_title(name);
    row.set_subtitle(about);
    row
}

fn my_name(client: &Client) -> adw::EntryRow {
    let row = adw::EntryRow::builder().name("group-me");
    let row = row.title(tr("Your name in the group")).build();
    row.set_text(&client.my_name().ok().flatten().unwrap_or_default());
    row
}

impl App {
    /// The group of the open chat.
    pub(crate) fn group(&self) -> Option<GroupView> {
        let id = self.current.get()?;
        self.client()?.groups().ok()?.into_iter().find(|g| g.id == id)
    }

    pub(crate) fn ask_group(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        let (dialog, body) = dialog("group", tr("New group"));
        body.append(&note(tr(
            "Only you can change the members, and only from this device. Members learn each \
             other's names and permanent identifiers.",
        )));
        let name = adw::EntryRow::builder().name("group-name");
        let name = name.title(tr("Title")).build();
        let me = my_name(&client);
        let create = main_button(&dialog, "group-create", tr("Create"));
        body.append(&rows(&[&name, &me]));
        body.append(&create);
        let (app, window) = (self.clone(), dialog.clone());
        create.connect_clicked(move |_| {
            let filled = app.named(&name) && app.named(&me);
            let Some(client) = app.client().filter(|_| filled) else { return };
            if let Some(id) = app.check(client.create_group(&name.text(), &me.text())) {
                window.close();
                app.select(Some(id));
                // The draft of the chat before it could not be saved: that one is open still.
                if app.current.get() == Some(id) {
                    app.ask_members();
                }
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Consent: until it is given, the members do not know about us.
    pub(crate) fn ask_accept(self: &Rc<Self>) {
        let Some(g) = self.group().filter(|g| g.standing == Standing::Invited) else { return };
        let Some(client) = self.client() else { return };
        let (dialog, body) = dialog("accept", tr("Group invitation"));
        body.append(&note(&format!("{} «{}»", standing(&g), g.name)));
        body.append(&note(tr(
            "If you agree, the members will learn the name you enter, your permanent identifier \
             and when you are online. It is the same in other groups, and people recognise you by it \
             there too.",
        )));
        body.append(&note(tr(
            "The leader introduces the members. Only comparing codes proves who they really are.",
        )));
        let me = my_name(&client);
        let join = main_button(&dialog, "accept-join", tr("Join"));
        let decline = gtk::Button::builder().name("accept-decline").css_classes(["flat"]);
        let decline = decline.label(tr("Decline")).halign(gtk::Align::Center);
        let decline = decline.build();
        body.append(&rows(&[&me]));
        body.append(&join);
        body.append(&decline);
        let (app, window, id) = (self.clone(), dialog.clone(), g.id);
        join.connect_clicked(move |_| {
            let Some(client) = app.client().filter(|_| app.named(&me)) else { return };
            if app.check(client.join_group(id, &me.text())).is_some() {
                window.close();
            }
        });
        let (app, window) = (self.clone(), dialog.clone());
        decline.connect_clicked(move |_| {
            let Some(client) = app.client() else { return };
            let Some(gone) = app.check(client.decline_group(id)) else { return };
            window.close();
            if gone {
                app.chat_gone(id);
            }
        });
        dialog.present(Some(&self.window));
        self.invited.replace(Some((id, dialog)));
    }

    pub(crate) fn ask_members(self: &Rc<Self>) {
        let Some(g) = self.group() else { return };
        let (dialog, page) = dialog("members", tr("Members"));
        let body = gtk::Box::new(gtk::Orientation::Vertical, page.spacing());
        let deeds = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.append(&body);
        page.append(&self.media_row(g.id));
        let group = adw::PreferencesGroup::new();
        group.add(&self.tongue_choice(g.id));
        page.append(&group);
        page.append(&deeds);
        self.members.replace(Some(Members { group: g.id, body, deeds, shown: None }));
        self.show_members();
        let app = Rc::downgrade(self);
        dialog.connect_closed(move |_| {
            if let Some(app) = app.upgrade() {
                app.members.take();
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Updates the open member list.
    pub(crate) fn show_members(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        let (Ok(groups), Ok(contacts)) = (client.groups(), client.contacts()) else { return };
        let (body, deeds, g) = {
            let mut members = self.members.borrow_mut();
            let Some(open) = members.as_mut() else { return };
            let Some(g) = groups.into_iter().find(|g| g.id == open.group) else {
                // Deleted or hidden while its page is open. On its own turn: closing it asks for this cell.
                let page = open.body.ancestor(adw::Dialog::static_type());
                let page = page.and_downcast::<adw::Dialog>();
                drop(members);
                return page.iter().for_each(put_away);
            };
            let now = Some((g.clone(), contacts.clone()));
            if open.shown == now {
                return;
            }
            open.shown = now;
            (open.body.clone(), open.deeds.clone(), g)
        };
        self.draw_deeds(&deeds, g.id);
        while let Some(child) = body.first_child() {
            body.remove(&child);
        }
        // Built first and put at the foot.
        let foot = gtk::Box::new(gtk::Orientation::Vertical, 12);
        if g.standing != Standing::Out {
            let words =
                if g.leads { tr("Dissolve the group…") } else { tr("Leave the group…") };
            let row = adw::ActionRow::builder().name("group-leave").title(words).activatable(true);
            let row = row.build();
            row.add_prefix(&gtk::Image::from_icon_name("system-log-out-symbolic"));
            let app = Rc::downgrade(self);
            row.connect_activated(move |_| {
                app.upgrade().iter().for_each(|app| app.ask_leave());
            });
            let group = adw::PreferencesGroup::new();
            group.add(&row);
            foot.append(&group);
        }
        if let Some(text) = trouble(&g) {
            let warning = note(text);
            warning.add_css_class("warning");
            body.append(&warning);
        }
        let leads = g.leads && g.standing == Standing::Member;
        if leads && g.unsure {
            body.append(&note(tr(
                "Whoever you removed after the backup was made is in the list again: remove them once more. Until \
                 you confirm the list, nobody gets it, and you cannot write to the group.",
            )));
            let button =
                gtk::Button::builder().name("members-confirm").label(tr("The list is right"));
            let button =
                button.halign(gtk::Align::Center).css_classes(["suggested-action", "pill"]).build();
            let (app, group) = (self.clone(), g.id);
            button.connect_clicked(move |_| {
                if let Some(client) = app.client() {
                    app.check(client.confirm_group(group));
                }
            });
            body.append(&button);
        }
        let list = adw::PreferencesGroup::new();
        for m in &g.members {
            let row = person(&m.name, &who(m));
            if let Some(contact) = m.contact.filter(|_| !m.me) {
                let label = tr("Write privately");
                let write = icon_button("member-write", "mail-send-symbolic", label);
                let app = self.clone();
                write.connect_clicked(move |_| app.write_to(contact));
                add(&row, &write);
            }
            if !m.me {
                add(&row, &self.blocker(m));
            }
            if leads && !m.me {
                add(&row, &self.remover(&g, m, tr("Remove from the group")));
            }
            list.add(&row);
        }
        body.append(&list);
        if !leads {
            return body.append(&foot);
        }
        if !g.invited.is_empty() {
            let title = tr("Not in the group yet");
            let list = adw::PreferencesGroup::builder().title(title).build();
            for m in &g.invited {
                let row = person(&m.name, "");
                add(&row, &self.remover(&g, m, tr("Withdraw")));
                list.add(&row);
            }
            body.append(&list);
        }
        let known =
            |c: &ContactView| g.members.iter().chain(&g.invited).any(|m| m.contact == Some(c.id));
        let title = tr("Invite");
        let list = adw::PreferencesGroup::builder().title(title).build();
        let mut free = contacts.iter().filter(|c| c.confirmed && !known(c)).peekable();
        if free.peek().is_none() {
            list.set_description(Some(tr("You can invite only people from your contacts")));
        }
        for c in free {
            let about = tr("Code not verified");
            let row = person(&c.name, if c.verified { "" } else { about });
            let invite = icon_button("member-invite", "list-add-symbolic", title);
            let (app, group, contact) = (self.clone(), g.id, c.id);
            invite.connect_clicked(move |_| {
                if let Some(client) = app.client() {
                    app.check(client.invite_to_group(group, contact));
                }
            });
            add(&row, &invite);
            list.add(&row);
        }
        body.append(&list);
        body.append(&foot);
    }

    fn write_to(self: &Rc<Self>, contact: u32) {
        let Some(client) = self.client() else { return };
        if self.check(client.show_contact(contact)).is_some() {
            if let Some(dialog) = self.top_dialog() {
                dialog.close();
            }
            self.select(Some(contact));
        }
    }

    fn blocker(self: &Rc<Self>, m: &MemberView) -> gtk::Button {
        let (icon, label) = if m.blocked {
            ("view-reveal-symbolic", tr("Unblock"))
        } else {
            ("action-unavailable-symbolic", tr("Block"))
        };
        let button = icon_button("member-block", icon, label);
        let (app, peer, blocked) = (self.clone(), m.peer, m.blocked);
        button.connect_clicked(move |_| {
            if !blocked {
                return app.sure_block(move |client| client.block_person(&peer, true));
            }
            if let Some(client) = app.client() {
                app.check(client.block_person(&peer, false));
            }
        });
        button
    }

    /// A button that removes a member or takes back an invitation.
    fn remover(self: &Rc<Self>, g: &GroupView, m: &MemberView, label: &str) -> gtk::Button {
        let button = icon_button("member-remove", "user-trash-symbolic", label);
        let (app, group, peer) = (self.clone(), g.id, m.peer);
        let title = fill(tr("Remove from the group: {name}"), &[("name", &m.name)]);
        button.connect_clicked(move |_| {
            let text =
                tr("This person will not get new messages, but keeps those already received.");
            app.sure(&title, text, tr("Remove"), move |app, client| {
                app.check(client.remove_member(group, &peer));
            });
        });
        button
    }

    pub(crate) fn ask_leave(self: &Rc<Self>) {
        let Some(g) = self.group().filter(|g| g.standing != Standing::Out) else { return };
        let (title, text, yes) = if g.leads {
            (
                tr("Dissolve the group?"),
                tr("Nobody will be able to write to it. This cannot be undone."),
                tr("Dissolve"),
            )
        } else {
            (
                tr("Leave the group?"),
                tr("The messages will stay. You can return only with a new invitation."),
                tr("Leave"),
            )
        };
        self.sure(title, text, yes, move |app, client| {
            // The invitation may still be unanswered: then nothing is left of it.
            let gone = if g.standing == Standing::Invited {
                client.decline_group(g.id)
            } else {
                client.leave_group(g.id).map(|()| false)
            };
            if app.check(gone) == Some(true) {
                app.chat_gone(g.id);
            }
        });
    }

    /// A question before something that cannot be undone.
    pub(crate) fn sure(
        self: &Rc<Self>,
        title: &str,
        text: &str,
        yes: &str,
        then: impl Fn(&Rc<Self>, &Client) + 'static,
    ) {
        self.sure_of(title, text, yes, move |app| {
            if let Some(client) = app.client() {
                then(app, &client);
            }
        });
    }

    /// The same where no database is open.
    pub(crate) fn sure_of(
        self: &Rc<Self>,
        title: &str,
        text: &str,
        yes: &str,
        then: impl Fn(&Rc<Self>) + 'static,
    ) {
        self.ask(title, text, (yes, adw::ResponseAppearance::Destructive), then);
    }

    pub(crate) fn ask(
        self: &Rc<Self>,
        title: &str,
        text: &str,
        (yes, look): (&str, adw::ResponseAppearance),
        then: impl Fn(&Rc<Self>) + 'static,
    ) {
        self.choose(title, text, &[("yes", yes, look)], move |app, _| then(app));
    }

    /// The same with several answers; `then` gets the name of the one given.
    pub(crate) fn choose(
        self: &Rc<Self>,
        title: &str,
        text: &str,
        answers: &[(&str, &str, adw::ResponseAppearance)],
        then: impl Fn(&Rc<Self>, &str) + 'static,
    ) {
        let dialog = adw::AlertDialog::new(Some(title), Some(text));
        dialog.add_response("cancel", tr("Cancel"));
        for (name, words, look) in answers {
            dialog.add_response(name, words);
            dialog.set_response_appearance(name, *look);
        }
        dialog.set_close_response("cancel");
        outlive_layout(&dialog);
        dialog.connect_closed(|d| d.add_css_class(GOING));
        let app = self.clone();
        dialog.connect_response(None, move |_, name| {
            if name != "cancel" {
                then(&app, name);
            }
        });
        dialog.present(Some(&self.window));
    }
}

fn add(row: &adw::ActionRow, button: &gtk::Button) {
    button.set_valign(gtk::Align::Center);
    button.add_css_class("flat");
    row.add_suffix(button);
}
