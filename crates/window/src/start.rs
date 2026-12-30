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

use crate::App;
use crate::dialogs::{notice, outlive_layout};
use crate::tr::{languages, tr};
use crate::welcome::{HELLO, PASSWORD, PROFILE, Welcome, agreement};

const MIN_PASSWORD: usize = 8;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Unlock,
    Create,
    Restore,
}

pub struct Start {
    pub page: adw::ToolbarView,
    status: adw::StatusPage,
    words: adw::EntryRow,
    password: adw::PasswordEntryRow,
    again: adw::PasswordEntryRow,
    /// The backup file, if there is one.
    copy: adw::ActionRow,
    chosen: RefCell<Option<PathBuf>>,
    submit: gtk::Button,
    switch: gtk::Button,
    /// Under the form of recovery: who has the words does not go through the first pages.
    agreement: gtk::Box,
    pub welcome: Welcome,
    pub language: gtk::DropDown,
    pub notice: gtk::Label,
    mode: Cell<Mode>,
    /// The password is forgotten: a new database takes the place of the old one, which is set aside.
    pub over: Cell<bool>,
    /// The screen was locked while the login was still going on.
    left: Cell<bool>,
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
        body.append(&submit);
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
        header.pack_end(&language);
        header.pack_start(&welcome.back);
        page.add_top_bar(&header);
        page.add_top_bar(&welcome.bar);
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
            switch,
            agreement,
            welcome,
            language,
            notice,
            mode,
            over,
            left: Cell::default(),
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
        self.again.set_visible(mode != Mode::Unlock);
        self.agreement.set_visible(mode == Mode::Restore);
        // The first page leads to the words.
        self.switch.set_visible(mode != Mode::Create);
        let (title, about, button) = match mode {
            Mode::Unlock => (
                tr("Enter the password"),
                tr("The database on this device is encrypted"),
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
            Mode::Create => "",
            Mode::Restore => tr("Create a new identity"),
        });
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
        // Another language opens the window anew, without what has been typed on the way.
        self.language.set_visible(step == HELLO || self.mode.get() == Mode::Unlock);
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
    fn busy(&self, on: bool) {
        self.submit.set_sensitive(!on);
        self.language.set_sensitive(!on);
        self.switch.set_sensitive(!on);
        self.copy.set_sensitive(!on);
        self.welcome.back.set_sensitive(!on);
    }

    fn clear(&self) {
        for row in [&self.password, &self.again] {
            row.set_text("");
        }
        self.words.set_text("");
        self.choose(None);
        self.notice.set_label("");
        self.welcome.clear();
    }
}

impl App {
    pub(crate) fn show_start(&self) {
        let exists = self.config.db.exists();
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

    /// The screen has been locked before anything was open: what was typed goes, and nothing opens behind it.
    pub(crate) fn leave_start(&self) {
        self.start.clear();
        self.forget_copied();
        self.choosing.set(None);
        self.picker.borrow().cancel();
        let creating = !self.start.submit.is_sensitive();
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
        let now = languages().iter().position(|(tag, _)| *tag == self.settings.borrow().language);
        self.start.language.set_selected(now.and_then(|i| i.try_into().ok()).unwrap_or(0));
        let act = self.act(|app| {
            let chosen = languages().get(app.start.language.selected() as usize).map(|l| l.0);
            if let Some(tag) = chosen {
                drop(app.switch_language(tag));
            }
        });
        self.start.language.connect_selected_notify(move |_| act());
        let act = self.act(|app| {
            app.start.password.grab_focus();
        });
        self.start.words.connect_entry_activated(move |_| act());
        let act = self.act(|app| {
            if app.start.mode.get() == Mode::Unlock {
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
                 messages. The old database stays next to the new one.",
            )),
        );
        dialog.add_responses(&[("cancel", tr("Cancel")), ("again", tr("Start over"))]);
        dialog.set_response_appearance("again", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("cancel");
        outlive_layout(&dialog);
        let app = self.clone();
        dialog.connect_response(Some("again"), move |_, _| {
            app.start.clear();
            app.start.over.set(true);
            app.start.restore();
        });
        dialog.present(Some(&self.window));
    }

    fn submit(self: &Rc<Self>) {
        let s = &self.start;
        // Enter works even while the button is already waiting for an answer.
        if !s.submit.is_sensitive() {
            return;
        }
        s.notice.set_label("");
        let (mode, over) = (s.mode.get(), s.over.get());
        let password = Zeroizing::new(s.password.text().to_string());
        if mode != Mode::Unlock
            && let Some(problem) = bad_password(&password, &s.again.text())
        {
            return self.toast(problem);
        }
        let words = (mode == Mode::Restore).then(|| Zeroizing::new(s.words.text().to_string()));
        let copy = s.chosen.borrow().clone().filter(|_| mode == Mode::Restore);
        let (shown, back) = (password.clone(), copy.is_some());
        let (path, options) = (self.config.db.clone(), self.config.options.clone());
        let closing = self.closing.borrow().clone();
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
            let left = app.start.left.take();
            if left && result.is_err() && app.start.mode.get() == Mode::Create {
                // The profile is gone with the rest, and that must be seen before the password.
                app.start.go(HELLO);
            }
            let Some((client, words)) = app.check(result) else { return };
            app.start.untold.set(left && words.is_some());
            if left {
                drop(client);
                return app.show_start();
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

fn once_closed(
    closing: &Weak<Client>,
    open: impl Fn() -> Result<Client, ClientError>,
) -> Result<Client, ClientError> {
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
        private_dir(dir).map_err(|_| ClientError::Db(DbError::Io))?;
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
