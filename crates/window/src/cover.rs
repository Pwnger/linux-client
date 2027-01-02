//! The lock. It covers the window and leaves the database open, so letters go on arriving. The keys are erased by leaving
//! the program, and everything is erased by deleting the account.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use msgr_core::client::{Client, ClientError};
use msgr_core::db::DbError;
use zeroize::Zeroizing;

use crate::dialogs::{dialog, main_button, note, rows};
use crate::start::{Mode, once_closed};
use crate::tr::tr;
use crate::{App, wipe};

/// Fewer digits than a password has characters: a PIN is never the password or the one of duress.
const PIN: std::ops::RangeInclusive<usize> = 4..=7;

fn bad_pin(pin: &str, again: &str) -> Option<&'static str> {
    if !PIN.contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
        return Some(tr("A PIN is 4 to 7 digits"));
    }
    (pin != again).then(|| tr("The PINs do not match"))
}

impl App {
    /// Covers everything. Nothing on the screen or in the caches outlives that, but the database stays open.
    pub(crate) fn lock(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        self.clear_away();
        client.conceal();
        self.covered.set(true);
        self.show_cover(client.takes_pin().unwrap_or(false));
        self.offer_finger();
    }

    /// The person lets the finger open what is locked now. A password under duress, for one, takes that back.
    fn takes_finger(&self) -> bool {
        self.resident().is_some_and(|client| client.takes_finger().unwrap_or(false))
    }

    /// Asks the reader whether it is there: that takes a while, and the button appears with the answer.
    fn offer_finger(self: &Rc<Self>) {
        self.asked.set(false);
        let Some(finger) = self.config.finger.filter(|_| self.takes_finger()) else { return };
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let ready = (finger.ready)().await;
            // The computer often says twice that it is being locked: that does not make the answer stale.
            if let Some(app) = app.upgrade().filter(|app| ready && app.covered.get()) {
                app.start.finger.set_visible(app.takes_finger());
            }
        });
    }

    /// The person has come back to the locked window: the question comes by itself, but once.
    pub(crate) fn welcome_back(self: &Rc<Self>) {
        let finger = &self.start.finger;
        let can = self.covered.get() && finger.is_visible() && finger.is_sensitive();
        if can && !self.asked.replace(true) {
            self.ask_finger();
        }
    }

    pub(crate) fn ask_finger(self: &Rc<Self>) {
        // Not while what was typed is being looked at.
        let asks = self.covered.get() && self.start.finger.is_sensitive();
        let Some(finger) = self.config.finger.filter(|_| asks) else { return };
        self.asked.set(true);
        self.start.finger.set_sensitive(false);
        self.start.notice.set_label(if finger.window {
            ""
        } else {
            tr("Touch the fingerprint reader")
        });
        let answer = (finger.ask)(tr("open Pwnger"));
        let app = Rc::downgrade(self);
        let asking = glib::spawn_future_local(async move {
            let known = answer.await;
            let Some(app) = app.upgrade() else { return };
            // Answered: whoever looks away now takes no question back, and with it what stands there.
            app.asking.take();
            app.start.finger.set_sensitive(true);
            app.start.notice.set_label("");
            // What was being written when the window was locked may have taken it back since.
            let takes = app.takes_finger();
            app.start.finger.set_visible(takes);
            if known && takes {
                app.uncover();
            } else {
                app.toast(tr("Not recognised. The PIN or the password opens it too"));
            }
        });
        self.asking.replace(Some(asking));
    }

    /// The reader is let go: somebody else may need it now, the lock screen of the computer first of all.
    pub(crate) fn unask_finger(&self) {
        if let Some(asking) = self.asking.take() {
            asking.abort();
            self.start.finger.set_sensitive(true);
            self.start.notice.set_label("");
        }
    }

    /// The window has lost the focus. The question of the system takes it too.
    pub(crate) fn away_from_finger(&self) {
        if self.config.finger.is_some_and(|finger| !finger.window) {
            self.unask_finger();
        }
    }

    pub(crate) fn uncover(self: &Rc<Self>) {
        if !self.covered.replace(false) {
            return;
        }
        // It may be this very question that has been answered: then there is nothing to stop.
        self.asking.take();
        self.turns.set(self.turns.get().wrapping_add(1));
        self.start.busy(false);
        self.start.clear();
        self.come_in();
        self.client().iter().for_each(|client| client.hasten());
    }

    pub(crate) fn try_cover(self: &Rc<Self>, typed: Zeroizing<String>) {
        // Enter on an empty field is not one of the five mistakes.
        let Some(client) = self.resident().filter(|_| !typed.is_empty()) else { return };
        // Nothing else may open the window while what was typed is being looked at.
        self.unask_finger();
        self.start.busy(true);
        let (asked, same) = (client.clone(), typed.clone());
        let work = move || asked.check_screen(&typed);
        self.background(work, move |app, result| {
            app.start.busy(false);
            // The screen has been locked meanwhile: nothing may open behind it.
            let left = app.start.left.take();
            let here = matches!(result, Err(ClientError::Db(DbError::Erased)));
            // Or a dialog was asked just before the lock, and its answer has waited for this one.
            if !here && app.forget_erased() {
                return;
            }
            match result {
                Ok(()) if left => {}
                Ok(()) => app.uncover(),
                Err(ClientError::Db(DbError::Erased)) => {
                    let (asks, start) = (app.start.password.title(), &app.start);
                    let (finger, others) = (start.finger.is_visible(), start.profiles.is_visible());
                    let focus = gtk::prelude::GtkWindowExt::focus(&app.window);
                    let caret = start.password.position();
                    // Whoever has come back meanwhile may be typing already.
                    let now = Zeroizing::new(start.password.text().to_string());
                    app.sign_out();
                    start.covers.set(Some((asks.clone(), finger)));
                    // The new identity opens as if this had been the password.
                    start.password.set_text(&same);
                    app.submit();
                    if left {
                        start.left.set(true);
                        start.password.set_text(&now);
                    }
                    // Another page would show whoever demanded the PIN that it is not an ordinary one.
                    start.look(Mode::Locked);
                    start.password.set_title(&asks);
                    start.finger.set_visible(finger);
                    start.profiles.set_visible(others);
                    gtk::prelude::GtkWindowExt::set_focus(&app.window, focus.as_ref());
                    start.password.set_position(caret);
                }
                Err(e) => {
                    let pin = client.takes_pin().unwrap_or(false);
                    app.start.name_field(pin);
                    let finger = &app.start.finger;
                    finger.set_visible(finger.is_visible() && app.takes_finger());
                    if left {
                        // Whoever is there now has not made this mistake, and may be typing already.
                        return;
                    }
                    // Or the next one would be typed after it.
                    wipe(&app.start.password);
                    let spent = !pin && client.has_pin().unwrap_or(false);
                    let wrong = e == ClientError::Db(DbError::WrongPassword);
                    app.toast(match (wrong, pin, spent) {
                        (true, true, _) => tr("Wrong PIN or password"),
                        (true, _, true) => tr("Too many mistakes. Only the password opens it now"),
                        _ => crate::tr::error(e),
                    });
                }
            }
        });
    }

    /// Erases the keys and leaves the page where the password is asked for.
    pub(crate) fn sign_out(self: &Rc<Self>) {
        self.close_session();
        self.show_start();
    }

    /// Erases the keys and ends the program.
    pub(crate) fn leave(&self) {
        // Not `close`: with a dialog open, libadwaita closes only that.
        self.close_session();
        self.window.destroy();
        self.alive.take();
    }

    /// Closing the window only puts it out of sight if the person wants letters to go on arriving.
    pub(crate) fn step_out(&self) -> bool {
        let stays = self.settings.borrow().background;
        let stays = stays && self.is_found() && self.resident().is_some();
        if stays {
            self.aside();
            self.stop_recording();
            self.stop_sound();
            if self.covered.get() {
                // Nobody sees what would open. Whoever comes back is asked anew.
                self.unask_finger();
                self.asked.set(false);
                wipe(&self.start.password);
                self.start.notice.set_label("");
                // One that is being looked at would open the chats behind a closed window.
                self.start.left.set(self.start.is_busy());
            }
            self.window.set_visible(false);
        }
        stays
    }

    /// Whether another start of the program would bring a hidden window back: not with a database of its own, and not without
    /// D-Bus. Only macOS does it by itself.
    pub(crate) fn is_found(&self) -> bool {
        let bus = self.window.application().and_then(|app| app.dbus_connection());
        self.config.single && (bus.is_some() || cfg!(target_os = "macos"))
    }

    pub(crate) fn ask_pin(self: &Rc<Self>) {
        let about = tr(
            "4 to 7 digits instead of the password while the program is running. After five mistakes in a row only \
             the password helps. After leaving the program it is always the password.",
        );
        self.pin_dialog(
            "pin",
            tr("PIN of the locked window"),
            about,
            Client::has_pin,
            Client::set_pin,
        );
    }

    pub(crate) fn ask_duress_pin(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        if !client.has_pin().unwrap_or_default() {
            return self.toast(tr("Set a PIN first: the duress PIN is given instead of it"));
        }
        let about = tr(
            "If someone forces you to open the locked window, give this PIN instead of the real one. It does what \
             the duress password does: the messages, contacts and identity of this profile are erased for good, and a \
             new empty identity opens. From then on this PIN is also its password. Choose digits you will not type by \
             mistake.",
        );
        let (has, set) = (Client::has_duress_pin, Client::set_duress_pin);
        self.pin_dialog("duress-pin", tr("Duress PIN"), about, has, set);
    }

    fn pin_dialog(
        self: &Rc<Self>,
        name: &str,
        title: &str,
        about: &str,
        has: fn(&Client) -> Result<bool, ClientError>,
        change: fn(&Client, &str, Option<&str>) -> Result<(), ClientError>,
    ) {
        let Some(client) = self.client() else { return };
        let (dialog, body) = dialog(name, title);
        body.append(&note(about));
        let row = |name: &str, title: &str| {
            adw::PasswordEntryRow::builder().name(name).title(title).build()
        };
        let password = row("pin-password", tr("Password"));
        let (new, again) = (row("pin-new", tr("New PIN")), row("pin-again", tr("New PIN again")));
        for pin in [&new, &again] {
            pin.set_input_purpose(gtk::InputPurpose::Pin);
        }
        body.append(&rows(&[password.upcast_ref(), new.upcast_ref(), again.upcast_ref()]));
        let save = main_button(&dialog, "pin-save", tr("Save"));
        body.append(&save);
        let set = {
            // Weak: the buttons in it hold this closure, and what was typed would stay in memory with them.
            let (app, window, body) = (self.clone(), dialog.downgrade(), body.downgrade());
            move |pin: Option<Zeroizing<String>>| {
                let (Some(client), Some(body)) = (app.client(), body.upgrade()) else { return };
                let (window, password) =
                    (window.clone(), Zeroizing::new(password.text().to_string()));
                let done =
                    if pin.is_some() { tr("The PIN is set") } else { tr("The PIN is removed") };
                app.background_by(
                    &body,
                    move || change(&client, &password, pin.as_deref().map(String::as_str)),
                    move |app, result| {
                        if result == Err(ClientError::Db(DbError::SamePassword)) {
                            app.toast(tr("The PIN and the duress PIN must differ"));
                        } else if app.check(result).is_some() {
                            window.upgrade().iter().for_each(|w| _ = w.close());
                            app.toast(done);
                        }
                    },
                );
            }
        };
        if has(&client).unwrap_or_default() {
            let off = gtk::Button::builder().name("pin-off").css_classes(["pill"]);
            let off = off.label(tr("Remove")).halign(gtk::Align::Center).build();
            let set = set.clone();
            off.connect_clicked(move |_| set(None));
            body.append(&off);
        }
        let app = self.clone();
        save.connect_clicked(move |_| {
            let [new, again] = [&new, &again].map(|r| Zeroizing::new(r.text().to_string()));
            match bad_pin(&new, &again) {
                Some(problem) => app.toast(problem),
                None => set(Some(new)),
            }
        });
        dialog.present(Some(&self.window));
    }

    pub(crate) fn ask_farewell(self: &Rc<Self>) {
        let about = tr(
            "The messages, contacts, keys and earlier databases of this profile are erased from the computer \
             for good. Contacts are not told: for them you are just offline. Only the 24 words bring \
             the identity back, and only a backup file brings back the chats.",
        );
        let (title, yes) = (tr("Delete the account"), tr("Delete for good"));
        let work = Client::check_password;
        // Told to go for good, it goes, also if the window was locked while the password was being checked.
        let late = |app: &Rc<Self>| app.erase_all();
        let erase = self.with_password(
            "erase",
            [title, about, yes],
            work,
            |app, (), open| {
                if open {
                    app.erase_all();
                }
            },
            late,
        );
        erase.set_css_classes(&["pill", "destructive-action"]);
    }

    /// Lets the finger open the window. `then` is told of it.
    pub(crate) fn ask_to_let_finger(self: &Rc<Self>, then: impl Fn() + 'static) {
        let (title, about) = finger_words();
        let work = |client: &Client, password: &str| client.set_finger(Some(password));
        let then = move |_: &Rc<Self>, (), _| then();
        self.with_password("let-finger", [title, about, tr("Turn on")], work, then, |_| ());
    }

    /// Nothing of the account stays on this computer.
    pub(crate) fn erase_all(self: &Rc<Self>) {
        self.sign_out();
        self.start.busy(true);
        self.start.notice.set_label(tr("Deleting…"));
        let (closing, path) = (self.closing(), self.db.clone());
        let work = move || once_closed(&closing, || Client::destroy(&path));
        self.background(work, move |app, result| {
            app.start.busy(false);
            // The screen may have been locked meanwhile: that was about this, not about the next password.
            app.start.left.take();
            if result.is_ok() {
                app.change_settings(|s| s.profile = 1);
            }
            app.show_start();
            app.check(result);
        });
    }
}

/// What opens the window instead of the PIN, and what to know about it.
pub(crate) fn finger_words() -> (&'static str, &'static str) {
    if cfg!(windows) {
        (
            tr("Unlock with Windows Hello"),
            tr(
                "A finger, a face or the PIN of this computer: whoever opens the computer opens the window too",
            ),
        )
    } else {
        (
            tr("Unlock with a fingerprint"),
            tr("Any finger that this computer knows. Somebody can also press yours to it by force"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_is_a_few_digits() {
        for good in ["4821", "0000000"] {
            assert_eq!(bad_pin(good, good), None);
        }
        for bad in ["", "123", "12345678", "12a4", "١٢٣٤", "12 34"] {
            assert!(bad_pin(bad, bad).is_some(), "{bad}");
        }
        assert!(bad_pin("4821", "4822").is_some());
    }
}
