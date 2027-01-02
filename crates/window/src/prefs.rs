//! The settings: one window with pages.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use msgr_words::first::Paper;

use crate::App;
use crate::cover::finger_words;
use crate::dialogs::outlive_layout;
use crate::profiles;
use crate::settings::MINUTES;
use crate::signs;
use crate::tr::tr;

/// A row that opens something.
pub fn leads(action: &str, icon: &str, title: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).activatable(true).action_name(action);
    let row = row.name(action).build();
    row.add_prefix(&signs::picture(icon));
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row
}

/// A switch, and what was read or written last: it may show something else only while that is being changed.
type Known = (adw::SwitchRow, Rc<Cell<Option<bool>>>);

fn page(name: &str, icon: &str, title: &str) -> adw::PreferencesPage {
    adw::PreferencesPage::builder().name(name).icon_name(icon).title(title).build()
}

impl App {
    pub(crate) fn ask_settings(self: &Rc<Self>) {
        self.show_settings("general");
    }

    pub(crate) fn ask_connection(self: &Rc<Self>) {
        self.show_settings("connection");
    }

    fn show_settings(self: &Rc<Self>, at: &str) {
        let window = adw::PreferencesDialog::builder().name("settings").title(tr("Settings"));
        let window = window.content_width(640).content_height(620).build();
        outlive_layout(&window);
        let general = page("general", "preferences-system-symbolic", tr("General"));
        let link = page("connection", "network-wireless-symbolic", tr("Connection"));
        let safety = page("security", "security-high-symbolic", tr("Security"));
        let about = page("about", "help-about-symbolic", tr("About"));
        let profile = self.general_page(&general);
        self.link_page(&link);
        let own = self.link.borrow().as_ref().map(|link| link.state.downgrade());
        let finger = self.safety_page(&safety);
        about_page(&about);
        let pages = [general, link, safety, about];
        pages.iter().for_each(|page| window.add(page));
        window.connect_visible_page_notify(move |window| {
            // The page that has come rises into its place.
            for page in &pages {
                if window.visible_page().as_ref() == Some(page) {
                    page.add_css_class("comes");
                } else {
                    page.remove_css_class("comes");
                }
            }
        });
        window.set_visible_page_name(at);
        let app = Rc::downgrade(self);
        window.connect_closed(move |_| {
            let own = own.as_ref().and_then(gtk::glib::WeakRef::upgrade);
            if let Some(app) = app.upgrade() {
                // Another one may have been opened already.
                app.link.borrow_mut().take_if(|link| own.as_ref() == Some(&link.state));
            }
        });
        let app = Rc::downgrade(self);
        let draw = move || {
            let Some(app) = app.upgrade() else { return };
            let Some(client) = app.client() else { return };
            // Unread it stays as it was known last.
            if let Ok(on) = client.takes_finger() {
                let (row, known) = &finger;
                known.set(Some(on));
                row.set_active(on);
                row.set_sensitive(true);
            }
            let Ok(card) = client.card() else { return };
            let (row, avatar) = &profile;
            let named = !card.name.is_empty();
            row.set_title(if named { &card.name } else { tr("Your profile") });
            row.set_subtitle(&card.about);
            avatar.set_text(Some(&card.name));
            avatar.set_custom_image(card.photo.and_then(|f| app.face(f.blob)).as_ref());
        };
        self.keep("settings", window.upcast_ref(), Rc::new(draw));
    }

    fn general_page(self: &Rc<Self>, page: &adw::PreferencesPage) -> (adw::ActionRow, adw::Avatar) {
        let now = self.settings.borrow().clone();
        let own = adw::PreferencesGroup::new();
        let avatar = adw::Avatar::new(48, None, true);
        let profile = adw::ActionRow::builder().name("win.profile").use_markup(false);
        let profile = profile.activatable(true).action_name("win.profile").title_lines(1).build();
        profile.add_prefix(&avatar);
        // To the right of the line one's profile is looked at, to the left it is changed for another.
        let line = gtk::Separator::new(gtk::Orientation::Vertical);
        line.set_margin_top(12);
        line.set_margin_bottom(12);
        profile.add_prefix(&line);
        let other = profiles::button("profiles", None);
        other.set_valign(gtk::Align::Center);
        self.connect_profiles(&other);
        profile.add_prefix(&other);
        profile.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        own.add(&profile);
        own.add(&leads("win.stories", "starred-symbolic", tr("Stories")));
        page.add(&own);

        let kinds =
            [tr("Nothing"), tr("Just that a message arrived"), tr("Name"), tr("Name and text")];
        let notify = adw::ComboRow::builder()
            .name("settings-notify")
            .title(tr("What notifications show"))
            .subtitle(tr(
                "The desktop, and anyone looking at the screen, can see the name and the text",
            ))
            .model(&gtk::StringList::new(&kinds))
            .selected(u32::try_from(now.notify).unwrap_or(1))
            .build();
        let app = Rc::downgrade(self);
        notify.connect_selected_notify(move |row| {
            let (Some(app), kind) = (app.upgrade(), row.selected()) else { return };
            app.change_settings(|all| all.notify = i32::try_from(kind).unwrap_or(1));
        });
        let blur = adw::SwitchRow::builder()
            .name("settings-blur")
            .title(tr("Blur photos"))
            .subtitle(tr("A photo in a chat opens when you click it"))
            .active(now.blur)
            .build();
        let app = Rc::downgrade(self);
        blur.connect_active_notify(move |s| {
            let Some(app) = app.upgrade() else { return };
            app.change_settings(|all| all.blur = s.is_active());
            app.show_messages();
        });
        let background = adw::SwitchRow::builder()
            .name("settings-background")
            .title(tr("Keep running when the window is closed"))
            .subtitle(tr("Messages keep arriving. Starting the program again brings the window back, and Ctrl+Q or ⌘Q ends it"))
            .active(now.background)
            .visible(self.is_found())
            .build();
        let app = Rc::downgrade(self);
        background.connect_active_notify(move |s| {
            let Some(app) = app.upgrade() else { return };
            app.change_settings(|all| all.background = s.is_active());
        });
        let group = adw::PreferencesGroup::new();
        group.add(&notify);
        group.add(&blur);
        group.add(&background);
        group.add(&leads("win.tongues", crate::tongues::SIGN, tr("Translation")));
        page.add(&group);
        (profile, avatar)
    }

    fn safety_page(self: &Rc<Self>, page: &adw::PreferencesPage) -> Known {
        let now = self.settings.borrow().clone();
        let names = [tr("Never"), tr("1 minute"), tr("5 minutes"), tr("15 minutes"), tr("1 hour")];
        let after = adw::ComboRow::builder()
            .name("settings-after")
            .title(tr("Lock when idle"))
            .model(&gtk::StringList::new(&names))
            .build();
        let chosen = MINUTES.iter().position(|m| *m == now.lock_after).unwrap_or(0);
        after.set_selected(u32::try_from(chosen).unwrap_or(0));
        let app = Rc::downgrade(self);
        after.connect_selected_notify(move |row| {
            let minutes = MINUTES.get(row.selected() as usize);
            if let (Some(app), Some(minutes)) = (app.upgrade(), minutes) {
                app.change_settings(|s| s.lock_after = *minutes);
            }
        });
        let screen = adw::SwitchRow::builder()
            .name("settings-screen")
            .title(tr("Lock when the screen locks"))
            .subtitle(tr("And when the computer goes to sleep"))
            .active(now.lock_with_screen)
            .build();
        let app = Rc::downgrade(self);
        screen.connect_active_notify(move |s| {
            let Some(app) = app.upgrade() else { return };
            app.change_settings(|all| all.lock_with_screen = s.is_active());
        });
        let switching = adw::SwitchRow::builder()
            .name("settings-switching")
            .title(tr("Switch the profile from the locked window"))
            .subtitle(tr("Its button is in the corner. Switching logs out of this profile"))
            .active(now.switching)
            .build();
        let app = Rc::downgrade(self);
        switching.connect_active_notify(move |s| {
            let Some(app) = app.upgrade() else { return };
            app.change_settings(|all| all.switching = s.is_active());
        });
        let concealed = adw::SwitchRow::builder()
            .name("settings-concealed")
            .title(tr("Hide the window from screenshots"))
            .subtitle(if cfg!(target_os = "macos") {
                tr("Since macOS 15.4 programs that record the screen may see it all the same")
            } else {
                tr("And from recordings of the screen and assistants that look at it")
            })
            .active(now.concealed)
            // Where the system cannot do that, the switch would lie.
            .visible(self.config.conceal.is_some())
            .build();
        let app = Rc::downgrade(self);
        concealed.connect_active_notify(move |s| {
            let Some(app) = app.upgrade() else { return };
            app.change_settings(|all| all.concealed = s.is_active());
            app.conceal();
        });
        let group = adw::PreferencesGroup::builder().description(tr("While the window is locked, messages keep arriving and the keys stay in memory. Logging out on the \
             locked window erases them. The language is changed on the sign-in screen: log out to get there."));
        let group = group.build();
        group.add(&after);
        group.add(&screen);
        group.add(&switching);
        group.add(&concealed);
        let finger = self.finger_row();
        group.add(&finger.0);
        group.add(&leads("win.pin", "dialog-password-symbolic", tr("PIN of the locked window…")));
        group.add(&leads("win.lock", "system-lock-screen-symbolic", tr("Lock now")));
        page.add(&group);

        let group = adw::PreferencesGroup::new();
        for (action, icon, title) in [
            ("win.password", "dialog-password-symbolic", tr("Change password…")),
            ("win.duress", "dialog-warning-symbolic", tr("Duress password…")),
            ("win.duress-pin", "dialog-warning-symbolic", tr("Duress PIN…")),
            ("win.words", "text-x-generic-symbolic", tr("Recovery words…")),
            ("win.backup", "document-save-symbolic", tr("Backup…")),
        ] {
            group.add(&leads(action, icon, title));
        }
        page.add(&group);

        let group = adw::PreferencesGroup::new();
        let blocked = leads("win.blocked", "action-unavailable-symbolic", tr("Blocked"));
        blocked.set_subtitle(tr("People whose messages you do not see"));
        group.add(&blocked);
        page.add(&group);

        let group = adw::PreferencesGroup::builder()
            .description(tr("For when you forgot the password of hidden chats."))
            .build();
        let drop = leads("win.drop-hidden", "user-trash-symbolic", tr("Delete hidden chats…"));
        drop.add_css_class("error");
        group.add(&drop);
        page.add(&group);

        let group = adw::PreferencesGroup::new();
        let erase = leads("win.erase", "user-trash-symbolic", tr("Delete the account…"));
        erase.add_css_class("error");
        group.add(&erase);
        page.add(&group);
        finger
    }

    /// Seen only where there is a reader that knows the person: elsewhere the switch would lie.
    fn finger_row(self: &Rc<Self>) -> Known {
        let on = self.client().and_then(|client| client.takes_finger().ok());
        let (title, about) = finger_words();
        let row = adw::SwitchRow::builder().name("settings-finger").title(title).subtitle(about);
        let row = row.active(on == Some(true)).sensitive(on.is_some()).visible(false).build();
        let known = Rc::new(Cell::new(on));
        let (app, now) = (Rc::downgrade(self), known.clone());
        row.connect_active_notify(move |row| {
            let Some(app) = app.upgrade() else { return };
            let Some(client) = app.client().filter(|_| now.get() != Some(row.is_active())) else {
                return;
            };
            if !row.is_active() {
                // Not written: it still opens the window, and the switch must not deny that.
                if app.check(client.set_finger(None)).is_some() {
                    now.set(Some(false));
                } else {
                    row.set_active(true);
                }
            } else {
                // It comes on after the password.
                row.set_active(false);
                let (row, now) = (row.downgrade(), now.clone());
                app.ask_to_let_finger(move || {
                    now.set(Some(true));
                    row.upgrade().iter().for_each(|row| row.set_active(true));
                });
            }
        });
        if let Some(finger) = self.config.finger {
            let row = row.downgrade();
            glib::spawn_future_local(async move {
                let ready = (finger.ready)().await;
                row.upgrade().iter().for_each(|row| row.set_visible(ready));
            });
        }
        (row, known)
    }
}

fn about_page(page: &adw::PreferencesPage) {
    let logo = crate::welcome::emblem(96);
    let name = gtk::Label::builder().label("Pwnger").css_classes(["title-1"]).build();
    let version = gtk::Label::builder().label(env!("CARGO_PKG_VERSION"));
    let version = version.css_classes(["dim-label"]).build();
    let top = gtk::Box::new(gtk::Orientation::Vertical, 6);
    [logo.upcast_ref::<gtk::Widget>(), name.upcast_ref(), version.upcast_ref()]
        .iter()
        .for_each(|part| top.append(*part));
    let group = adw::PreferencesGroup::new();
    group.add(&top);
    page.add(&group);
    let papers = adw::PreferencesGroup::new();
    for (paper, action) in [(Paper::Privacy, "win.privacy"), (Paper::Terms, "win.terms")] {
        papers.add(&leads(action, "text-x-generic-symbolic", paper.title()));
    }
    page.add(&papers);
}
