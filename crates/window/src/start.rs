//! Login: a new identity, recovery from 24 words, the password of an existing database.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Weak;
use std::time::{Duration, Instant};

use adw::prelude::*;
use msgr_core::client::{Client, ClientError, Options};
use msgr_core::db::DbError;
use msgr_core::identity::Seed;
use zeroize::Zeroizing;

use crate::cover::finger_words;
use crate::dialogs::{notice, outlive_layout};
use crate::tr::{languages, tr};
use crate::welcome::{HELLO, PASSWORD, PROFILE, Welcome, agreement};
use crate::{App, icon_button, leave_corner, profiles, wipe};

const MIN_PASSWORD: usize = 8;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Unlock,
    /// The database is open, and the window over it is locked.
    Locked,
    Create,
    Restore,
}

pub struct Start {
    pub page: adw::ToolbarView,
    status: adw::StatusPage,
    words: adw::EntryRow,
    pub password: adw::PasswordEntryRow,
    again: adw::PasswordEntryRow,
    /// The backup file, if there is one.
    copy: adw::ActionRow,
    chosen: RefCell<Option<PathBuf>>,
    submit: gtk::Button,
    pub finger: gtk::Button,
    switch: gtk::Button,
    /// Another account, and the name of this one.
    pub profiles: gtk::MenuButton,
    pub whose: gtk::Label,
    /// Under the form of recovery: who has the words does not go through the first pages.
    agreement: gtk::Box,
    pub welcome: Welcome,
    pub language: gtk::DropDown,
    pub notice: gtk::Label,
    mode: Cell<Mode>,
    /// The password is forgotten: a new database takes the place of the old one, which is set aside.
    pub over: Cell<bool>,
    /// The screen was locked while the login was still going on.
    pub left: Cell<bool>,
    /// A PIN under duress is opening a new identity: the title of the field and whether the finger is offered. If the screen
    /// is locked meanwhile, this page goes on looking locked, as after an ordinary PIN.
    pub covers: Cell<Option<(gtk::glib::GString, bool)>>,
    /// The identity was made behind a locked screen: its 24 words are still to be shown.
    pub untold: Cell<bool>,
}

impl Start {
    pub fn new() -> Self {
        let words = adw::EntryRow::builder()
            .name("words")
            .title(tr("24 words separated by spaces"))
            .build();
        let password = adw::PasswordEntryRow::builder().name("password").title(tr("Password"));
        let password = password.build();
        let again =
            adw::PasswordEntryRow::builder().name("again").title(tr("Password again")).build();
        let form = adw::PreferencesGroup::new();
        form.add(&words);
        form.add(&password);
        form.add(&again);
        let copy = adw::ActionRow::builder().name("copy").activatable(true).build();
        copy.add_suffix(&gtk::Image::from_icon_name("document-open-symbolic"));
        form.add(&copy);
        let submit = gtk::Button::builder()
            .name("submit")
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let finger = icon_button("finger", "auth-fingerprint-symbolic", finger_words().0);
        finger.set_valign(gtk::Align::Center);
        finger.set_css_classes(&["circular", "finger"]);
        let open = gtk::Box::builder().spacing(12).halign(gtk::Align::Center).build();
        open.append(&submit);
        open.append(&finger);
        let switch = gtk::Button::builder()
            .name("switch")
            .halign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let agreement = agreement();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let notice = notice();
        notice.set_margin_bottom(0);
        body.append(&form);
        body.append(&notice);
        body.append(&agreement);
        body.append(&open);
        body.append(&switch);
        let status = adw::StatusPage::builder()
            .icon_name("system-lock-screen-symbolic")
            // Otherwise the way to the 24 words is below the edge of a small window.
            .css_classes(["compact"])
            .child(&adw::Clamp::builder().maximum_size(420).child(&body).build())
            .build();
        let welcome = Welcome::new(&status);
        let page = adw::ToolbarView::builder().content(&welcome.pages).build();
        // Every language is written in itself: the list is for those who cannot read the rest.
        let names: Vec<&str> = languages().into_iter().map(|(_, name)| name).collect();
        let language = gtk::DropDown::from_strings(&names);
        language.set_widget_name("language");
        language.set_tooltip_text(Some(tr("Language")));
        // The page says itself where we are, and a narrow window has no room for both.
        let header = adw::HeaderBar::builder().show_title(false).build();
        leave_corner(&header);
        header.pack_end(&language);
        header.pack_start(&welcome.back);
        page.add_top_bar(&header);
        page.add_top_bar(&welcome.bar);
        let whose = gtk::Label::new(None);
        let profiles = profiles::button("profiles-start", Some(&whose));
        profiles.set_halign(gtk::Align::Start);
        profiles.set_direction(gtk::ArrowType::Up);
        let corner = gtk::Box::builder().margin_start(12).margin_bottom(10).build();
        corner.append(&profiles);
        page.add_bottom_bar(&corner);
        let mode = Cell::new(Mode::Unlock);
        let over = Cell::default();
        let chosen = RefCell::default();
        Self {
            page,
            status,
            words,
            password,
            again,
            copy,
            chosen,
            submit,
            finger,
            switch,
            profiles,
            whose,
            agreement,
            welcome,
            language,
            notice,
            mode,
            over,
            left: Cell::default(),
            covers: Cell::default(),
            untold: Cell::default(),
        }
    }

    pub(crate) fn choose(&self, copy: Option<PathBuf>) {
        let name = copy.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy());
        // The file name came from outside: markup in it is not interpreted.
        self.copy.set_use_markup(false);
        self.copy.set_subtitle(name.as_deref().unwrap_or_default());
        self.copy.set_title(if copy.is_some() {
            tr("File chosen")
        } else {
            tr("I have a backup file")
        });
        self.chosen.replace(copy);
    }

    pub fn set_mode(&self, mode: Mode) {
        self.mode.set(mode);
        self.words.set_visible(mode == Mode::Restore);
        self.copy.set_visible(mode == Mode::Restore);
        self.again.set_visible(matches!(mode, Mode::Create | Mode::Restore));
        self.finger.set_visible(false);
        self.agreement.set_visible(mode == Mode::Restore);
        // The first page leads to the words.
        self.switch.set_visible(mode != Mode::Create);
        self.look(mode);
    }

    /// Only what the page says.
    pub fn look(&self, mode: Mode) {
        self.name_field(false);
        self.offer_languages(mode);
        let (title, about, button) = match mode {
            Mode::Unlock => (
                tr("Enter the password"),
                tr("The database on this device is encrypted"),
                tr("Unlock"),
            ),
            Mode::Locked => (
                tr("Locked"),
                tr(
                    "Messages keep arriving. Logging out erases the keys from memory and closes the program",
                ),
                tr("Unlock"),
            ),
            Mode::Create => (
                tr("New password"),
                tr(
                    "It opens the messages on this device. If you forget it, nobody can bring it back.",
                ),
                tr("Create"),
            ),
            Mode::Restore => (
                tr("Recovery"),
                tr("The words bring back your identity. Only a backup file brings back the chats"),
                tr("Restore"),
            ),
        };
        self.status.set_title(title);
        self.status.set_description(Some(about));
        self.submit.set_label(button);
        self.switch.set_label(match mode {
            Mode::Unlock => tr("Forgot the password?"),
            Mode::Locked => tr("Log out"),
            Mode::Create => "",
            Mode::Restore => tr("Create a new identity"),
        });
    }

    pub fn name_field(&self, pin: bool) {
        self.password.set_title(if pin { tr("PIN or password") } else { tr("Password") });
    }

    /// The pages of a new identity, from the greeting to the password.
    pub fn go(&self, step: usize) {
        self.set_mode(Mode::Create);
        self.show(step, false);
        if step == PASSWORD {
            self.password.grab_focus();
        }
    }

    pub fn restore(&self) {
        self.set_mode(Mode::Restore);
        self.show(PASSWORD, true);
        self.words.grab_focus();
    }

    fn show(&self, step: usize, alone: bool) {
        self.welcome.show(step, alone);
        self.offer_languages(self.mode.get());
    }

    /// Another language opens the window anew, without what has been typed on the way.
    fn offer_languages(&self, mode: Mode) {
        self.language.set_visible(self.welcome.step() == HELLO || mode == Mode::Unlock);
    }

    /// The label for errors on the page that is shown. The first two have nothing to fill in and no label.
    pub fn place(&self) -> Option<&gtk::Label> {
        match self.welcome.step() {
            PASSWORD => Some(&self.notice),
            PROFILE => Some(&self.welcome.notice),
            _ => None,
        }
    }

    pub fn back(&self) {
        // The button is out of sight on the first page, the key is not.
        if self.mode.get() == Mode::Create && self.submit.is_sensitive() {
            self.go(self.welcome.step().saturating_sub(1));
        }
    }

    /// The database is being opened or made. The language opens another window, and that one would not know of it.
    /// What was typed is being looked at.
    pub(crate) fn show_language(&self, tag: &str) {
        let now = languages().iter().position(|(one, _)| *one == tag);
        self.language.set_selected(now.and_then(|i| i.try_into().ok()).unwrap_or(0));
    }

    pub fn is_busy(&self) -> bool {
        !self.submit.is_sensitive()
    }

    pub fn busy(&self, on: bool) {
        self.submit.set_sensitive(!on);
        // What is being made has its password already: another one typed now would be lost.
        let open = !on || matches!(self.mode.get(), Mode::Unlock | Mode::Locked);
        self.words.set_editable(open);
        for row in [&self.password, &self.again] {
            row.set_editable(open);
        }
        self.language.set_sensitive(!on);
        self.switch.set_sensitive(!on);
        self.profiles.set_sensitive(!on);
        self.finger.set_sensitive(!on);
        self.copy.set_sensitive(!on);
        self.welcome.back.set_sensitive(!on);
    }

    pub fn clear(&self) {
        for row in [&self.password, &self.again] {
            wipe(row);
        }
        wipe(&self.words);
        self.choose(None);
        self.notice.set_label("");
        self.welcome.clear();
    }
}

impl App {
    pub(crate) fn show_start(&self) {
        let exists = self.db.exists();
        // Before the first account there is nothing to choose from.
        self.start.profiles.set_visible(!profiles::all(&self.config.db).is_empty());
        self.start.clear();
        self.start.over.set(false);
        self.pages.set_visible_child_name("start");
        if exists {
            self.start.set_mode(Mode::Unlock);
            self.start.show(PASSWORD, true);
            self.start.password.grab_focus();
        } else {
            self.start.go(HELLO);
        }
    }

    /// The same page over a database that is open.
    pub(crate) fn show_cover(&self, pin: bool) {
        self.start.clear();
        self.start.profiles.set_visible(self.settings.borrow().switching);
        self.pages.set_visible_child_name("start");
        self.start.set_mode(Mode::Locked);
        self.start.name_field(pin);
        self.start.show(PASSWORD, true);
        self.start.password.grab_focus();
    }

    /// The screen has been locked while this page stood there: what was typed goes, and nothing opens behind it.
    pub(crate) fn leave_start(&self) {
        self.unask_finger();
        self.start.clear();
        self.forget_copied();
        self.choosing.set(None);
        self.picker.borrow().cancel();
        let creating = self.start.is_busy();
        self.start.left.set(creating);
        if !creating {
            // A photo that is still being prepared is nobody's any more.
            self.turns.set(self.turns.get().wrapping_add(1));
            if self.start.mode.get() == Mode::Create {
                // The profile is empty again, and that must be seen before the password.
                self.start.go(HELLO);
            }
        }
    }

    pub(crate) fn connect_start(self: &Rc<Self>) {
        let act = self.act(|app| match app.start.mode.get() {
            Mode::Unlock => app.ask_forgotten(),
            Mode::Locked => app.leave(),
            Mode::Create => {}
            Mode::Restore => app.start.go(HELLO),
        });
        self.start.switch.connect_clicked(move |_| act());
        let act = self.act(|app| {
            app.pick(&gtk::FileDialog::new(), false, |app, file| app.start.choose(file.path()));
        });
        self.start.copy.connect_activated(move |_| act());
        let act = self.act(App::submit);
        self.start.submit.connect_clicked(move |_| act());
        let act = self.act(App::ask_finger);
        self.start.finger.connect_clicked(move |_| act());
        self.start.show_language(self.settings.borrow().language);
        let act = self.act(|app| {
            let chosen = languages().get(app.start.language.selected() as usize).map(|l| l.0);
            let now = app.settings.borrow().language;
            if let Some(tag) = chosen.filter(|tag| *tag != now) {
                drop(app.switch_language(tag));
            }
        });
        self.start.language.connect_selected_notify(move |_| act());
        let act = self.act(|app| {
            app.start.password.grab_focus();
        });
        self.start.words.connect_entry_activated(move |_| act());
        let act = self.act(|app| {
            if matches!(app.start.mode.get(), Mode::Unlock | Mode::Locked) {
                app.submit();
            } else {
                app.start.again.grab_focus();
            }
        });
        self.start.password.connect_entry_activated(move |_| act());
        let act = self.act(App::submit);
        self.start.again.connect_entry_activated(move |_| act());
    }

    /// Without the password nobody can open the database. Its file stays: the password may yet be remembered.
    fn ask_forgotten(self: &Rc<Self>) {
        let dialog = adw::AlertDialog::new(
            Some(tr("Start over?")),
            Some(tr(
                "Messages cannot be opened without the password, and it cannot be recovered. \
                 The 24 words bring back the identity; only a backup file brings back contacts and \
                 messages. Keep the old database if the password may yet come to mind: it stays next \
                 to the new one.",
            )),
        );
        dialog.add_responses(&[
            ("cancel", tr("Cancel")),
            ("again", tr("Keep the old database")),
            ("erase", tr("Delete for good")),
        ]);
        dialog.set_response_appearance("erase", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("cancel");
        outlive_layout(&dialog);
        let app = self.clone();
        dialog.connect_response(Some("again"), move |_, _| {
            app.start.clear();
            app.start.over.set(true);
            app.start.restore();
        });
        let app = self.clone();
        dialog.connect_response(Some("erase"), move |_, _| {
            let title = tr("Delete everything for good?");
            let text = tr("The database of this profile, its keys and the earlier databases are erased from the \
                 computer. After that even the right password brings nothing back.");
            app.sure_of(title, text, tr("Delete for good"), App::erase_all);
        });
        dialog.present(Some(&self.window));
    }

    pub(crate) fn submit(self: &Rc<Self>) {
        let s = &self.start;
        // Enter works even while the button is already waiting for an answer.
        if !s.submit.is_sensitive() {
            return;
        }
        s.notice.set_label("");
        let (mode, over) = (s.mode.get(), s.over.get());
        let password = Zeroizing::new(s.password.text().to_string());
        if mode == Mode::Locked {
            return self.try_cover(password);
        }
        if mode != Mode::Unlock
            && let Some(problem) = bad_password(&password, &s.again.text())
        {
            return self.toast(problem);
        }
        let words = (mode == Mode::Restore).then(|| Zeroizing::new(s.words.text().to_string()));
        let copy = s.chosen.borrow().clone().filter(|_| mode == Mode::Restore);
        let (shown, back) = (password.clone(), copy.is_some());
        let (path, options) = (self.db.clone(), self.config.options.clone());
        let closing = self.closing();
        s.busy(true);
        let work = move || match mode {
            Mode::Unlock => open(&closing, &path, &password, options),
            _ => {
                let copy = copy.as_deref();
                create(&closing, &path, &password, words.as_ref(), copy, options, over)
            }
        };
        let me = (mode == Mode::Create).then(|| s.welcome.me());
        let untold = mode == Mode::Unlock && s.untold.get();
        let work = move || {
            let client = work()?;
            if me.is_none() && (!untold || client.replaced()) {
                return Ok((client, None));
            }
            // The identity is there already: a photo that did not fit on the disk must not lose it.
            let told = me.map_or(Ok(()), |me| me.tell(&client));
            let words = client.words(&shown)?;
            Ok((client, Some((words, told))))
        };
        self.background(work, move |app, result| {
            app.start.busy(false);
            // After a PIN under duress it still looks locked, and so it fades out.
            if result.is_err() {
                app.start.set_mode(app.start.mode.get());
            }
            let (left, covers) = (app.start.left.take(), app.start.covers.take());
            if matches!(result, Err(ClientError::Db(DbError::Exists | DbError::Missing))) {
                // Another window has made it meanwhile, or deleted it: this page would say so for ever.
                app.show_start();
            } else if left && result.is_err() && app.start.mode.get() == Mode::Create {
                // The profile is gone with the rest, and that must be seen before the password.
                app.start.go(HELLO);
            }
            if left && result.is_err() && mode == Mode::Unlock && covers.is_none() {
                // It is not told to whoever is there now.
                return;
            }
            let Some((client, words)) = app.check(result) else { return };
            app.start.untold.set(left && words.is_some());
            if mode != Mode::Unlock || client.replaced() {
                // It was about the chats that were here before.
                app.news.take();
            }
            if left {
                if let Some((asks, finger)) = covers {
                    // Without the crossfade: the chats must not be seen even for a moment.
                    let smooth = app.pages.transition_duration();
                    app.pages.set_transition_duration(0);
                    app.open_session(client);
                    app.lock();
                    app.pages.set_transition_duration(smooth);
                    app.start.password.set_title(&asks);
                    app.start.finger.set_visible(finger);
                    return;
                }
                drop(client);
                if back {
                    let words = tr("Your chats are back. Erase the database on the old device");
                    app.news.borrow().borrow_mut().push(words);
                }
                // Another mode needs another page. On this one they may be typing already.
                if mode != Mode::Unlock {
                    app.show_start();
                }
                return;
            }
            app.start.clear();
            app.open_session(client);
            if let Some((words, told)) = words {
                app.words_dialog(&words, true);
                // In the dialog: under it nobody would see that.
                app.check(told);
            }
            if back {
                app.toast(tr("Your chats are back. Erase the database on the old device"));
            }
        });
    }
}

pub fn bad_password(password: &str, again: &str) -> Option<&'static str> {
    if password.chars().count() < MIN_PASSWORD {
        return Some(tr("At least 8 characters are needed"));
    }
    (password != again).then(|| tr("Passwords do not match"))
}

/// The previous session closes the database when its background work ends: photos, a password check.
fn open(
    closing: &Weak<Client>,
    path: &Path,
    password: &str,
    options: Options,
) -> Result<Client, ClientError> {
    once_closed(closing, || Client::open(path, password, options.clone()))
}

pub fn once_closed<T>(
    closing: &Weak<Client>,
    open: impl Fn() -> Result<T, ClientError>,
) -> Result<T, ClientError> {
    // Not free within 10 seconds: below, the person will see that the database is busy.
    for _ in 0..200 {
        if closing.strong_count() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // The count is already zero, but the file is still closing.
    let since = Instant::now();
    loop {
        match open() {
            Err(ClientError::Db(DbError::Busy)) if since.elapsed() < Duration::from_secs(3) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

/// Neighbors on the computer have no need to know even the size of the files inside.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut make = std::fs::DirBuilder::new();
    make.recursive(true);
    // On Windows the folder of a person's programs is already closed to the others.
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(dir)
}

fn create(
    closing: &Weak<Client>,
    path: &Path,
    password: &str,
    words: Option<&Zeroizing<String>>,
    copy: Option<&Path>,
    options: Options,
    over: bool,
) -> Result<Client, ClientError> {
    let seed = match words {
        Some(w) => Seed::from_words(w)?,
        None => Seed::generate()?,
    };
    if let Some(dir) = path.parent() {
        private_dir(dir).map_err(DbError::from)?;
    }
    if over {
        return once_closed(closing, || {
            Client::replace(path, password, &seed, copy, options.clone())
        });
    }
    match copy {
        Some(from) => Client::restore(path, password, &seed, from, options),
        None => Client::create(path, password, &seed, options),
    }
}
