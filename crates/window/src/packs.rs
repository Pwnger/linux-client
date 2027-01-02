//! Sets of stickers: one in a letter, and the page where it is looked through, added, passed on and saved.

use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use msgr_core::client::{Client, ClientError};
use msgr_core::model::Message;
use msgr_core::sets::Pack;
use msgr_pack::EXTENSION;
use msgr_stickers::Moving;

use crate::dialogs::{dialog, main_button, note};
use crate::stickers::{Stage, draw_while_seen, spoken};
use crate::tr::{fill, tr};
use crate::{App, put_away};

/// The side of a sticker on the page of its set, and of the one that stands for it in a letter.
const SIDE: i32 = 88;
const FACE: i32 = 56;

fn how_many(count: usize) -> String {
    fill(tr("Stickers: {count}"), &[("count", &count.to_string())])
}

impl App {
    /// A set in a letter: its first sticker if it is ours, its name and how many there are. A press opens it.
    pub(crate) fn pack_letter(self: &Rc<Self>, m: &Message, name: &str, count: u16) -> gtk::Widget {
        let (chat, seq) = (self.current.get(), m.seq);
        let face: gtk::Widget = if self.strange(m) {
            // Somebody's picture may show anything: whatever the settings say, it waits until the set is opened.
            let sign = gtk::Image::builder().icon_name("face-smile-symbolic").pixel_size(32);
            sign.width_request(FACE).height_request(FACE).build().upcast()
        } else {
            let known = self.chat.stickers.borrow().get(&seq).cloned();
            let stage = known.unwrap_or_else(|| {
                let client = self.weak();
                let first = move || {
                    let set = client.upgrade()?.set_in(chat?, seq).ok()?;
                    set.sticker(0).map(Moving::Theirs)
                };
                let stage = Stage::new(FACE, first);
                self.chat.stickers.borrow_mut().insert(seq, stage.clone());
                stage
            });
            stage.place((FACE, FACE), name, &format!("sticker-{seq}")).upcast()
        };
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical);
        let words = words.valign(gtk::Align::Center).build();
        let line = |text: &str, class| {
            gtk::Label::builder().label(text).xalign(0.0).css_classes([class]).build()
        };
        words.append(&line(name, "heading"));
        words.append(&line(&how_many(count.into()), "caption"));
        words.append(&line(tr("Open the set"), "accent"));
        let row = gtk::Box::builder().spacing(10).build();
        row.append(&face);
        row.append(&words);
        let open = gtk::Button::builder().child(&row).name(format!("set-{seq}"));
        let open = open.css_classes(["flat", "seal"]).build();
        let app = self.clone();
        open.connect_clicked(move |_| {
            let Some(chat) = chat else { return };
            app.show_pack(Some(seq), move |client| client.set_in(chat, seq));
        });
        open.upcast()
    }

    pub(crate) fn choose_pack(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(tr("Sticker sets")));
        filter.add_suffix(EXTENSION);
        let files = gtk::FileDialog::builder().title(tr("Add a set from a file"));
        self.pick(&files.default_filter(&filter).build(), false, |app, file| {
            if let Some(path) = file.path() {
                app.show_pack(None, move |_| {
                    let pack = Pack::at(&path)?;
                    pack.check()?;
                    Ok(pack)
                });
            }
        });
    }

    /// Everything about one set. That of the letter `seq` closes together with it.
    pub(crate) fn show_pack(
        self: &Rc<Self>,
        seq: Option<u64>,
        open: impl FnOnce(&Client) -> Result<Pack, ClientError> + Send + 'static,
    ) {
        let Some(client) = self.client() else { return };
        let chat = self.current.get();
        let work = move || {
            let pack = open(&client)?;
            let kept = client.number_of(&pack)?;
            Ok((pack, kept))
        };
        self.background(work, move |app, done| {
            // It offers to send the set to the chat behind it: another one may be open by now, or the list of chats.
            if app.current.get() != chat || !app.chat_open() {
                return;
            }
            // Something else has been opened meanwhile, perhaps what can be seen only once: it must not be closed by this.
            if app.shown().is_some() || app.wanted.borrow().is_some() {
                return;
            }
            // The time of its letter may have come meanwhile.
            if chat.zip(seq).is_some_and(|letter| !app.here(letter)) {
                return;
            }
            if let Some((pack, kept)) = app.check(done) {
                let window = app.pack_page(Arc::new(pack), kept);
                if let Some(seq) = seq {
                    app.bind(seq, &window);
                }
                window.present(Some(&app.window));
            }
        });
    }

    fn pack_page(self: &Rc<Self>, pack: Arc<Pack>, kept: Option<u64>) -> adw::Dialog {
        let (window, body) = dialog("pack", &pack.set.name);
        body.append(&note(&how_many(pack.set.stickers.len())));
        let grid = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None);
        let grid = grid.max_children_per_line(4).min_children_per_line(3).homogeneous(true).build();
        let mut stages = Vec::new();
        for (number, sticker) in pack.set.stickers.iter().enumerate() {
            let from = pack.clone();
            let stage = Stage::new(SIDE, move || from.sticker(number).map(Moving::Theirs));
            let label = spoken(sticker);
            let place = stage.place((SIDE, SIDE), &label, &format!("look-pack-{number}"));
            stage.move_under(&place);
            let one = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2);
            let one = one.tooltip_text(&label).build();
            one.append(&place);
            for (text, class) in [(&sticker.word, "caption"), (&sticker.emoji.join(""), "emoji")] {
                let text = gtk::Label::builder().label(text).css_classes([class]);
                one.append(&text.ellipsize(gtk::pango::EllipsizeMode::End).build());
            }
            let child = gtk::FlowBoxChild::builder().child(&one).focusable(false).build();
            grid.append(&child);
            stages.push(stage);
        }
        draw_while_seen(&grid, stages);
        body.append(&grid);

        let keep = gtk::Stack::builder().vhomogeneous(false).build();
        let add = main_button(&window, "pack-add", tr("Add to my stickers"));
        let remove = gtk::Button::builder().name("pack-remove").label(tr("Remove the set")).build();
        keep.add_named(&add, Some("add"));
        keep.add_named(&remove, Some("remove"));
        keep.set_visible_child_name(if kept.is_some() { "remove" } else { "add" });
        body.append(&keep);
        let (app, from, keep) = (Rc::downgrade(self), pack.clone(), keep.downgrade());
        add.connect_clicked(move |add| {
            let Some((app, client)) =
                app.upgrade().and_then(|app| Some((app.clone(), app.client()?)))
            else {
                return;
            };
            let (from, keep) = (from.clone(), keep.clone());
            app.background_by(
                add,
                move || client.add_set(&from),
                move |app, added| {
                    app.sets_changed();
                    if app.check(added).is_some() {
                        keep.upgrade()
                            .iter()
                            .for_each(|keep| keep.set_visible_child_name("remove"));
                        app.toast(tr("The set is among your stickers"));
                    }
                },
            );
        });
        let (app, from, page) = (Rc::downgrade(self), pack.clone(), window.downgrade());
        remove.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            let (from, page) = (from.clone(), page.clone());
            let (title, text) =
                (tr("Remove the set?"), tr("Stickers sent earlier stay in the chats."));
            app.sure(title, text, tr("Remove"), move |app, client| {
                let all = app.check(client.sets()).unwrap_or_default();
                for kept in all.iter().filter(|kept| kept.full == from.full) {
                    app.check(client.remove_set(kept.id));
                }
                app.sets_changed();
                page.upgrade().iter().for_each(put_away);
            });
        });

        // Only where one can write, and to nobody by mistake: the chat that is open is seen behind this page.
        if self.current.get().is_some() && self.chat.may_write() {
            let send =
                gtk::Button::builder().name("pack-send").label(tr("Send to this chat")).build();
            let (app, from, page) = (Rc::downgrade(self), pack.clone(), window.downgrade());
            send.connect_clicked(move |send| {
                let Some(app) = app.upgrade() else { return };
                let (Some(client), Some(id)) = (app.client(), app.current.get()) else { return };
                // A dialog that is going away still takes presses.
                send.set_sensitive(false);
                let (from, to, size) = (from.clone(), app.quoted.get(), from.file().1.len() as u64);
                page.upgrade().iter().for_each(put_away);
                // No question about what would be refused anyway.
                let advised = client.fits(id, size).and_then(|()| client.advised(id));
                let Some(advised) = app.check(advised) else { return };
                let go = move |app: &Rc<App>| {
                    // Another chat may have been opened under the question.
                    let now = app.client().filter(|_| app.current.get() == Some(id));
                    let (Some(client), from) = (now, from.clone()) else { return };
                    let work = move || client.send_set(id, to, &from);
                    app.sends(work, move |app, done| app.answered(done, id, to));
                };
                if size > u64::from(advised) { app.sure_big(size, advised, go) } else { go(&app) }
            });
            body.append(&send);
        }
        let save = gtk::Button::builder().name("pack-save").label(tr("Save to the device")).build();
        let (app, from) = (Rc::downgrade(self), pack.clone());
        save.connect_clicked(move |_| {
            let Some(app) = app.upgrade() else { return };
            let files = gtk::FileDialog::builder().initial_name(from.file().0).build();
            let from = from.clone();
            app.pick(&files, true, move |app, file| {
                if let Some(path) = file.path() {
                    app.save_pack(from, path);
                }
            });
        });
        body.append(&save);
        let full = gtk::Label::builder().name("pack-full").label(&pack.full).selectable(true);
        let full = full.wrap(true).wrap_mode(gtk::pango::WrapMode::Char).css_classes(["monospace"]);
        body.append(&full.can_focus(false).build());
        body.append(&note(tr(
            "The digits are counted from the file itself: two sets with the same digits are the same.",
        )));
        window
    }

    pub(crate) fn save_pack(self: &Rc<Self>, pack: Arc<Pack>, path: std::path::PathBuf) {
        let Some(client) = self.client() else { return };
        self.saves(move || client.save_made(pack.file().1, &path), tr("The set is saved"));
    }
}
