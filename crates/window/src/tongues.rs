//! Letters in other languages: the files that translate them, and the chats where that is done by itself.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::accessible::Property;
use msgr_core::client::Client;
use msgr_core::model::{Body, Message};
use msgr_core::tongues::{Had, Language, Offer};
use msgr_net::net::State;
use msgr_words::tongues::tongue;

use crate::App;
use crate::dialogs::{dialog, note};
use crate::files::weight;
use crate::prefs::leads;
use crate::tr::{error, fill, tr};

/// The theme has none: a letter of one language and a letter of another.
pub(crate) const SIGN: &str = "M1.5,4H8.5M5,2.2V4M7.2,4C6.6,6.6 4.4,8.8 2,9.8M3.2,5.8C4,7.6 5.6,9 7.4,9.8M7.6,14L10.9,6.4L14.2,14M8.7,11.6H13.1";

/// What a row of the page is drawn with, and the last thing it has shown.
struct Row {
    code: String,
    own: bool,
    row: adw::ActionRow,
    bar: gtk::ProgressBar,
}

impl Row {
    fn show(&self, had: &Had) {
        let all = weight(had.size.into());
        let words = tr("{part} of {all}");
        let part = [("part", &*weight(had.got.into())), ("all", &*all)];
        self.row.set_subtitle(&if had.ready { all.clone() } else { fill(words, &part) });
        self.bar.set_visible(!had.ready);
        let part = f64::from(had.got) / f64::from(had.size.max(1));
        let target = adw::PropertyAnimationTarget::new(&self.bar, "fraction");
        adw::TimedAnimation::new(&self.bar, self.bar.fraction(), part, 400, target).play();
    }
}

/// The name its own people use, and the one in the language of the window.
fn names(code: &str, name: &str) -> String {
    let ours = tongue(code);
    if ours.is_empty() || ours == name { name.into() } else { format!("{name} · {ours}") }
}

impl App {
    pub(crate) fn ask_tongues(self: &Rc<Self>) {
        let (dialog, body) = dialog("tongues", tr("Translation"));
        body.set_height_request(440);
        body.append(&note(tr(
            "Letters in other languages are translated on this computer. Nobody else sees them: neither the letter \
             nor the translation leaves it.",
        )));
        let own = adw::PreferencesGroup::builder().title(tr("Your language")).build();
        let others = adw::PreferencesGroup::builder()
            .title(tr("Languages of others"))
            .description(tr(
                "Then choose the language of a chat on the page of the contact: its last 20 letters and all new ones \
                 will be translated as you read them. Any other letter is translated by hand: press it with the right \
                 button or hold it, and choose “Translate”. “Show original” is in the same menu.",
            ))
            .build();
        let choose = adw::ActionRow::builder().name("tongue-own").activatable(true).build();
        choose.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let act = self.act(|app| app.pick_tongue(true));
        choose.connect_activated(move |_| act());
        let add = adw::ActionRow::builder().name("tongue-add").activatable(true);
        let add = add.title(tr("Add a language")).build();
        add.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
        let act = self.act(|app| app.pick_tongue(false));
        add.connect_activated(move |_| act());
        own.add(&choose);
        others.add(&add);
        let waits = note(tr("Goes on as soon as there is a connection to Tor."));
        let wrong = gtk::Label::builder().name("tongue-wrong").wrap(true).xalign(0.0);
        let wrong = wrong.css_classes(["error"]).build();
        for part in [wrong.upcast_ref::<gtk::Widget>(), own.upcast_ref(), others.upcast_ref()] {
            body.append(part);
        }
        body.append(&waits);
        let rows = RefCell::new(Vec::<Row>::new());
        let app = Rc::downgrade(self);
        let draw = move || {
            let Some(app) = app.upgrade() else { return };
            let Some(client) = app.client() else { return };
            let Some((mine, all)) = app.check(client.tongues()) else { return };
            let name = mine.as_deref().map(|code| {
                let all = client.languages();
                all.iter().find(|l| l.code == code).map_or(code.into(), |l| names(code, &l.name))
            });
            choose.set_title(name.as_deref().unwrap_or(tr("Choose")));
            others.set_visible(mine.is_some());
            let trouble = client.tongue_trouble().map(error);
            wrong.set_label(trouble.unwrap_or_default());
            wrong.set_visible(trouble.is_some());
            waits.set_visible(
                all.iter().any(|had| !had.ready && !had.direct)
                    && client.status().net != State::Ready,
            );
            // A row must not be replaced under the hand: only those that came or went are touched.
            let mut rows = rows.borrow_mut();
            rows.retain(|row| {
                let stays = all.iter().any(|had| had.code == row.code && had.own == row.own);
                if !stays {
                    (if row.own { &own } else { &others }).remove(&row.row);
                }
                stays
            });
            for had in &all {
                let known = rows.iter().position(|row| row.code == had.code && row.own == had.own);
                let at = known.unwrap_or_else(|| {
                    let row = app.tongue_row(had);
                    let group = if had.own { &own } else { &others };
                    group.add(&row.row);
                    if !had.own {
                        // The one that adds stays the last.
                        group.remove(&add);
                        group.add(&add);
                    }
                    rows.push(row);
                    rows.len() - 1
                });
                rows.get(at).iter().for_each(|row| row.show(had));
            }
        };
        self.keep("tongues", &dialog, Rc::new(draw));
    }

    fn tongue_row(self: &Rc<Self>, had: &Had) -> Row {
        let (code, own) = (had.code.clone(), had.own);
        // Its own name is on the row above already.
        let title = if own { tr("Files of the language").into() } else { names(&code, &had.name) };
        let row = adw::ActionRow::builder().use_markup(false).title(title).build();
        row.set_widget_name(&format!("{}-{code}", if own { "mine" } else { "tongue" }));
        let bar = gtk::ProgressBar::builder().valign(gtk::Align::Center).width_request(96).build();
        row.add_suffix(&bar);
        let label = fill(tr("Delete: {name}"), &[("name", &had.name)]);
        let drop = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text(&label);
        let drop = drop.name(format!("drop-{}{code}", if own { "mine-" } else { "" }));
        let drop = drop.valign(gtk::Align::Center).css_classes(["flat"]).build();
        drop.update_property(&[Property::Label(&label)]);
        row.add_suffix(&drop);
        let gone = code.clone();
        let act = self.act(move |app| {
            let gone = gone.clone();
            let text = tr(
                "The files of the language will be deleted. What has been translated stays. You can download them \
                 again at any time.",
            );
            app.sure(&label, text, tr("Delete"), move |app, client| {
                app.check(if own { client.set_tongue(None, false) } else { client.remove_tongue(&gone) });
            });
        });
        drop.connect_clicked(move |_| act());
        Row { code, own, row, bar }
    }

    /// The language of the person, or one of somebody else. That of the window stands first.
    fn pick_tongue(self: &Rc<Self>, own: bool) {
        let Some(client) = self.client() else { return };
        let Some((mine, had)) = self.check(client.tongues()) else { return };
        let window = self.settings.borrow().language;
        let here = |code: &str| {
            mine.as_deref() == Some(code) || !own && had.iter().any(|h| h.code == code)
        };
        let size = move |l: &Offer| if own { l.own } else { l.read.filter(|size| *size > 0) };
        let mut all: Vec<Offer> = client.languages();
        all.retain(|l| size(l).is_some() && !here(&l.code));
        all.sort_by_key(|l| (l.code != window, tongue(&l.code).to_lowercase()));
        let title = if own { tr("Your language") } else { tr("Add a language") };
        let (dialog, body) = dialog("tongue-pick", title);
        body.set_height_request(420);
        let words = gtk::SearchEntry::builder().name("tongue-find");
        let words = words.placeholder_text(tr("Find a language")).build();
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None);
        let list = list.css_classes(["boxed-list"]).build();
        let typed = words.downgrade();
        list.set_filter_func(move |row| {
            let name = row.downcast_ref::<adw::ActionRow>().map(|r| r.title().to_lowercase());
            let typed = typed.upgrade().map(|w| w.text().trim().to_lowercase());
            name.unwrap_or_default().contains(&typed.unwrap_or_default())
        });
        let found = list.downgrade();
        words.connect_search_changed(move |_| {
            found.upgrade().iter().for_each(gtk::ListBox::invalidate_filter);
        });
        list.set_placeholder(Some(&note(tr("Nothing found"))));
        for l in all {
            let bytes = size(&l).unwrap_or_default();
            let row = adw::ActionRow::builder().use_markup(false).activatable(true);
            let row = row.name(format!("take-{}", l.code)).title(names(&l.code, &l.name)).build();
            if bytes > 0 {
                let size = gtk::Label::builder().label(weight(bytes.into()));
                row.add_suffix(&size.css_classes(["dim-label", "numeric"]).build());
            }
            let window = dialog.downgrade();
            let act = self.act(move |app| {
                window.upgrade().iter().for_each(|window| _ = window.close());
                app.take_tongue(&l, bytes, own);
            });
            row.connect_activated(move |_| act());
            list.append(&row);
        }
        body.append(&words);
        body.append(&list);
        dialog.present(Some(&self.window));
        words.grab_focus();
    }

    /// Nothing is downloaded before the person has been told how much it is and from where it comes.
    fn take_tongue(self: &Rc<Self>, l: &Offer, bytes: u32, own: bool) {
        let code = l.code.clone();
        let take = move |client: &Client, direct| {
            if own {
                client.set_tongue(Some(&code), direct)
            } else {
                client.add_tongue(&code, direct)
            }
        };
        if bytes == 0 {
            // English needs no files, so there is nothing to ask about.
            self.client().iter().for_each(|client| _ = self.check(take(client, false)));
            return;
        }
        let text = tr(
            "{size} will be downloaded from our page on Hugging Face: the translation models of Mozilla, the makers of \
             Firefox.\n\nThrough Tor the site sees that somebody takes this language, and not \
             who.\n\nDirectly it is usually faster and works without Tor, but the site sees your internet address, and \
             your provider sees that you turn to this site.",
        );
        let text = fill(text, &[("size", &weight(bytes.into()))]);
        let ways = [
            ("direct", tr("Directly"), adw::ResponseAppearance::Default),
            ("tor", tr("Through Tor"), adw::ResponseAppearance::Suggested),
        ];
        self.choose(&names(&l.code, &l.name), &text, &ways, move |app, way| {
            app.client().iter().for_each(|client| _ = app.check(take(client, way == "direct")));
        });
    }

    /// On the page of a chat: the language its letters are in, if they are to be translated by themselves.
    pub(crate) fn tongue_choice(self: &Rc<Self>, id: u32) -> gtk::Widget {
        let all = self.client().and_then(|client| client.readable().ok()).unwrap_or_default();
        if all.is_empty() {
            let row =
                leads("win.tongues", "preferences-desktop-locale-symbolic", tr("Translation"));
            return row.upcast();
        }
        let now = self.client().and_then(|client| client.chat_tongue(id).ok()).flatten();
        // There is little room in the row: one name is enough.
        let name = |l: &Language| match tongue(&l.code) {
            "" => l.name.clone(),
            name => name.into(),
        };
        let names: Vec<String> = all.iter().map(name).collect();
        let names = std::iter::once(tr("Off")).chain(names.iter().map(String::as_str));
        let names: Vec<&str> = names.collect();
        let at = all.iter().position(|l| now.as_ref() == Some(&l.code)).map_or(0, |at| at + 1);
        let row = adw::ComboRow::builder().name("tongue-chat").title(tr("Translate letters from"));
        let row = row.model(&gtk::StringList::new(&names)).selected(at as u32).build();
        row.add_prefix(&gtk::Image::from_icon_name("preferences-desktop-locale-symbolic"));
        let app = Rc::downgrade(self);
        row.connect_selected_notify(move |row| {
            let Some(app) = app.upgrade() else { return };
            let code = (row.selected() as usize).checked_sub(1).and_then(|at| all.get(at));
            if let Some(client) = app.client() {
                app.check(client.set_chat_tongue(id, code.map(|l| &*l.code)));
            }
        });
        row.upcast()
    }

    /// By hand, one letter.
    pub(crate) fn translate(self: &Rc<Self>, m: &Message) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        // Nothing has been downloaded yet: it is asked for on that page and nowhere else.
        if client.readable().is_ok_and(|all| all.is_empty()) {
            return self.ask_tongues();
        }
        let seq = m.seq;
        self.background(move || client.translate(id, seq), |app, done| _ = app.check(done));
    }

    pub(crate) fn show_original(self: &Rc<Self>, m: &Message) {
        if let (Some(client), Some(id)) = (self.client(), self.current.get()) {
            self.check(client.show_original(id, m.seq, true));
        }
    }
}

/// Words of somebody else, and not only a smile for a story.
pub(crate) fn may_translate(m: &Message) -> bool {
    !m.outgoing && matches!(m.body, Body::Text(_)) && !m.story.is_some_and(|story| story.reaction)
}
