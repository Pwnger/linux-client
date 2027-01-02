//! Letters in other languages: the files that translate them, and the chats where that is done by itself.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use msgr_core::client::{Client, ClientError};
use msgr_core::model::{Body, Message};
use msgr_core::tongues::{Had, MIDDLE, Offer};
use msgr_net::net::State;
use msgr_words::tongues::tongue;

use crate::dialogs::{dialog, note};
use crate::files::weight;
use crate::tr::{error, fill, tr};
use crate::{App, icon_button, signs};

/// The theme has none: a letter of one language and a letter of another.
pub(crate) const SIGN: &str = "M1.5,4H8.5M5,2.2V4M7.2,4C6.6,6.6 4.4,8.8 2,9.8M3.2,5.8C4,7.6 5.6,9 7.4,9.8M7.6,14L10.9,6.4L14.2,14M8.7,11.6H13.1";

/// The same letter with the way back to it.
pub(crate) const BACK: &str = "M2,14L5.3,6.4L8.6,14M3.1,11.6H7.5M7.2,3.4H11.2A3.2,3.2 0 0 1 14.4,6.6V9.4M9.2,1.4L7.2,3.4L9.2,5.4";

const DOWNLOAD: &str = "folder-download-symbolic";

/// How far a language has come: what it can be asked for with, a ring while it comes, and a sign that it is here.
struct Way {
    stack: gtk::Stack,
    ring: adw::TimedAnimation,
}

impl Way {
    /// `again`: what is on its way may still be asked for another way.
    fn new(
        code: &str,
        place: &str,
        take: &impl IsA<gtk::Widget>,
        again: impl Fn() + 'static,
    ) -> Self {
        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade);
        let stack = stack.name(format!("{place}-{code}")).valign(gtk::Align::Center).build();
        let (area, ring) = signs::ring(0.0);
        area.set_content_width(30);
        area.set_content_height(30);
        let coming = gtk::Button::builder().child(&area).css_classes(["flat", "circular"]);
        let coming =
            coming.name(format!("{place}-again-{code}")).valign(gtk::Align::Center).build();
        coming.set_tooltip_text(Some(tr("Through Tor or directly")));
        coming.connect_clicked(move |_| again());
        let here = gtk::Image::from_icon_name("object-select-symbolic");
        here.add_css_class("accent");
        here.update_property(&[gtk::accessible::Property::Label(tr("Downloaded"))]);
        stack.add_named(take, Some("take"));
        stack.add_named(&coming, Some("comes"));
        stack.add_named(&here, Some("here"));
        Self { stack, ring }
    }

    fn show(&self, had: Option<&Had>) {
        if let Some(had) = had {
            signs::flow(&self.ring, f64::from(had.got) / f64::from(had.size.max(1)));
        }
        self.stack.set_visible_child_name(match had {
            None => "take",
            Some(had) if had.ready => "here",
            Some(_) => "comes",
        });
    }
}

/// How much of it is here.
fn amount(had: &Had) -> String {
    let all = weight(had.size.into());
    let part = [("part", &*weight(had.got.into())), ("all", &*all)];
    if had.ready { all.clone() } else { fill(tr("{part} of {all}"), &part) }
}

/// The name its own people use, and the one in the language of the window.
fn names(code: &str, name: &str) -> String {
    let ours = tongue(code);
    if ours.is_empty() || ours == name { name.into() } else { format!("{name} · {ours}") }
}

/// The name in the language of the window: there is little room in a row.
fn short(client: &Client, code: &str) -> String {
    match tongue(code) {
        "" => own_name(client, code),
        name => name.into(),
    }
}

fn own_name(client: &Client, code: &str) -> String {
    let all = client.languages();
    all.into_iter().find(|l| l.code == code).map_or_else(|| code.into(), |l| l.name)
}

/// What is downloaded for a language, and whether the general package comes along. With English it is that package alone.
fn load(client: &Client, code: &str) -> Result<(u32, bool), ClientError> {
    let (own, had) = client.tongues()?;
    let all = client.languages();
    let size = |code: &str| all.iter().find(|l| l.code == code);
    // What is here already does not come a second time.
    let left = |had: &Had| had.size.saturating_sub(had.got);
    let here = had.iter().find(|had| had.own);
    let general =
        here.map_or_else(|| own.and_then(|own| size(&own)?.own).unwrap_or_default(), left);
    if code == MIDDLE {
        return Ok((general, false));
    }
    let read = had.iter().find(|had| !had.own && had.code == code);
    let read = read.map_or_else(|| size(code).and_then(|l| l.read).unwrap_or_default(), left);
    let along = here.is_none();
    Ok((if along { read + general } else { read }, along))
}

impl App {
    /// The language of the window, if the person has chosen one, and then those of the system.
    pub(crate) fn speaks(&self) -> Vec<String> {
        let chosen = self.settings.borrow().language;
        let chosen = Some(chosen).filter(|chosen| *chosen != crate::tr::system());
        let system = glib::language_names().into_iter().map(Into::into);
        chosen.map(String::from).into_iter().chain(system).collect()
    }

    /// What is on the screen about languages, drawn anew.
    pub(crate) fn tongues_changed(&self) {
        for name in ["tongues", "tongue-load", "tongue-chat"] {
            // Outside the borrow, as with all of them.
            let draw = self.renew.borrow().get(name).cloned();
            draw.iter().for_each(|draw| draw());
        }
    }

    pub(crate) fn ask_tongues(self: &Rc<Self>) {
        let (dialog, body) = dialog("tongues", tr("Translation"));
        body.set_height_request(440);
        body.append(&note(tr(
            "Letters in other languages are translated on this computer. Nobody else sees them: neither the letter \
             nor the translation leaves it.",
        )));
        let own = adw::PreferencesGroup::new();
        let choose = adw::ActionRow::builder().name("tongue-own").activatable(true);
        let choose = choose.use_markup(false).title(tr("Translate into")).build();
        let now = gtk::Label::builder().name("tongue-into").css_classes(["dim-label"]).build();
        choose.add_suffix(&now);
        choose.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let act = self.act(App::pick_tongue);
        choose.connect_activated(move |_| act());
        own.add(&choose);
        let here = adw::PreferencesGroup::builder().title(tr("Downloaded translations")).build();
        let add = icon_button("tongue-add", DOWNLOAD, tr("Download languages"));
        add.set_css_classes(&["flat", "circular"]);
        let act = self.act(|app| app.load_tongues(None));
        add.connect_clicked(move |_| act());
        here.set_header_suffix(Some(&add));
        let waits = note(tr("Goes on as soon as there is a connection to Tor."));
        let wrong = gtk::Label::builder().name("tongue-wrong").wrap(true).xalign(0.0);
        let wrong = wrong.css_classes(["error"]).build();
        for part in [wrong.upcast_ref::<gtk::Widget>(), own.upcast_ref(), here.upcast_ref()] {
            body.append(part);
        }
        body.append(&waits);
        body.append(&note(tr(
            "To have all new letters of a chat translated, use the switch on the page of the contact. Any other letter is \
             translated by hand: press it with the right button or hold it, and choose “Translate”. “Show original” is \
             in the same menu.",
        )));
        let rows = RefCell::new(Vec::<(String, bool, adw::ActionRow, Way)>::new());
        let app = Rc::downgrade(self);
        let draw = move || {
            let Some(app) = app.upgrade() else { return };
            let Some(client) = app.client() else { return };
            let Some((mine, all)) = app.check(client.tongues()) else { return };
            now.set_label(
                &mine.as_ref().map_or_else(|| tr("Choose").into(), |c| short(&client, c)),
            );
            choose.set_subtitle(if mine.is_some() {
                ""
            } else {
                tr("There is no translation into your language yet. Choose another one that you understand.")
            });
            here.set_description(all.is_empty().then_some(tr("Nothing yet: press the arrow.")));
            if all.is_empty() {
                add.add_css_class("calls");
            } else {
                add.remove_css_class("calls");
            }
            let trouble = client.tongue_trouble().map(error);
            wrong.set_label(trouble.unwrap_or_default());
            wrong.set_visible(trouble.is_some());
            waits.set_visible(
                all.iter().any(|had| !had.ready && !had.direct)
                    && client.status().net != State::Ready,
            );
            // A row must not be replaced under the hand: only those that came or went are touched.
            let mut rows = rows.borrow_mut();
            rows.retain(|(code, own, row, _)| {
                let stays = all.iter().any(|had| had.code == *code && had.own == *own);
                if !stays {
                    here.remove(row);
                }
                stays
            });
            for had in &all {
                if !rows.iter().any(|(code, own, ..)| *code == had.code && *own == had.own) {
                    let (row, way) = app.tongue_row(had);
                    here.add(&row);
                    rows.push((had.code.clone(), had.own, row, way));
                }
                let drawn =
                    rows.iter().find(|(code, own, ..)| *code == had.code && *own == had.own);
                if let Some((_, _, row, way)) = drawn {
                    let package =
                        [("language", &*short(&client, &had.code)), ("size", &*amount(had))];
                    row.set_subtitle(&if had.own {
                        fill(tr("{language}, and telling languages apart · {size}"), &package)
                    } else {
                        amount(had)
                    });
                    way.stack.set_visible(!had.ready);
                    way.show(Some(had));
                }
            }
        };
        self.keep("tongues", &dialog, Rc::new(draw));
    }

    fn tongue_row(self: &Rc<Self>, had: &Had) -> (adw::ActionRow, Way) {
        let (code, own) = (if had.own { MIDDLE } else { &had.code }.to_owned(), had.own);
        let title = if own { tr("General package").into() } else { names(&code, &had.name) };
        let row = adw::ActionRow::builder().use_markup(false).title(&title).build();
        row.set_widget_name(&format!("tongue-{code}"));
        let (asked, name) = (code.clone(), title.clone());
        let again = self.act(move |app| app.take_tongue(&asked, &name));
        let way = Way::new(&code, "way", &gtk::Box::default(), again);
        row.add_suffix(&way.stack);
        let label = fill(tr("Delete: {name}"), &[("name", &title)]);
        let drop = icon_button(&format!("drop-{code}"), "user-trash-symbolic", &label);
        drop.set_valign(gtk::Align::Center);
        drop.add_css_class("flat");
        row.add_suffix(&drop);
        let act = self.act(move |app| {
            let gone = code.clone();
            let text = if own {
                tr("Without the general package nothing is translated any more. What has been translated stays. You \
                    can download it again at any time.")
            } else {
                tr("The files of the language will be deleted. What has been translated stays. You can download them \
                    again at any time.")
            };
            app.sure(&label, text, tr("Delete"), move |app, client| {
                app.check(client.remove_tongue(&gone));
            });
        });
        drop.connect_clicked(move |_| act());
        (row, way)
    }

    /// All languages there are, each with its button. `sought` stands first: somebody has written in it.
    pub(crate) fn load_tongues(self: &Rc<Self>, sought: Option<&str>) {
        let Some(client) = self.client() else { return };
        let Some((_, had)) = self.check(client.tongues()) else { return };
        let (dialog, body) = dialog("tongue-load", tr("Download languages"));
        body.set_height_request(440);
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None);
        let list = list.css_classes(["boxed-list"]).build();
        let mut all: Vec<Offer> = client.languages();
        // English comes with the general package.
        all.retain(|l| l.read.is_some_and(|size| size > 0));
        all.sort_by_key(|l| (sought != Some(&*l.code), tongue(&l.code).to_lowercase()));
        let mut rows = Vec::new();
        rows.push(self.load_row(&list, MIDDLE, tr("General package"), ""));
        for l in all {
            let size = weight(l.read.unwrap_or_default().into());
            rows.push(self.load_row(&list, &l.code, &names(&l.code, &l.name), &size));
        }
        for (code, row, _) in &rows {
            let first = if had.iter().any(|had| had.own) { sought } else { Some(MIDDLE) };
            if sought.is_some() && first == Some(&**code) {
                row.add_css_class("sought");
            }
        }
        body.append(&finder(&list));
        body.append(&list);
        let app = Rc::downgrade(self);
        let draw = move || {
            let Some(client) = app.upgrade().and_then(|app| app.client()) else { return };
            let Ok((mine, all)) = client.tongues() else { return };
            for (code, row, way) in &rows {
                let general = code == MIDDLE;
                // It may have been chosen from this very page. Nobody needs a translation from their own language.
                row.set_visible(mine.as_ref() != Some(code) || general);
                if general {
                    row.set_subtitle(&match &mine {
                        Some(mine) => fill(
                            tr("Tells languages apart and translates into your language: {language}"),
                            &[("language", &*short(&client, mine))],
                        ),
                        None => tr("First choose the language to translate into").into(),
                    });
                }
                way.show(
                    all.iter().find(|had| had.own == general && (general || had.code == *code)),
                );
            }
        };
        self.keep("tongue-load", &dialog, Rc::new(draw));
    }

    fn load_row(
        self: &Rc<Self>,
        list: &gtk::ListBox,
        code: &str,
        title: &str,
        about: &str,
    ) -> (String, adw::ActionRow, Way) {
        let row = adw::ActionRow::builder().use_markup(false).title(title).subtitle(about).build();
        row.set_widget_name(&format!("offer-{code}"));
        let label = fill(tr("Download: {name}"), &[("name", title)]);
        let take = icon_button(&format!("take-{code}"), DOWNLOAD, &label);
        take.set_css_classes(&["flat", "circular"]);
        let (code, title) = (code.to_owned(), title.to_owned());
        let asked = code.clone();
        let act = Rc::new(self.act(move |app| app.take_tongue(&asked, &title)));
        let again = act.clone();
        take.connect_clicked(move |_| act());
        let way = Way::new(&code, "state", &take, move || again());
        row.add_suffix(&way.stack);
        list.append(&row);
        (code, row, way)
    }

    /// The language letters are turned into. Those the person most likely understands stand first.
    fn pick_tongue(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        let Some((mine, had)) = self.check(client.tongues()) else { return };
        let near = client.near_tongues();
        let place = |code: &str| near.iter().position(|n| n == code).unwrap_or(near.len());
        let mut all: Vec<Offer> = client.languages();
        all.retain(|l| l.own.is_some());
        all.sort_by_key(|l| (place(&l.code), tongue(&l.code).to_lowercase()));
        let (dialog, body) = dialog("tongue-pick", tr("Translate into"));
        body.set_height_request(420);
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None);
        let list = list.css_classes(["boxed-list"]).build();
        let general = had.iter().any(|had| had.own);
        for l in all {
            let row = adw::ActionRow::builder().use_markup(false).activatable(true);
            let row = row.name(format!("into-{}", l.code)).title(names(&l.code, &l.name)).build();
            let same = mine.as_ref() == Some(&l.code);
            if same {
                row.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
            }
            let window = dialog.downgrade();
            let act = self.act(move |app| {
                window.upgrade().iter().for_each(|window| _ = window.close());
                app.turn_into(&l, general && !same);
            });
            row.connect_activated(move |_| act());
            list.append(&row);
        }
        let words = finder(&list);
        body.append(&words);
        body.append(&list);
        dialog.present(Some(&self.window));
        words.grab_focus();
    }

    /// Whoever had the general package wants the new one too, and is asked how it is to come.
    fn turn_into(self: &Rc<Self>, l: &Offer, had: bool) {
        let code = l.code.clone();
        if had {
            let bytes = l.own.unwrap_or_default();
            self.ask_way(&names(&l.code, &l.name), bytes, false, move |client, direct| {
                client.set_tongue(&code, Some(direct))
            });
        } else if let Some(client) = self.client() {
            self.check(client.set_tongue(&code, None));
        }
    }

    fn take_tongue(self: &Rc<Self>, code: &str, title: &str) {
        let Some(client) = self.client() else { return };
        if self.check(client.tongues()).is_some_and(|(own, _)| own.is_none()) {
            return self.pick_tongue();
        }
        let Some((bytes, along)) = self.check(load(&client, code)) else { return };
        let code = code.to_owned();
        self.ask_way(title, bytes, along, move |client, direct| client.take_tongue(&code, direct));
    }

    /// Nothing is downloaded before the person has been told how much it is and from where it comes.
    fn ask_way(
        self: &Rc<Self>,
        title: &str,
        bytes: u32,
        along: bool,
        take: impl Fn(&Client, bool) -> Result<(), ClientError> + 'static,
    ) {
        let text = tr(
            "{size} will be downloaded from our page on Hugging Face: the translation models of Mozilla, the makers of \
             Firefox.\n\nThrough Tor the site sees that somebody takes this language, and not \
             who.\n\nDirectly it is usually faster and works without Tor, but the site sees your internet address, and \
             your provider sees that you turn to this site.",
        );
        let mut text = fill(text, &[("size", &weight(bytes.into()))]);
        if along {
            let package = tr("The general package comes along: it is needed for every language.");
            text = format!("{package}\n\n{text}");
        }
        let ways = [
            ("direct", tr("Directly"), adw::ResponseAppearance::Default),
            ("tor", tr("Through Tor"), adw::ResponseAppearance::Suggested),
        ];
        self.choose(title, &text, &ways, move |app, way| {
            app.client().iter().for_each(|client| _ = app.check(take(client, way == "direct")));
        });
    }

    /// A language is missing: the person may go and get it.
    fn offer_tongue(self: &Rc<Self>, code: String) {
        let Some(client) = self.client() else { return };
        let name = [("language", &*short(&client, &code))];
        let (title, text) = if code == MIDDLE {
            let text = tr(
                "To translate, the program first needs the general package: it tells languages apart and translates \
                 into your language.",
            );
            (tr("Download the general package?").to_owned(), text.to_owned())
        } else {
            let text = tr(
                "These letters are in another language: {language}. To translate them, it has to be downloaded once.",
            );
            (fill(tr("Download a language: {language}?"), &name), fill(text, &name))
        };
        let yes = (tr("To the languages"), adw::ResponseAppearance::Suggested);
        self.ask(&title, &text, yes, move |app| app.load_tongues(Some(&code)));
    }

    /// On the page of a chat: whether its letters are translated by themselves.
    pub(crate) fn tongue_choice(self: &Rc<Self>, id: u32) -> gtk::Widget {
        let row = adw::SwitchRow::builder().name("tongue-chat").use_markup(false);
        let row = row.title(tr("Translate new letters")).build();
        row.add_prefix(&signs::sign(SIGN, ""));
        let (app, place) = (Rc::downgrade(self), row.downgrade());
        let draw = move || {
            let (Some(app), Some(row)) = (app.upgrade(), place.upgrade()) else { return };
            let Some(client) = app.client() else { return };
            let Ok(heard) = client.chat_tongue(id) else { return };
            row.set_active(heard.is_some());
            let language = heard.as_ref().and_then(|heard| heard.language.as_deref());
            let language = language.map(|code| short(&client, code)).unwrap_or_default();
            let missing = heard.as_ref().and_then(|heard| heard.missing.as_deref());
            row.set_subtitle(&match (&heard, missing) {
                (None, _) => String::new(),
                (_, Some(MIDDLE)) => tr("The general package is not downloaded").into(),
                (_, Some(_)) => {
                    fill(tr("Not downloaded yet: {language}"), &[("language", &language)])
                }
                (Some(_), None) if language.is_empty() => {
                    tr("The language is found by the last 5 letters").into()
                }
                (Some(_), None) => language,
            });
        };
        draw();
        self.renew.borrow_mut().insert("tongue-chat", Rc::new(draw));
        let app = Rc::downgrade(self);
        row.connect_active_notify(move |row| {
            let Some(app) = app.upgrade() else { return };
            let Some(client) = app.client() else { return };
            let on = row.is_active();
            if client.chat_tongue(id).is_ok_and(|heard| heard.is_some() == on) {
                return;
            }
            app.check(client.set_chat_tongue(id, on));
            app.tongues_changed();
            let missing = client.chat_tongue(id).ok().flatten().and_then(|heard| heard.missing);
            missing.into_iter().for_each(|code| app.offer_tongue(code));
        });
        row.upcast()
    }

    /// By hand, one letter.
    pub(crate) fn translate(self: &Rc<Self>, m: &Message) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        let seq = m.seq;
        self.background(
            move || client.translate(id, seq),
            move |app, done| {
                // It may take seconds, and the answer is of no use over another chat or page.
                if app.looks_at(id)
                    && app.bare()
                    // The question would cover the button that stops it.
                    && !app.records()
                    && let Some(Some(missing)) = app.check(done)
                {
                    app.offer_tongue(missing);
                }
            },
        );
    }

    pub(crate) fn show_original(self: &Rc<Self>, m: &Message) {
        if let (Some(client), Some(id)) = (self.client(), self.current.get()) {
            self.check(client.show_original(id, m.seq, true));
        }
    }
}

/// A field that leaves only the rows with these words.
fn finder(list: &gtk::ListBox) -> gtk::SearchEntry {
    let words = gtk::SearchEntry::builder().name("tongue-find");
    let words = words.placeholder_text(tr("Find a language")).build();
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
    words
}

/// Words of somebody else, and not only a smile for a story.
pub(crate) fn may_translate(m: &Message) -> bool {
    !m.outgoing && matches!(m.body, Body::Text(_)) && !m.story.is_some_and(|story| story.reaction)
}
