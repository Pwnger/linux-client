//! Order in the list of chats: pin, hide behind a password, find a message; the backup.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use msgr_core::shelf::MIN_HIDDEN;
use zeroize::Zeroizing;

use crate::chat::clock;
use crate::dialogs::{dialog, main_button, note, rows};
use crate::guard::uptime;
use crate::stories::round;
use crate::tr::{fill, tr};
use crate::{App, channels, wipe};

/// A chat and a message in it, if that was found and not the chat itself.
type Place = (u32, Option<u64>);

impl App {
    /// The name of a chat in the list. A hidden one is not there until its password is typed.
    pub(crate) fn name_of(&self, chat: u32) -> Option<String> {
        let client = self.client()?;
        let person = client.contacts().ok()?.into_iter().find(|c| c.id == chat).map(|c| c.name);
        let group = client.groups().ok()?.into_iter().find(|g| g.id == chat).map(|g| g.name);
        let channel = client.channels().ok()?.into_iter().find(|c| c.id == chat);
        person.or(group).or_else(|| channel.map(|c| channels::title(&c).to_owned()))
    }

    /// Files that were told to go stay here with the chat that is being hidden. It is told when the chat is opened again.
    fn cut_off(&self, id: u32) {
        if self.let_go() {
            self.cut_off.borrow_mut().insert(id);
        }
    }

    /// The window went aside: what was hidden is hidden again.
    pub(crate) fn veil(self: &Rc<Self>) {
        // Our own file dialog is still our window, for a minute.
        if self.choosing.get().is_some_and(|since| uptime() - since < 60) {
            return;
        }
        // It may be a password or a part of one, and must not be read by whoever comes back.
        if let Some(words) = self.sought.upgrade() {
            wipe(&words);
        }
        if !self.client().is_some_and(|client| client.conceal()) {
            return;
        }
        self.hush();
        self.picker.borrow().cancel();
        self.choosing.set(None);
        // While they are closing, none of the dialogs may say a word about what they have shown.
        self.renew.take();
        if let Some(id) = self.current.get().filter(|id| self.name_of(*id).is_none()) {
            // Without a word: nothing tells that somebody was recording here. Of files that do not go it is told in the chat.
            self.stop_recording();
            self.cut_off(id);
            self.listed.take();
            self.select(None);
        }
        // An open dialog may still show what was found in a hidden chat.
        self.close_dialogs();
        // Even if the database cannot be read now.
        self.contacts.clear();
        self.show_contacts();
        // In a group that stays open they stand under our own names for them.
        self.show_messages();
    }

    pub(crate) fn toggle_pin(self: &Rc<Self>, id: u32) {
        let (Some(client), Some((pinned, _))) = (self.client(), self.marks(id)) else { return };
        self.check(client.pin(id, !pinned));
    }

    pub(crate) fn ask_hide(self: &Rc<Self>, id: u32) {
        let (Some(client), Some((_, hidden))) = (self.client(), self.marks(id)) else { return };
        if hidden {
            self.check(client.unhide(id));
            return;
        }
        let (dialog, body) = dialog("hide", tr("Hide chat"));
        body.append(&note(tr(
            "Choose a separate password, not the one that opens the program. Type it into the \
             search across all chats and the chat appears until you leave the window. Messages \
             keep arriving, but without notifications. A forgotten password cannot be recovered: \
             such chats can only be deleted in settings.",
        )));
        let row = adw::PasswordEntryRow::builder().name("hide-password");
        let row = row.title(tr("Chat password")).build();
        let hide = main_button(&dialog, "hide-ok", tr("Hide"));
        body.append(&rows(&[row.upcast_ref()]));
        body.append(&hide);
        let (app, window) = (self.clone(), dialog.clone());
        // Also for the next try, if the first one fails.
        let cut = Cell::new(false);
        hide.connect_clicked(move |hide| {
            let Some(client) = app.client() else { return };
            // The search drops spaces at the ends, and the password must match after that too.
            let password = Zeroizing::new(row.text().trim().to_owned());
            if password.chars().count() < MIN_HIDDEN {
                let short = tr("Minimum password length: {count}");
                return app.toast(&fill(short, &[("count", &MIN_HIDDEN.to_string())]));
            }
            // A chat that is hidden takes no draft any more.
            if app.check(app.keep_draft().and_then(|()| app.save_again())).is_none() {
                return;
            }
            let window = window.clone();
            // Under it the chat is still open, and what would be sent there now goes on after it is hidden.
            window.set_can_close(false);
            // Files that are still being looked at must not set off while the chat hides. If it does not, they wait by the field.
            if app.current.get() == Some(id) && app.chat.asking.take().is_some() {
                cut.set(true);
            }
            // At once: if the window is locked meanwhile, nobody comes back here.
            let told = cut.get() && app.cut_off.borrow_mut().insert(id);
            app.background_by(
                hide,
                move || client.hide(id, &password),
                move |app, result| {
                    window.set_can_close(true);
                    let hidden = app.check(result).is_some();
                    // What was to be told before this try still is.
                    if !hidden && told {
                        app.cut_off.borrow_mut().remove(&id);
                    }
                    if hidden {
                        window.close();
                        if app.current.get() == Some(id) {
                            app.cut_off(id);
                            app.select(None);
                        }
                        app.toast(tr("Chat hidden"));
                    }
                },
            );
        });
        dialog.present(Some(&self.window));
    }

    pub(crate) fn ask_drop_hidden(self: &Rc<Self>) {
        let title = tr("Delete hidden chats?");
        let text = tr(
            "Every chat that is hidden right now will be erased on this device together with its \
             contact. You will leave the groups; groups and channels you own will end for everyone.",
        );
        // Those that are on display now may hide before the answer is carried out.
        let Some(chats) = self.client().and_then(|client| self.check(client.veiled())) else {
            return;
        };
        self.sure(title, text, tr("Delete"), move |app, _| {
            let (Some(client), chats) = (app.client(), chats.clone()) else { return };
            // Wiping big files takes a while.
            app.tells(
                tr("Something was not finished while the window was locked"),
                move || client.drop_hidden(&chats),
                |app, result| {
                    if app.check(result).is_some() {
                        app.toast(tr("Hidden chats deleted"));
                    }
                },
            );
        });
    }

    pub(crate) fn find_everywhere(self: &Rc<Self>) {
        self.ask_find(None);
    }

    pub(crate) fn find_here(self: &Rc<Self>) {
        if let Some(id) = self.current.get() {
            self.ask_find(Some(id));
        }
    }

    /// The search in one chat or in all. In the second case the word may be the password of a hidden one.
    fn ask_find(self: &Rc<Self>, chat: Option<u32>) {
        let title = match chat {
            Some(_) => tr("Search this chat"),
            None => tr("Search all chats"),
        };
        let (dialog, body) = dialog("find", title);
        let words = gtk::SearchEntry::builder().name("find-words").build();
        words.update_property(&[gtk::accessible::Property::Label(title)]);
        let list = gtk::ListBox::builder().name("found").css_classes(["navigation-sidebar"]);
        let list = list.selection_mode(gtk::SelectionMode::None).build();
        body.append(&words);
        body.append(&list);
        // An open dialog no longer grows: the results need their place at once.
        body.set_height_request(360);
        // In the order of the rows.
        let places: Rc<RefCell<Vec<Place>>> = Rc::default();
        let (app, window, at) = (self.clone(), dialog.clone(), places.clone());
        list.connect_row_activated(move |_, row| {
            let place = usize::try_from(row.index()).ok().and_then(|i| at.borrow().get(i).copied());
            let Some((chat, seq)) = place else { return };
            window.close();
            app.open_chat(Some(chat), seq.is_none());
            // The draft of the one before could not be kept, or this one has just been deleted.
            if app.current.get() != Some(chat) {
                return;
            }
            match seq {
                Some(seq) => app.jump(seq),
                None => app.ask_accept(),
            }
        });
        let (app, rows, at) = (Rc::downgrade(self), list.downgrade(), places.clone());
        // What has disappeared or was deleted leaves the results too.
        self.finding.replace(Some(Box::new(move || {
            let (Some(app), Some(rows)) = (app.upgrade(), rows.upgrade()) else { return };
            let Some(client) = app.client() else { return };
            let names = app.names();
            let mut at = at.borrow_mut();
            let mut row = 0;
            at.retain(|(chat, seq)| {
                let here = match seq {
                    Some(seq) => client.is_here(*chat, *seq).unwrap_or(false),
                    // Found by its name: an invitation may have been taken back.
                    None => names.iter().any(|(id, _)| id == chat),
                };
                match rows.row_at_index(row) {
                    Some(gone) if !here => rows.remove(&gone),
                    _ => row += 1,
                }
                here
            });
        })));
        self.sought.set(Some(&words));
        // The search comes some time after the last letter was typed. Typed before the window went aside, it reveals nothing.
        let typed_at = Rc::new(Cell::new(0));
        let (app, at) = (self.clone(), typed_at.clone());
        let (rows, found) = (list.clone(), places.clone());
        words.connect_changed(move |words| {
            at.set(app.client().map_or(0, |client| client.veils()));
            // What was found says what was typed.
            if words.text().is_empty() {
                rows.remove_all();
                found.borrow_mut().clear();
                app.toast("");
            }
        });
        let (app, window) = (self.clone(), dialog.clone());
        words.connect_search_changed(move |entry| {
            let Some(client) = app.client() else { return };
            let veils = typed_at.get();
            if !app.window.is_active() || client.veils() != veils {
                return;
            }
            let typed = Zeroizing::new(entry.text().trim().to_owned());
            let asked = typed.clone();
            let (entry, list) = (entry.clone(), list.clone());
            let (window, places) = (window.clone(), places.clone());
            let work = move || {
                if chat.is_none() && client.reveal_since(&typed, veils)? {
                    return Ok((true, Vec::new()));
                }
                Ok((false, client.search(&typed, chat)?))
            };
            app.background(work, move |app, result| {
                // The person left while the password was being checked: nothing may stay on display.
                if !app.window.is_active() {
                    return app.veil();
                }
                if app.client().is_some_and(|client| client.veils() != veils) {
                    return;
                }
                // During the search the word may have been changed and the dialog closed.
                if entry.text().trim() != asked.as_str() || !entry.is_mapped() {
                    return;
                }
                let Some((opened, found)) = app.check(result) else { return };
                if opened {
                    window.close();
                    app.show_contacts();
                    return;
                }
                list.remove_all();
                let mut at = places.borrow_mut();
                at.clear();
                let people = app.client().and_then(|c| c.contacts().ok()).unwrap_or_default();
                let photos: HashMap<_, _> =
                    people.into_iter().filter_map(|c| Some((c.id, c.photo?.blob))).collect();
                let add = |id: u32, name: &str, title: &str, about: &str| {
                    let row = adw::ActionRow::builder().use_markup(false).activatable(true).build();
                    // Only after it is built: otherwise the title gets interpreted as markup.
                    row.set_title(title);
                    row.set_subtitle(about);
                    row.set_subtitle_lines(2);
                    let face = photos.get(&id).and_then(|blob| app.face(*blob));
                    row.add_prefix(&round(name, 36, face.as_ref()));
                    list.append(&row);
                };
                if chat.is_none() && !asked.is_empty() {
                    let like = asked.to_lowercase();
                    for (id, name) in app.names() {
                        if name.to_lowercase().contains(&like) {
                            add(id, &name, &name, tr("Chat"));
                            at.push((id, None));
                        }
                    }
                }
                let names = app.names();
                for f in &found {
                    let name = names.iter().find(|(id, _)| *id == f.chat);
                    let name = name.map_or("", |(_, name)| name);
                    let author = f.message.from.as_ref().map(|(_, name)| name.as_str());
                    let author = if f.message.outgoing { Some(tr("You")) } else { author };
                    let author = author.map_or_else(String::new, |a| format!("{a}: "));
                    let title = format!("{name} · {}", clock(f.message.time_ms));
                    add(f.chat, name, &title, &format!("{author}{}", f.excerpt));
                    at.push((f.chat, Some(f.message.seq)));
                }
                let none = at.is_empty() && !asked.is_empty();
                drop(at);
                // A letter may have disappeared while the search went on.
                if let Some(prune) = &*app.finding.borrow() {
                    prune();
                }
                app.toast(if none { tr("Nothing found") } else { "" });
            });
        });
        dialog.set_focus(Some(&words));
        dialog.present(Some(&self.window));
    }

    /// What messages say of others depends on it: their names, and who has accepted an invitation, for in a group they are
    /// shown under our name for them from then on.
    pub(crate) fn known(&self) -> (HashMap<u32, String>, HashSet<u32>) {
        let people = self.client().and_then(|c| c.contacts().ok()).unwrap_or_default();
        let joined = people.into_iter().filter(|c| c.confirmed).map(|c| c.id).collect();
        (self.names().into_iter().collect(), joined)
    }

    pub(crate) fn names(&self) -> Vec<(u32, String)> {
        let Some(client) = self.client() else { return Vec::new() };
        let people = client.contacts().unwrap_or_default().into_iter().map(|c| (c.id, c.name));
        let groups = client.groups().unwrap_or_default().into_iter().map(|g| (g.id, g.name));
        let channels = client.channels().unwrap_or_default().into_iter();
        let channels = channels.map(|c| (c.id, channels::title(&c).to_owned()));
        people.chain(groups).chain(channels).collect()
    }

    pub(crate) fn ask_backup(self: &Rc<Self>) {
        let (dialog, body) = dialog("backup", tr("Backup"));
        for text in [
            tr("The file holds chats, attachments and contacts. It does not hold disappearing \
                 messages, attachments to be seen once, unsent recordings and the settings of this \
                 window. Only your 24 words open it, and a file changed by somebody else is refused."),
            tr(
                "To get your chats back, choose “I have 24 words” on the new device, enter them and \
                 pick this file. It replaces everything. The program reconnects with your contacts \
                 by itself when they are online.",
            ),
            tr(
                "Then erase the database on the old device: two copies of one identity get in each \
                 other's way. Contacts and messages that appeared after the backup will not come back. \
                 If you lead a channel, make the backup after your last post: otherwise its readers \
                 stop receiving new ones.",
            ),
        ] {
            body.append(&note(text));
        }
        let save = main_button(&dialog, "backup-save", tr("Save backup…"));
        body.append(&save);
        let app = self.clone();
        save.connect_clicked(move |_| {
            let files = gtk::FileDialog::builder().initial_name("messages.msgrbak").build();
            app.pick(&files, true, App::save_backup);
        });
        dialog.present(Some(&self.window));
    }

    pub(crate) fn save_backup(self: &Rc<Self>, file: &gio::File) {
        let (Some(client), Some(path)) = (self.client(), file.path()) else { return };
        // Drafts are in the copy too, and what is being typed is not in the database yet.
        if self.check(self.keep_draft().and_then(|()| self.save_again())).is_none() {
            return;
        }
        self.saves(move || client.export_backup(&path), tr("Backup saved"));
    }

    /// The system file dialog. The window is not in focus meanwhile, but for a minute the person is still here.
    pub(crate) fn pick(
        self: &Rc<Self>,
        files: &gtk::FileDialog,
        save: bool,
        then: impl FnOnce(&Rc<Self>, &gio::File) + 'static,
    ) {
        self.choosing.set(Some(uptime()));
        let picker = gio::Cancellable::new();
        self.picker.replace(picker.clone());
        let (app, before, asked) = (self.clone(), self.turns.get(), picker.clone());
        let done = move |file: Result<gio::File, glib::Error>| {
            // Locked meanwhile: the file was meant for another session.
            if app.turns.get() != before || asked.is_cancelled() {
                return;
            }
            // Back after more than a minute, before the guard has looked: what was hidden is hidden, and the file is not taken.
            app.veil();
            if asked.is_cancelled() {
                return;
            }
            app.choosing.set(None);
            match file {
                Ok(file) if file.path().is_some() => then(&app, &file),
                // A phone or a server on the network: there is nothing there to open by a name.
                Ok(_) => {
                    app.toast(tr("Only a place on this computer will do: copy the file here first"))
                }
                Err(_) => {}
            }
            // Focus returns with a delay; if it does not, the person left for another app.
            let look = app.act(|app| {
                if !app.window.is_active() {
                    app.veil();
                }
            });
            glib::timeout_add_local_once(Duration::from_secs(1), look);
        };
        if save {
            files.save(Some(&self.window), Some(&picker), done);
        } else {
            files.open(Some(&self.window), Some(&picker), done);
        }
    }
}
