//! Dialogs: invitations, safety code, bridges and mailbox, exchange without internet, password and words.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use gtk::{gio, glib};
use msgr_core::client::{Client, ClientError};
use msgr_core::identity::Fingerprint;
use msgr_core::media::{MAX_PICTURE, read_most};
use msgr_net::tor::{Rules, missing, parse_bridges, parse_countries, show_countries};
use msgr_words::first::COMPLAINTS;
use zeroize::Zeroizing;

use crate::tr::{fill, tr};
use crate::welcome::{PASSWORD, progress};
use crate::{App, GOING, icon_button, put_away, qr};

/// Where goes what was read from the camera, a picture or the clipboard, and whether our camera saw it.
/// `false` means this does not belong here.
pub(crate) type Put = Rc<dyn Fn(&str, bool) -> bool>;

fn name_later() -> gtk::Label {
    note(tr("The name may stay empty: then the contact is shown the way they call themselves."))
}

/// A dialog with a title and a column of content.
pub(crate) fn dialog(name: &str, title: &str) -> (adw::Dialog, gtk::Box) {
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(6)
        .margin_start(18)
        .margin_end(18)
        .build();
    let view = adw::ToolbarView::builder()
        .content(
            &gtk::ScrolledWindow::builder()
                // Without sideways scrolling the height is computed from the real width, and the dialog is not cut off.
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .child(&body)
                .build(),
        )
        .build();
    view.add_top_bar(&adw::HeaderBar::new());
    (shell(name, title, &view), body)
}

/// A dialog around any content, with a line for words under it.
pub(crate) fn shell(name: &str, title: &str, view: &adw::ToolbarView) -> adw::Dialog {
    view.set_vexpand(true);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(view);
    column.append(&notice());
    let dialog = adw::Dialog::builder().name(name).title(title).content_width(440);
    let dialog = dialog.child(&column).build();
    outlive_layout(&dialog);
    // libadwaita computes the height for this width even if the window is narrower, and lines that wrap need more there.
    dialog.connect_map(|d| {
        let room = d.root().map_or(0, |window| window.width());
        if (1..d.content_width()).contains(&room) {
            d.set_content_width(room);
        }
    });
    // Buttons own the dialog and it owns them: a closed one would never leave memory.
    let empty = |d: &adw::Dialog| {
        let d = d.clone();
        glib::idle_add_local_once(move || {
            if d.parent().is_none() {
                d.set_child(gtk::Widget::NONE);
            }
        });
    };
    dialog.connect_unmap(empty);
    dialog.connect_closed(move |d| {
        d.add_css_class(GOING);
        // In a window that is out of sight it was unmapped long ago.
        empty(d);
    });
    dialog
}

/// A line for errors and hints. Its room is always there: an open dialog no longer grows.
pub(crate) fn notice() -> gtk::Label {
    gtk::Label::builder()
        .name("notice")
        .wrap(true)
        .margin_start(18)
        .margin_end(18)
        .margin_bottom(12)
        .css_classes(["heading"])
        .accessible_role(gtk::AccessibleRole::Alert)
        .build()
}

/// A press beside a dialog closes it, unless something has been typed or chosen there and not saved. The class `begun` says
/// that about what is not in a field just now.
pub(crate) fn close_by_miss(dialog: &adw::Dialog) {
    // What is shown only once does not go by a stray press.
    if ["once", "invitation", "words"].contains(&dialog.widget_name().as_str()) {
        return;
    }
    let known = |c: glib::Object| c.downcast::<gtk::EventController>().ok()?.name();
    if dialog.observe_controllers().iter().flatten().filter_map(known).any(|name| name == "miss") {
        return;
    }
    let mut fields = Vec::new();
    // A dialog without a main button does at once what is chosen in it.
    watch_inputs(dialog.upcast_ref(), dialog.default_widget().is_some(), &mut fields);
    let click = gtk::GestureClick::builder().name("miss").build();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let beside = |click: &gtk::GestureClick, x: f64, y: f64| {
        let dialog = click.widget().and_downcast::<adw::Dialog>()?;
        let place = dialog.child()?.compute_bounds(&dialog)?;
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        (!place.contains_point(&point)).then_some(dialog)
    };
    let begun = Rc::new(Cell::new(false));
    let start = begun.clone();
    click.connect_pressed(move |click, _, x, y| start.set(beside(click, x, y).is_some()));
    click.connect_released(move |click, _, x, y| {
        // Not at the press: the window is still moved by what is around a dialog.
        let Some(dialog) = beside(click, x, y).filter(|_| begun.take()) else { return };
        click.set_state(gtk::EventSequenceState::Claimed);
        if !dialog.has_css_class("begun") && !fields.iter().any(|field| field.get()) {
            dialog.close();
        }
    });
    dialog.add_controller(click);
}

/// Every field gets a mark that says whether it holds something unsaved. `all` — otherwise only those that wait for a
/// button of their own.
fn watch_inputs(widget: &gtk::Widget, all: bool, fields: &mut Vec<Rc<Cell<bool>>>) {
    let field = Rc::new(Cell::new(false));
    let set = |on: bool| {
        let field = field.clone();
        move || field.set(on)
    };
    let touch = set(true);
    if let Some(row) = widget.downcast_ref::<adw::EntryRow>() {
        if all || row.shows_apply_button() {
            let saved = set(false);
            row.connect_changed(move |_| touch());
            // It could not be saved.
            row.connect_apply(move |row| {
                if !row.has_css_class("error") {
                    saved()
                }
            });
            fields.push(field);
        }
        return;
    }
    if let Some(entry) = widget.downcast_ref::<gtk::Entry>() {
        // Empty again, it has been sent.
        let (mark, before) = (field.clone(), entry.text());
        entry.connect_changed(move |entry| mark.set(entry.text() != before));
        return fields.push(field);
    }
    if all {
        if let Some(text) = widget.downcast_ref::<gtk::Text>() {
            text.connect_changed(move |_| touch());
        } else if let Some(text) = widget.downcast_ref::<gtk::TextView>() {
            text.buffer().connect_changed(move |_| touch());
        } else if let Some(switch) = widget.downcast_ref::<gtk::Switch>() {
            switch.connect_active_notify(move |_| touch());
        } else if let Some(mark) = widget.downcast_ref::<gtk::CheckButton>() {
            mark.connect_active_notify(move |_| touch());
        } else if let Some(choice) = widget.downcast_ref::<adw::ComboRow>() {
            choice.connect_selected_notify(move |_| touch());
        }
        fields.push(field);
    }
    let mut child = widget.first_child();
    while let Some(now) = child {
        watch_inputs(&now, all, fields);
        child = now.next_sibling();
    }
}

/// If the window is narrowed while a dialog is closing, libadwaita 1.7 frees it in the middle of its own
/// layout, and the program crashes. A reference held until the loop is next idle prevents this.
pub(crate) fn outlive_layout(dialog: &impl IsA<gtk::Widget>) {
    dialog.connect_unmap(|d| {
        let d = d.clone();
        glib::idle_add_local_once(move || drop(d));
    });
}

pub(crate) fn note(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).wrap(true).xalign(0.0).build()
}

/// The main button of a dialog, also triggered by Enter.
pub(crate) fn main_button(dialog: &adw::Dialog, name: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::builder().name(name).label(label).halign(gtk::Align::Center);
    let button = button.css_classes(["pill", "suggested-action"]).build();
    dialog.set_default_widget(Some(&button));
    button
}

pub(crate) fn rows(all: &[&adw::EntryRow]) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    for (i, row) in all.iter().enumerate() {
        // Enter goes to the next field, and from the last one presses the main button.
        match all.get(i + 1).map(|next| (*next).clone()) {
            Some(next) => row.connect_entry_activated(move |_| {
                next.grab_focus();
            }),
            None => {
                row.set_activates_default(true);
                continue;
            }
        };
    }
    all.iter().for_each(|row| group.add(*row));
    group
}

pub(crate) fn shown(text: &gtk::TextBuffer) -> glib::GString {
    text.text(&text.start_iter(), &text.end_iter(), false)
}

/// A secret string and its copy button.
fn copyable(name: &str, text: &str) -> (gtk::Box, gtk::Button) {
    let label = gtk::Label::builder()
        .name(name)
        .label(text)
        .selectable(true)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::Char)
        .lines(3)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .hexpand(true)
        .build();
    let copy = icon_button(&format!("{name}-copy"), "edit-copy-symbolic", tr("Copy"));
    copy.set_valign(gtk::Align::Center);
    let text = Zeroizing::new(text.to_owned());
    copy.connect_clicked(move |b| b.clipboard().set_text(&text));
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&label);
    row.append(&copy);
    (row, copy)
}

impl App {
    pub(crate) fn connect_dialogs(self: &Rc<Self>) {
        type Action = fn(&Rc<App>);
        let actions: [(&str, Action); 35] = [
            ("group", App::ask_group),
            ("channel", App::ask_channel),
            ("leave", App::ask_leave),
            ("invite", App::ask_invite),
            ("photo", App::choose_photo),
            ("file", App::choose_file),
            ("list", App::ask_new_list),
            ("sticker", App::choose_sticker),
            ("find", App::find_everywhere),
            ("find-here", App::find_here),
            ("fold", App::fold),
            ("backup", App::ask_backup),
            ("join", |app| app.ask_join("", None)),
            ("connection", App::ask_connection),
            ("network", App::ask_network),
            ("offline", App::ask_offline),
            ("words", App::ask_words),
            ("password", App::ask_password),
            ("duress", App::ask_duress),
            ("settings", App::ask_settings),
            ("lock", App::lock),
            ("pin", App::ask_pin),
            ("duress-pin", App::ask_duress_pin),
            ("blocked", App::ask_blocked),
            ("erase", App::ask_farewell),
            ("code", App::show_code),
            ("timer", App::ask_timer),
            ("unblock", |app| app.current.get().iter().for_each(|id| app.ask_block(*id))),
            ("tongues", App::ask_tongues),
            ("rename", App::ask_rename),
            ("about", App::show_about),
            ("drop-hidden", App::ask_drop_hidden),
            ("stories", App::ask_stories),
            ("stories-of", |app| app.current.get().iter().for_each(|id| app.watch_stories(*id))),
            ("profile", App::ask_profile),
        ];
        for (name, run) in actions {
            // The menu is not visible before login, but shortcuts and D-Bus always are.
            let run = self.act(move |app| app.client().iter().for_each(|_| run(app)));
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(move |_, _| run());
            self.window.add_action(&action);
        }
        let Some(program) = self.window.application() else { return };
        // macOS looks for this name when somebody quits from its menu or from the Dock.
        let quit = gio::SimpleAction::new("quit", None);
        let leave = self.act(|app| app.leave());
        quit.connect_activate(move |_, _| leave());
        program.add_action(&quit);
        program.set_accels_for_action("app.quit", &["<Control>q", "<Meta>q"]);
    }

    /// Asks for a name if none was entered.
    pub(crate) fn named(&self, name: &adw::EntryRow) -> bool {
        let given = !name.text().trim().is_empty();
        if !given {
            self.toast(tr("Enter a name"));
            name.grab_focus();
        }
        given
    }

    fn ask_invite(self: &Rc<Self>) {
        let (dialog, body) = dialog("invite", tr("Invite"));
        let name = adw::EntryRow::builder().name("invite-name");
        let name = name.title(tr("Name for the contact")).build();
        let create = main_button(&dialog, "invite-create", tr("Create a link"));
        body.append(&rows(&[&name]));
        body.append(&name_later());
        body.append(&create);
        let (app, window) = (self.clone(), dialog.clone());
        create.connect_clicked(move |_| {
            let Some(client) = app.client() else { return };
            if let Some((id, link)) = app.check(client.invite(&name.text())) {
                window.close();
                app.show_invite(id, &link);
            }
        });
        dialog.present(Some(&self.window));
    }

    fn show_invite(self: &Rc<Self>, id: u32, link: &str) {
        let about = tr(
            "If you are together, let the person point a camera at the code: both of you are verified \
             at once. If not, give the link only to them, over a channel you trust, and compare the \
             security code later. The link works for 7 days and for one contact.",
        );
        self.show_code_for(tr("Invitation"), about, link, Some(id));
    }

    /// A link as a line and as a QR code. The code of an invitation (`contact`) is live: a screenshot of it verifies nothing.
    pub(crate) fn show_code_for(
        self: &Rc<Self>,
        title: &str,
        about: &str,
        link: &str,
        contact: Option<u32>,
    ) {
        let (dialog, body) = dialog("invitation", title);
        body.append(&note(about));
        let fresh = {
            let (app, link) = (Rc::downgrade(self), Zeroizing::new(link.to_owned()));
            move || {
                let live =
                    contact.and_then(|id| app.upgrade()?.client()?.live_code(id, &link).ok());
                qr::draw(live.as_ref().unwrap_or(&link))
            }
        };
        if let Some(texture) = fresh() {
            let label = fill(tr("{title}: QR code"), &[("title", title)]);
            let picture = gtk::Picture::builder().name("invite-qr").paintable(&texture);
            let picture = picture.alternative_text(label).height_request(360);
            let picture = picture.can_shrink(true).build();
            body.append(&picture);
            if contact.is_some() {
                // The mark in the code changes every half a minute, so we draw more often.
                let fresh = Rc::new(fresh);
                let again = fresh.clone();
                // The window may have been out of sight for long.
                picture.connect_map(move |picture| picture.set_paintable(again().as_ref()));
                let picture = picture.downgrade();
                glib::timeout_add_seconds_local(10, move || {
                    let Some(picture) = picture.upgrade() else { return glib::ControlFlow::Break };
                    if picture.is_mapped() {
                        picture.set_paintable(fresh().as_ref());
                    }
                    glib::ControlFlow::Continue
                });
            }
        }
        let (row, copy) = copyable("invite-link", link);
        let app = self.clone();
        copy.connect_clicked(move |_| app.toast(tr("Link copied")));
        body.append(&row);
        // The page of a channel is its link.
        if contact.is_none()
            && let Some(id) = self.current.get()
        {
            let deeds = gtk::Box::new(gtk::Orientation::Vertical, 0);
            body.append(&self.media_row(id));
            let group = adw::PreferencesGroup::new();
            if self.channel().is_some_and(|c| c.mine) {
                group.set_description(Some(tr(
                    "Views and reactions come without names. Whoever has the link can add to them, so they are not votes.",
                )));
                group.add(&self.reaction_choice(id));
            } else {
                group.add(&self.tongue_choice(id));
            }
            body.append(&group);
            body.append(&deeds);
            let (app, place) = (Rc::downgrade(self), deeds.downgrade());
            let draw = move || {
                if let (Some(app), Some(place)) = (app.upgrade(), place.upgrade()) {
                    app.draw_deeds(&place, id);
                }
            };
            dialog.set_focus(Some(&copy));
            return self.keep("feed", &dialog, Rc::new(draw));
        }
        dialog.set_focus(Some(&copy));
        dialog.present(Some(&self.window));
    }

    /// `given` is a link from a letter.
    /// `seq` is the letter the link was in.
    pub(crate) fn ask_join(self: &Rc<Self>, given: &str, seq: Option<u64>) {
        let (dialog, body) = dialog("join", tr("Link or QR code"));
        body.append(&note(tr("Both an invitation from a person and a link to a channel will do.")));
        let link = adw::EntryRow::builder().name("join-link");
        let link = link.title(tr("Link")).build();
        let name = adw::EntryRow::builder().name("join-name");
        let name = name.title(tr("Name for the contact")).build();
        let accept = main_button(&dialog, "join-accept", tr("Accept"));
        body.append(&rows(&[&link, &name]));
        let later = name_later();
        body.append(&later);
        body.append(&accept);
        // A channel has its own name, there is no need to ask for it.
        let field = name.clone();
        link.connect_changed(move |link| {
            let channel = Client::is_channel(&link.text());
            field.set_visible(!channel);
            later.set_visible(!channel);
            link.set_activates_default(channel);
        });
        link.set_text(given);
        body.append(&note(tr("You can scan a QR code instead of the link:")));
        // What our camera has seen: such an invitation verifies both, one sent as a picture does not.
        let met = Rc::new(RefCell::new(None));
        let (field, seen) = (link.clone(), met.clone());
        let put: Put = Rc::new(move |text, camera| {
            let invite = text.starts_with("msgr:") || Client::is_channel(text);
            if invite {
                field.set_text(text);
                seen.replace(camera.then(|| text.to_owned()));
            }
            invite
        });
        let (readers, turn) = self.readers("join", &put);
        // Typed over while a picture is still being read, the link stays as it was typed.
        link.connect_changed(move |_| turn.set(turn.get().wrapping_add(1)));
        body.append(&readers);
        let (app, window) = (self.clone(), dialog.clone());
        accept.connect_clicked(move |_| {
            let Some(client) = app.client() else { return };
            let link = link.text();
            let opened = if Client::is_channel(&link) {
                client.follow_channel(&link)
            } else {
                let met = met.borrow().as_deref() == Some(link.as_str());
                let join = if met { Client::meet } else { Client::join };
                join(&client, &link, &name.text())
            };
            if let Some(id) = app.check(opened) {
                window.close();
                app.select(Some(id));
            }
        });
        if let Some(seq) = seq {
            self.bind(seq, &dialog);
        }
        dialog.present(Some(&self.window));
    }

    /// Three ways to avoid typing a long string by hand.
    /// Only the last one that was asked may answer, and nobody once the number has changed.
    fn readers(self: &Rc<Self>, id: &str, put: &Put) -> (gtk::Box, Rc<Cell<u32>>) {
        type Source = fn(&Rc<App>, Put);
        let all: [(&str, &str, Source); 3] = [
            ("camera", tr("Camera"), App::scan),
            ("file", tr("File…"), App::choose_qr),
            ("paste", tr("Clipboard"), App::paste_qr),
        ];
        let row = gtk::Box::builder().spacing(8).homogeneous(true).build();
        let turn = Rc::new(Cell::new(0_u32));
        for (name, label, read) in all.into_iter().skip(usize::from(!qr::CAMERA)) {
            let button = gtk::Button::builder().name(format!("{id}-{name}")).label(label);
            // In a narrow window all three stay in a row only while there is room for them.
            let button = button.can_shrink(true).css_classes(["tight"]).build();
            let (app, put, turn) = (self.clone(), put.clone(), turn.clone());
            button.connect_clicked(move |button| {
                let mine = turn.get().wrapping_add(1);
                turn.set(mine);
                let (put, turn, button) = (put.clone(), turn.clone(), button.downgrade());
                // Too late or for a dialog that is closed: no mistake to be told about.
                let late = move || {
                    let dialog =
                        button.upgrade().and_then(|b| b.ancestor(adw::Dialog::static_type()));
                    turn.get() != mine
                        || dialog.is_none_or(|d| d.root().is_none() || d.has_css_class(GOING))
                };
                read(&app, Rc::new(move |text, camera| late() || put(text, camera)));
            });
            row.append(&button);
        }
        (row, turn)
    }

    /// A live picture from the camera until the needed code is found in it.
    fn scan(self: &Rc<Self>, put: Put) {
        let (dialog, body) = dialog("camera", tr("Camera"));
        body.append(&note(tr(
            "Hold the QR code so that it fills most of the frame. Frames are not saved anywhere.",
        )));
        let view = gtk::Picture::builder().name("camera-view").height_request(300);
        let view = view.alternative_text(tr("Camera frame")).build();
        body.append(&view);
        dialog.present(Some(&self.window));
        let (app, mut frames, before) = (self.clone(), qr::camera(), self.turns.get());
        let (open, mut closed) = tokio::sync::oneshot::channel::<()>();
        let open = Cell::new(Some(open));
        dialog.connect_closed(move |_| drop(open.take()));
        glib::spawn_future_local(async move {
            loop {
                let frame = tokio::select! {
                    // First of all: a frame that was ready by then is not wanted any more.
                    biased;
                    // The receiver goes with us, and that turns the camera off.
                    _ = &mut closed => return,
                    frame = frames.recv() => frame,
                };
                // Put away before it has opened, it closes only then.
                if dialog.has_css_class(GOING) {
                    return;
                }
                let Some(frame) = frame else { break };
                view.set_paintable(qr::texture(&frame).as_ref());
                if frame.links.iter().any(|found| put(found, true)) {
                    return put_away(&dialog);
                }
            }
            // Without a camera the answer comes before the dialog has opened.
            put_away(&dialog);
            if app.turns.get() == before {
                app.toast(tr("The camera is unavailable"));
            }
        });
    }

    fn choose_qr(self: &Rc<Self>, put: Put) {
        self.pick(&gtk::FileDialog::new(), false, move |app, file| {
            if let Some(path) = file.path() {
                app.read_qr(put, move || read_most(&path, MAX_PICTURE));
            }
        });
    }

    fn paste_qr(self: &Rc<Self>, put: Put) {
        let (app, before) = (self.clone(), self.turns.get());
        self.window.clipboard().read_texture_async(gio::Cancellable::NONE, move |got| match got {
            _ if app.turns.get() != before => {}
            Ok(Some(texture)) => app.read_qr(put, move || Ok(texture.save_to_png_bytes().to_vec())),
            _ => app.paste_text(put),
        });
    }

    /// The clipboard holds no picture: it may hold the string itself.
    fn paste_text(self: &Rc<Self>, put: Put) {
        let (app, before) = (self.clone(), self.turns.get());
        self.window.clipboard().read_text_async(gio::Cancellable::NONE, move |got| {
            // Locked meanwhile: this is not for the start screen.
            if app.turns.get() != before {
                return;
            }
            if !put(got.ok().flatten().unwrap_or_default().trim(), false) {
                app.toast(tr("There is nothing suitable in the clipboard"));
            }
        });
    }

    pub(crate) fn read_qr(
        self: &Rc<Self>,
        put: Put,
        raw: impl FnOnce() -> Result<Vec<u8>, ClientError> + Send + 'static,
    ) {
        self.background(
            move || qr::from_picture(&raw()?),
            move |app, found| {
                let all = found.as_deref().unwrap_or_default();
                // One that has been overtaken takes anything, even nothing: its failure is no news.
                let taken = all.iter().any(|text| put(text, false)) || put("", false);
                if !taken && app.check(found).is_some() {
                    app.toast(tr("There is no suitable code in the picture"));
                }
            },
        );
    }

    fn ask_network(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        let Some((rules, (link, direct))) =
            self.check(client.rules().and_then(|r| Ok((r, client.addresses()?))))
        else {
            return;
        };
        let (dialog, body) = dialog("network", tr("Network"));
        let group = |title: &str, about: &str| {
            let group = adw::PreferencesGroup::builder().title(title).description(about).build();
            body.append(&group);
            group
        };
        let entry = |name: &str, title: &str, text: &str| {
            adw::EntryRow::builder().name(name).title(title).text(text).build()
        };

        let first = group(
            tr("Mailbox"),
            tr("Keeps letters while you are away. Its owner sees when they arrive, but not who \
                 they are from or what they say. Without it letters wait on the sender's device."),
        );
        let link = link.as_ref().map_or("", |l| l.as_str());
        let mailbox = entry("network-mailbox", tr("Mailbox link"), link);
        let only_mailbox = adw::SwitchRow::builder()
            .name("network-only-mailbox")
            .title(tr("Through the mailbox only"))
            .subtitle(tr(
                "Uses less battery and traffic: people reach you through the mailbox. Big files can be sent only to your channels",
            ))
            .active(!direct)
            .build();
        first.add(&mailbox);
        first.add(&only_mailbox);

        let second = group(
            tr("Tor bridges"),
            tr(
                "If Tor is blocked, the program tries built-in bridges by itself. For them it needs a helper: \
                 lyrebird, or obfs4proxy and snowflake-client. Your own are tried first: one per line, get fresh ones at bridges.torproject.org.",
            ),
        );
        let lines = gtk::TextView::builder()
            .name("network-bridges")
            .monospace(true)
            .accepts_tab(false)
            .wrap_mode(gtk::WrapMode::Char)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(8)
            .right_margin(8)
            .build();
        lines.update_property(&[gtk::accessible::Property::Label(tr("Tor bridges"))]);
        lines.buffer().set_text(&rules.bridges.join("\n"));
        let frame = gtk::ScrolledWindow::builder().min_content_height(90).max_content_height(180);
        let frame = frame.propagate_natural_height(true).css_classes(["card"]).child(&lines);
        let frame = frame.overflow(gtk::Overflow::Hidden);
        second.add(&frame.build());
        let only_bridges = adw::SwitchRow::builder()
            .name("network-only-bridges")
            .title(tr("Through bridges only"))
            .subtitle(tr("Never contact the Tor network directly"))
            .active(rules.only_bridges)
            .build();
        let switches = adw::PreferencesGroup::new();
        switches.add(&only_bridges);
        body.append(&switches);

        body.append(&note(tr("The mailbox link and bridges can come from a QR code:")));
        let (to_mailbox, to_lines) = (mailbox.clone(), lines.buffer());
        let put: Put = Rc::new(move |text, _| {
            if text.starts_with("msgrbox:") {
                to_mailbox.set_text(text);
                return true;
            }
            let Ok(new) = parse_bridges(text) else { return false };
            let typed = shown(&to_lines);
            // Brackets hold only around the whole of it.
            let mut all = parse_bridges(&typed)
                .unwrap_or_else(|_| typed.lines().map(|l| l.trim().to_owned()).collect());
            all.retain(|l| !l.is_empty() && !new.contains(l));
            all.extend(new);
            to_lines.set_text(&all.join("\n"));
            true
        });
        let (readers, turn) = self.readers("network", &put);
        // Typed over while a picture is still being read, both stay as they were typed.
        let typed = move || turn.set(turn.get().wrapping_add(1));
        let changed = typed.clone();
        mailbox.connect_changed(move |_| changed());
        lines.buffer().connect_changed(move |_| typed());
        body.append(&readers);

        let third = group(
            tr("Countries to avoid"),
            tr(
                "Two-letter codes with spaces: DE FR. 5eyes, 9eyes and 14eyes mean the 5, 9 and 14 \
                 Eyes countries: many Tor relays are there, so connecting may take longer. \
                 The first Tor relay or a bridge sees your internet address. The program looks for one \
                 outside these countries, but the lists of addresses are sometimes wrong. A bridge you \
                 have added yourself is used wherever it is.",
            ),
        );
        let entries =
            entry("network-entry", tr("For the entry"), &show_countries(&rules.avoid_entry));
        third.add(&entries);

        let save = main_button(&dialog, "network-save", tr("Save"));
        body.append(&save);
        let (app, window) = (self.clone(), dialog.clone());
        save.connect_clicked(move |_| {
            let Some(client) = app.client() else { return };
            let typed = shown(&lines.buffer());
            let read = || {
                let empty = typed.trim().is_empty();
                Ok(Rules {
                    bridges: if empty { Vec::new() } else { parse_bridges(&typed)? },
                    only_bridges: only_bridges.is_active(),
                    avoid_entry: parse_countries(&entries.text())?,
                    // Chosen on a phone: here it is always on, and a backup takes it back there.
                    cover: rules.cover,
                })
            };
            let Some(rules) = app.check(read()) else { return };
            let lacking = missing(&rules.bridges).join(", ");
            let direct = !only_mailbox.is_active();
            let saved = client.set_network(rules, Some(&mailbox.text()), direct);
            if app.check(saved).is_none() {
                return;
            }
            window.close();
            if !lacking.is_empty() {
                let why = tr("These bridges need the program lyrebird: {bridges}");
                app.toast(&fill(why, &[("bridges", &lacking)]));
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Writes what the switch says. Not written — the switch goes back to what is in force.
    pub(crate) fn obey(
        self: &Rc<Self>,
        switch: &adw::SwitchRow,
        set: impl Fn(&Client, bool) -> Result<(), ClientError> + 'static,
    ) {
        let (app, now) = (self.clone(), Cell::new(switch.is_active()));
        switch.connect_active_notify(move |s| {
            let Some(client) = app.client().filter(|_| s.is_active() != now.get()) else { return };
            if app.check(set(&client, s.is_active())).is_some() {
                now.set(s.is_active());
            } else {
                s.set_active(now.get());
            }
        });
    }

    fn ask_offline(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        // Unread it must not look switched off: it would go on with the other switch.
        let read = client.offline().and_then(|on| Ok((on, client.shares()?)));
        let Some((nearby, shares)) = self.check(read) else { return };
        let (dialog, body) = dialog("offline", tr("Without internet"));
        let switch = adw::SwitchRow::builder()
            .name("offline-switch")
            .title(tr("Exchange with devices nearby"))
            .subtitle(if cfg!(target_os = "linux") {
                tr("Local network and Bluetooth. Everyone around can see that the program is running")
            } else {
                tr("Local network. Everyone around can see that the program is running")
            })
            .active(nearby)
            .build();
        self.obey(&switch, Client::set_offline);
        let share = adw::SwitchRow::builder()
            .name("offline-share")
            .title(tr("Share internet with people nearby"))
            .subtitle(tr("Their encrypted messages, photos and voice will use your internet, up to 200 MB a day. \
                 You cannot read them or see who they are for"))
            .active(shares)
            .build();
        switch.bind_property("active", &share, "sensitive").sync_create().build();
        self.obey(&share, Client::set_share);
        let group = adw::PreferencesGroup::new();
        group.add(&switch);
        group.add(&share);
        body.append(&group);
        body.append(&note(tr(
            "A file works too: save a bundle, carry it to another device and open it there. \
             Only the addressee can read it.",
        )));
        let save = gtk::Button::builder().name("offline-save");
        let save = save.label(tr("Save a bundle…")).build();
        let open = gtk::Button::builder().name("offline-open");
        let open = open.label(tr("Open a bundle…")).build();
        body.append(&save);
        body.append(&open);
        let app = self.clone();
        save.connect_clicked(move |_| {
            let files = gtk::FileDialog::builder().initial_name("exchange.msgr").build();
            app.pick(&files, true, App::save_bundle);
        });
        let app = self.clone();
        open.connect_clicked(move |_| app.pick(&gtk::FileDialog::new(), false, App::open_bundle));
        dialog.present(Some(&self.window));
    }

    pub(crate) fn save_bundle(self: &Rc<Self>, file: &gio::File) {
        let (Some(client), Some(path)) = (self.client(), file.path()) else { return };
        self.saves(move || client.export_file(&path), tr("Bundle saved"));
    }

    pub(crate) fn open_bundle(self: &Rc<Self>, file: &gio::File) {
        let (Some(client), Some(path)) = (self.client(), file.path()) else { return };
        self.tells(
            tr("Something was not finished while the window was locked"),
            move || client.import_file(&path),
            |app, result| {
                let Some(sum) = app.check(result) else { return };
                let words = tr("For you: {own}, to pass on: {carried}");
                let (own, carried) = (sum.own.to_string(), sum.carried.to_string());
                app.toast(&fill(words, &[("own", &own), ("carried", &carried)]));
            },
        );
    }

    /// `last` — the end of the first start.
    pub(crate) fn words_dialog(&self, words: &str, last: bool) {
        let (dialog, body) = dialog("words", tr("24 words"));
        if last {
            body.append(&progress(PASSWORD + 1));
        }
        body.append(&note(tr(
            "Write the words down on paper, in order. Whoever knows them can pose as you. \
             Nobody can recover lost words.",
        )));
        let numbered: Vec<String> =
            words.split(' ').enumerate().map(|(i, w)| format!("{:2}. {w}", i + 1)).collect();
        let grid = gtk::Grid::builder().row_spacing(4).column_spacing(24);
        // A screen reader reads the words in a row, without making one walk through 24 labels.
        let grid = grid.halign(gtk::Align::Center).focusable(true);
        let grid = grid.accessible_role(gtk::AccessibleRole::Group).build();
        grid.update_property(&[gtk::accessible::Property::Label(&numbered.join(", "))]);
        for (i, text) in (0i32..).zip(&numbered) {
            let label = gtk::Label::builder().label(text).xalign(0.0).css_classes(["words"]);
            let label = label.accessible_role(gtk::AccessibleRole::Presentation);
            grid.attach(&label.build(), i / 12, i % 12, 1, 1);
        }
        body.append(&grid);
        let done = main_button(&dialog, "words-done", tr("I wrote them down"));
        let window = dialog.clone();
        done.connect_clicked(move |_| {
            window.close();
        });
        body.append(&done);
        dialog.present(Some(&self.window));
    }

    /// Asks for the password, with a title, what it is for, and the word on the button, and does with it what cannot be done
    /// without. A wrong one can be corrected. `then` is told whether the question was still open when the work was done;
    /// `late` comes in its place if the window was locked before the answer.
    pub(crate) fn with_password<T: Send + 'static>(
        self: &Rc<Self>,
        name: &str,
        [title, about, yes]: [&str; 3],
        work: fn(&Client, &str) -> Result<T, ClientError>,
        then: impl Fn(&Rc<Self>, T, bool) + 'static,
        late: fn(&Rc<Self>),
    ) -> gtk::Button {
        let (dialog, body) = dialog(name, title);
        if !about.is_empty() {
            body.append(&note(about));
        }
        let row = adw::PasswordEntryRow::builder().name(format!("{name}-password"));
        let row = row.title(tr("Password")).build();
        body.append(&rows(&[row.upcast_ref()]));
        let ok = main_button(&dialog, &format!("{name}-ok"), yes);
        body.append(&ok);
        let (app, window, then) = (self.clone(), dialog.downgrade(), Rc::new(then));
        let (closer, turn, refused) =
            (Rc::downgrade(self), self.turns.get(), Rc::new(Cell::new(false)));
        let closed = refused.clone();
        dialog.connect_closed(move |_| {
            closed.set(closer.upgrade().is_some_and(|app| app.turns.get() == turn));
        });
        ok.connect_clicked(move |ok| {
            let Some(client) = app.client() else { return };
            let typed = Zeroizing::new(row.text().to_string());
            let (row, window, then) = (row.downgrade(), window.clone(), then.clone());
            let (whose, refused) = (Arc::downgrade(&client), refused.clone());
            app.background_by_or(
                ok,
                move || work(&client, &typed),
                move |app, result| {
                    if let Some(done) = app.check(result) {
                        row.upgrade().iter().for_each(|row| row.set_text(""));
                        let window = window.upgrade().filter(|w| !w.has_css_class(GOING));
                        window.iter().for_each(|window| _ = window.close());
                        then(app, done, window.is_some());
                    }
                },
                // The window was locked before the answer came. Whoever had closed the question by then has taken it back.
                move |app, result| {
                    let same = |now: Arc<Client>| whose.ptr_eq(&Arc::downgrade(&now));
                    let ours = app.resident().map_or(!app.start.is_busy(), same);
                    if result.is_ok() && ours && !refused.get() {
                        late(app);
                    }
                },
            );
        });
        dialog.present(Some(&self.window));
        ok
    }

    fn ask_words(self: &Rc<Self>) {
        let (title, yes) = (tr("Recovery words"), tr("Show"));
        self.with_password(
            "confirm",
            [title, "", yes],
            Client::words,
            |app, words, open| {
                // Whoever has closed the question does not expect the words on the screen.
                if open {
                    app.words_dialog(&words, false);
                }
            },
            |_| (),
        );
    }

    fn ask_password(self: &Rc<Self>) {
        let (dialog, body) = dialog("password", tr("Change password"));
        let row = |name: &str, title: &str| {
            adw::PasswordEntryRow::builder().name(name).title(title).build()
        };
        let old = row("password-old", tr("Old password"));
        let new = row("password-new", tr("New password"));
        let again = row("password-again", tr("New password again"));
        let save = main_button(&dialog, "password-save", tr("Change"));
        body.append(&rows(&[old.upcast_ref(), new.upcast_ref(), again.upcast_ref()]));
        body.append(&save);
        // Weak, as in the dialog of the other password.
        let (app, window, body) = (self.clone(), dialog.clone(), body.downgrade());
        save.connect_clicked(move |_| {
            let (Some(client), Some(body)) = (app.client(), body.upgrade()) else { return };
            let [old, new, again] =
                [&old, &new, &again].map(|r| Zeroizing::new(r.text().to_string()));
            if let Some(problem) = crate::start::bad_password(&new, &again) {
                return app.toast(problem);
            }
            let work = move || client.change_password(&old, &new);
            app.change_password(&window, &body, tr("Password changed"), true, work);
        });
        dialog.present(Some(&self.window));
    }

    /// Puts another password in force by what is typed in this dialog. The window may be locked before the answer comes, and
    /// the person still has to know which password is right now. `aloud`: the entrance may tell it, where anybody reads it.
    fn change_password(
        self: &Rc<Self>,
        dialog: &adw::Dialog,
        body: &gtk::Box,
        done: &'static str,
        aloud: bool,
        work: impl FnOnce() -> Result<(), ClientError> + Send + 'static,
    ) {
        // All of it: what is typed after the press would go with the dialog.
        body.set_sensitive(false);
        let (app, then) = (self.clone(), self.resident().as_ref().map(Arc::downgrade));
        let (dialog, body) = (dialog.clone(), body.downgrade());
        let hold = gio::Application::default().map(|program| program.hold());
        glib::spawn_future_local(async move {
            let Ok(result) = gio::spawn_blocking(work).await else { return };
            let _hold = hold;
            body.upgrade().iter().for_each(|body| body.set_sensitive(true));
            let now = app.resident().as_ref().map(Arc::downgrade);
            let same = now.zip(then).is_some_and(|(now, then)| now.ptr_eq(&then));
            if same && app.covered.get() && app.forget_erased() {
                return;
            }
            if same && !app.covered.get() {
                if app.check(result).is_some() {
                    dialog.close();
                    app.toast(done);
                }
                return;
            }
            // Another session, open and locked by now, is not the one it is about.
            if aloud && result.is_ok() && (same || app.resident().is_none()) {
                app.toast(done);
            }
            // The entrance has one line for everything, and of a failure it says nothing.
            if same {
                let news = app.news.borrow();
                news.borrow_mut().push(result.map_or_else(crate::tr::error, |()| done));
            }
        });
    }

    /// The password that erases everything instead of logging in.
    fn ask_duress(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        let (dialog, body) = dialog("duress", tr("Duress password"));
        body.append(&note(tr(
            "If someone forces you to open the program, give this password instead of the real \
             one. The messages, contacts and identity of this profile are erased for good, and a \
             new empty identity opens as if you had simply logged in. It works wherever the \
             program asks for the password. Other profiles stay, and the program shows that they are there. Only the 24 words bring the identity back; contacts \
             and messages cannot be recovered. Choose a password you will not type by mistake.",
        )));
        let row = |name: &str, title: &str| {
            adw::PasswordEntryRow::builder().name(name).title(title).build()
        };
        let real = row("duress-real", tr("Real password"));
        let new = row("duress-new", tr("Duress password"));
        let again = row("duress-again", tr("Duress password again"));
        body.append(&rows(&[real.upcast_ref(), new.upcast_ref(), again.upcast_ref()]));
        let save = main_button(&dialog, "duress-save", tr("Save"));
        body.append(&save);
        let set = {
            // Weak: the buttons in it hold this closure, and what was typed would stay in memory with them.
            let (app, window, body) = (self.clone(), dialog.clone(), body.downgrade());
            move |duress: Option<Zeroizing<String>>| {
                let (Some(client), Some(body)) = (app.client(), body.upgrade()) else { return };
                let real = Zeroizing::new(real.text().to_string());
                let done = if duress.is_some() {
                    tr("The duress password is set")
                } else {
                    tr("The duress password is removed")
                };
                let work = move || client.set_duress(&real, duress.as_deref().map(String::as_str));
                // Whoever asks for this password must not learn at the entrance that there is one.
                app.change_password(&window, &body, done, false, work);
            }
        };
        if client.has_duress().unwrap_or_default() {
            let off = gtk::Button::builder().name("duress-off").css_classes(["pill"]);
            let off = off.label(tr("Remove")).halign(gtk::Align::Center).build();
            let set = set.clone();
            off.connect_clicked(move |_| set(None));
            body.append(&off);
        }
        let app = self.clone();
        save.connect_clicked(move |_| {
            let [new, again] = [&new, &again].map(|r| Zeroizing::new(r.text().to_string()));
            match crate::start::bad_password(&new, &again) {
                Some(problem) => app.toast(problem),
                None => set(Some(new)),
            }
        });
        dialog.present(Some(&self.window));
    }

    fn show_code(self: &Rc<Self>) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        let Some(code) = self.check(client.safety_code(id)) else { return };
        let Some(code) = code else {
            return self.toast(tr("The contact has not replied yet"));
        };
        let (dialog, body) = dialog("code", tr("Security code"));
        body.append(&note(if qr::CAMERA {
            tr("When you meet, point your camera at the other person's code and let them scan yours. \
                Apart, compare the digits by voice. If they match, nobody stands between you. If not, do \
                not write anything important.")
        } else {
            tr("When you meet, let the other person scan your code. Apart, compare the digits by voice. If \
                they match, nobody stands between you. If not, do not write anything important.")
        }));
        let groups: Vec<&str> = code.split(' ').collect();
        let lines: Vec<String> = groups.chunks(4).map(|c| c.join(" ")).collect();
        let label = gtk::Label::builder().name("code-text").label(lines.join("\n"));
        let label = label.css_classes(["title-3", "words"]);
        let label = label.accessible_role(gtk::AccessibleRole::Presentation).build();
        // Digit by digit: otherwise a screen reader would read each group as tens of thousands.
        let digits: Vec<String> = code.chars().filter(|c| *c != ' ').map(String::from).collect();
        let groups: Vec<String> = digits.chunks(5).map(|g| g.join(" ")).collect();
        // The label would give out its text as it is, whatever it is called.
        let spoken = gtk::Box::builder().focusable(true).halign(gtk::Align::Center);
        let spoken = spoken.accessible_role(gtk::AccessibleRole::Group).build();
        spoken.append(&label);
        spoken.update_property(&[gtk::accessible::Property::Label(&groups.join(", "))]);
        body.append(&spoken);
        let verified = client.contacts();
        let verified = verified.is_ok_and(|all| all.iter().any(|c| c.id == id && c.verified));
        let switch = adw::SwitchRow::builder()
            .name("code-verified")
            .title(tr("The code matches"))
            .active(verified)
            .build();
        self.obey(&switch, move |client, on| {
            // A scanned code has been written down already.
            let all = client.contacts().unwrap_or_default();
            let done = all.iter().any(|c| c.id == id && c.verified == on);
            if done { Ok(()) } else { client.set_verified(id, on) }
        });
        // Once the code matches there is nothing left to compare.
        let compare = gtk::Box::new(gtk::Orientation::Vertical, 12);
        compare.set_visible(!switch.is_active());
        let part = compare.downgrade();
        switch.connect_active_notify(move |s| {
            if let Some(part) = part.upgrade() {
                part.set_visible(!s.is_active());
            }
        });
        body.append(&compare);
        let mark = client.safety_mark(id).ok().flatten();
        if let Some(texture) = mark.and_then(|mark| qr::draw(&mark)) {
            let picture = gtk::Picture::builder().name("code-qr").paintable(&texture);
            let picture = picture.alternative_text(tr("QR code")).height_request(200);
            compare.append(&picture.build());
        }
        let scan = gtk::Button::builder().name("code-scan").halign(gtk::Align::Center);
        let scan = scan.label(tr("Scan the code with a camera")).visible(qr::CAMERA).build();
        let (app, mark) = (self.clone(), switch.clone());
        scan.connect_clicked(move |_| {
            let (next, mark) = (app.clone(), mark.clone());
            app.scan(Rc::new(move |text, _| {
                text.starts_with("msgrsee:") && next.compare(id, text, &mark)
            }));
        });
        compare.append(&scan);
        let group = adw::PreferencesGroup::new();
        group.add(&switch);
        body.append(&group);
        dialog.present(Some(&self.window));
    }

    /// Compares the code taken from the other screen with our own. `true` means the code was read, whatever it was.
    pub(crate) fn compare(self: &Rc<Self>, id: u32, code: &str, mark: &adw::SwitchRow) -> bool {
        let Some(client) = self.client() else { return true };
        let result = client.compare(id, code);
        if let Ok(same) = result {
            mark.set_active(same);
        }
        let text = match result {
            Ok(true) => tr("The code matches: contact verified"),
            Ok(false) => tr("The code does NOT match. Someone may be standing between you"),
            Err(e) => crate::tr::error(e),
        };
        // The camera dialog closes: the words are needed in the one under it.
        let (app, before) = (self.clone(), self.turns.get());
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            if app.turns.get() == before {
                app.toast(text);
            }
        });
        true
    }

    fn ask_rename(self: &Rc<Self>) {
        let Some(id) = self.current.get() else { return };
        let (dialog, body) = dialog("rename", tr("Rename"));
        let name = adw::EntryRow::builder().name("rename-name");
        let name = name.title(tr("New name")).build();
        let known = self.client().and_then(|c| c.contacts().ok()).unwrap_or_default();
        if let Some(contact) = known.iter().find(|c| c.id == id) {
            name.set_text(&contact.name);
        }
        let save = main_button(&dialog, "rename-save", tr("Save"));
        body.append(&rows(&[&name]));
        body.append(&save);
        let (app, window, before) = (self.clone(), dialog.clone(), name.text());
        save.connect_clicked(move |_| {
            let Some(client) = app.client() else { return };
            // Everything was erased: the old name stays. Nothing was changed: a name of their own may have come meanwhile.
            let kept = name.text().trim().is_empty() || name.text().trim() == before;
            if kept || app.check(client.rename(id, &name.text())).is_some() {
                window.close();
            }
        });
        dialog.present(Some(&self.window));
    }

    pub(crate) fn ask_delete(self: &Rc<Self>, id: u32) {
        // Gone while its menu was open.
        let (Some(client), Some(_)) = (self.client(), self.marks(id)) else { return };
        let yes = tr("Delete");
        let groups = client.groups().unwrap_or_default();
        if let Some(g) = groups.iter().find(|g| g.id == id) {
            let text = if g.leads {
                tr(
                    "The group will be dissolved, and its messages and attachments will be erased on \
                     this device.",
                )
            } else {
                tr("You will leave the group, and its messages and attachments will be erased on \
                     this device.")
            };
            let title = tr("Delete the group?");
            return self
                .sure(title, text, yes, move |app, _| app.erase_chat(id, Client::remove_group));
        }
        let channels = client.channels().unwrap_or_default();
        if let Some(c) = channels.iter().find(|c| c.id == id) {
            let text = if c.mine {
                tr("The channel will end for everyone: nobody can continue it. The posts will be \
                     erased on this device; readers keep theirs.")
            } else {
                tr("The posts will be erased on this device. You can return with the same link.")
            };
            let title = tr("Delete the channel?");
            return self
                .sure(title, text, yes, move |app, _| app.erase_chat(id, Client::remove_channel));
        }
        let mut text = tr(
            "Messages and attachments will be erased on this device. Your contact keeps theirs.",
        )
        .to_owned();
        let shared = client.shared_groups(id).unwrap_or_default();
        if !shared.is_empty() {
            let still = tr(
                "You will stay together in groups and see each other's messages there: {groups}",
            );
            text += "\n\n";
            text += &fill(still, &[("groups", &shared.join(", "))]);
        }
        let title = tr("Delete the contact?");
        self.sure(title, &text, yes, move |app, _| app.erase_chat(id, Client::remove_contact));
    }

    /// Whether this person is blocked; `None`: it is no person yet, or no person at all.
    pub(crate) fn blocked(&self, id: u32) -> Option<bool> {
        let all = self.client()?.contacts().ok()?;
        all.into_iter().find(|c| c.id == id && (c.confirmed || c.blocked)).map(|c| c.blocked)
    }

    pub(crate) fn ask_block(self: &Rc<Self>, id: u32) {
        match self.blocked(id) {
            Some(false) => self.sure_block(move |client| client.block(id, true)),
            Some(true) => {
                if let Some(client) = self.client() {
                    self.check(client.block(id, false));
                }
            }
            None => {}
        }
    }

    /// Everybody of whom nothing is shown, and the way back.
    fn ask_blocked(self: &Rc<Self>) {
        // Unread, the list would say that there is nobody.
        let Some(all) = self.client().and_then(|client| self.check(client.blocked())) else {
            return;
        };
        let first = Cell::new(Some(all));
        let (dialog, body) = dialog("blocked", tr("Blocked"));
        body.append(&note(tr("People whose messages you do not see")));
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None);
        let list = list.css_classes(["boxed-list"]).build();
        let none = note(tr("You have not blocked anyone"));
        none.set_margin_top(18);
        none.set_margin_bottom(18);
        none.set_xalign(0.5);
        list.set_placeholder(Some(&none));
        body.append(&list);
        let rows =
            RefCell::new(Vec::<(Fingerprint, gtk::Revealer, adw::Avatar, gtk::Label)>::new());
        let app = Rc::downgrade(self);
        let draw = move || {
            let Some(app) = app.upgrade() else { return };
            let Some(client) = app.client() else { return };
            let all = first.take().or_else(|| app.check(client.blocked()));
            let Some(all) = all else { return };
            let mut rows = rows.borrow_mut();
            rows.retain(|(peer, slide, ..)| {
                let stays = all.iter().any(|b| b.peer == *peer);
                if !stays {
                    slide.set_reveal_child(false);
                }
                stays
            });
            for (at, b) in all.iter().enumerate() {
                if !rows.iter().any(|(peer, ..)| *peer == b.peer) {
                    let (slide, avatar, name) = app.blocked_row(b.peer);
                    list.insert(&slide, i32::try_from(at).unwrap_or(-1));
                    slide.set_reveal_child(true);
                    rows.push((b.peer, slide, avatar, name));
                }
                let drawn = rows.iter().find(|(peer, ..)| *peer == b.peer);
                if let Some((_, _, avatar, name)) = drawn {
                    name.set_label(&b.name);
                    avatar.set_text(Some(&b.name));
                    avatar.set_custom_image(b.photo.and_then(|f| app.face(f.blob)).as_ref());
                }
            }
        };
        self.keep("blocked", &dialog, Rc::new(draw));
    }

    fn blocked_row(self: &Rc<Self>, peer: Fingerprint) -> (gtk::Revealer, adw::Avatar, gtk::Label) {
        let avatar = adw::Avatar::new(40, None, true);
        let name = gtk::Label::builder().xalign(0.0).hexpand(true);
        let name = name.ellipsize(gtk::pango::EllipsizeMode::End).build();
        let free = gtk::Button::builder().name("blocked-free").label(tr("Unblock"));
        let free = free.valign(gtk::Align::Center).build();
        // Which of them: a screen reader would say the same word for everybody.
        free.update_relation(&[gtk::accessible::Relation::DescribedBy(&[name.upcast_ref()])]);
        let app = Rc::downgrade(self);
        free.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            app.client().iter().for_each(|client| _ = app.check(client.block_person(&peer, false)));
        });
        let row = gtk::Box::builder().spacing(12).margin_top(8).margin_bottom(8);
        let row = row.margin_start(12).margin_end(12).build();
        [avatar.upcast_ref::<gtk::Widget>(), name.upcast_ref(), free.upcast_ref()]
            .iter()
            .for_each(|part| row.append(*part));
        let slide = gtk::Revealer::builder().child(&row).build();
        slide.connect_child_revealed_notify(|slide| {
            if !slide.reveals_child()
                && let Some(row) = slide.parent()
                && let Some(list) = row.parent().and_downcast::<gtk::ListBox>()
            {
                list.remove(&row);
            }
        });
        (slide, avatar, name)
    }

    pub(crate) fn sure_block(
        self: &Rc<Self>,
        block: impl Fn(&Client) -> Result<(), ClientError> + 'static,
    ) {
        let text = tr(
            "Nothing from them will be shown any more, in common groups either. They are not told about it.",
        );
        let then = move |app: &Rc<Self>, client: &Client| _ = app.check(block(client));
        self.sure(tr("Block this person?"), text, tr("Block"), then);
    }

    /// The letter is written in the person's own mail program: the app sends nothing itself.
    pub(crate) fn report(self: &Rc<Self>) {
        let text = tr(
            "Your mail app will open with a letter to us. It goes without Tor, and we will see your mail \
             address. We do not have your messages and cannot erase them from other devices, so write what \
             happened, and add a picture if you want.",
        );
        let plain = adw::ResponseAppearance::Default;
        let answers = [
            ("copy", tr("Copy"), plain),
            ("write", tr("Write a letter"), adw::ResponseAppearance::Suggested),
        ];
        self.choose(tr("Report"), &format!("{text}\n\n{COMPLAINTS}"), &answers, |app, answer| {
            if answer == "copy" {
                return app.window.clipboard().set_text(COMPLAINTS);
            }
            app.launch(&format!("mailto:{COMPLAINTS}?subject=Pwnger"));
        });
    }

    /// Wiping a long history takes a while.
    fn erase_chat(self: &Rc<Self>, id: u32, remove: fn(&Client, u32) -> Result<(), ClientError>) {
        let Some(client) = self.client() else { return };
        self.background(
            move || remove(&client, id),
            move |app, result| {
                if app.check(result).is_some() {
                    app.chat_gone(id);
                }
            },
        );
    }
}
