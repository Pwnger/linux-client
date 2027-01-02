//! Emphasis and links in the texts of a chat. In a field one selects the words and chooses a style from the menu or with
//! the keys.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib, pango};
use msgr_core::model::Message;
use msgr_core::styled::{BOLD, HIDDEN, ITALIC, Link, Run, STRIKE, Style, Styled, UNDERLINE, runs};

use crate::dialogs::outlive_layout;
use crate::tr::{fill, tr};
use crate::veil::Veil;
use crate::{App, wipe};

/// The style of every sign in a field. GTK tells exactly what is put in and what is taken out.
#[derive(Clone, Default)]
pub(crate) struct Emphasis(Rc<RefCell<Vec<Style>>>);

impl Emphasis {
    pub fn of(entry: &gtk::Entry) -> Self {
        let this = Self::default();
        let styles = this.0.clone();
        // The bindings have no methods for these two signals.
        entry.buffer().connect_local("inserted-text", false, move |values| {
            // The text itself may be longer than what had room.
            let (at, count) = (number(values, 1)?, number(values, 3)?);
            let mut all = styles.borrow_mut();
            // Inside of a styled part the new letters are a part of it, at its edges they are not.
            let near = |i: usize| all.get(i).copied().unwrap_or_default();
            let style = at.checked_sub(1).map_or(0, near) & near(at);
            let at = at.min(all.len());
            all.splice(at..at, std::iter::repeat_n(style, count));
            None
        });
        let styles = this.0.clone();
        entry.buffer().connect_local("deleted-text", false, move |values| {
            let (at, count) = (number(values, 1)?, number(values, 2)?);
            let mut all = styles.borrow_mut();
            let (at, end) = (at.min(all.len()), at.saturating_add(count).min(all.len()));
            all.drain(at..end);
            None
        });
        let painter = this.clone();
        entry.connect_changed(move |entry| painter.paint(entry));

        let (actions, menu) = (gio::SimpleActionGroup::new(), gio::Menu::new());
        let keys = gtk::ShortcutController::new();
        // The field has its own keys for some of these.
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        for (name, label, key, style) in [
            ("bold", tr("Bold"), "<Control>b|<Meta>b", BOLD),
            ("italic", tr("Italic"), "<Control>i|<Meta>i", ITALIC),
            ("underline", tr("Underline"), "<Control>u|<Meta>u", UNDERLINE),
            ("strike", tr("Strikethrough"), "<Control><Shift>x|<Meta><Shift>x", STRIKE),
            ("hidden", tr("Hidden"), "<Control><Shift>p|<Meta><Shift>p", HIDDEN),
        ] {
            let action = gio::SimpleAction::new(name, None);
            action.set_enabled(false);
            let (field, styles) = (entry.downgrade(), this.clone());
            action.connect_activate(move |_, _| {
                if let Some(entry) = field.upgrade() {
                    styles.switch(&entry, style);
                }
            });
            for property in ["cursor-position", "selection-bound"] {
                let action = action.clone();
                entry.connect_notify_local(Some(property), move |entry, _| {
                    action.set_enabled(entry.selection_bounds().is_some());
                });
            }
            actions.add_action(&action);
            let name = format!("style.{name}");
            menu.append(Some(label), Some(&name));
            let key = gtk::ShortcutTrigger::parse_string(key);
            keys.add_shortcut(gtk::Shortcut::new(key, Some(gtk::NamedAction::new(&name))));
        }
        entry.insert_action_group("style", Some(&actions));
        entry.set_extra_menu(Some(&menu));
        entry.add_controller(keys);
        this
    }

    pub fn read(&self, entry: &gtk::Entry) -> Styled {
        entry.text().chars().zip(self.0.borrow().iter().copied()).collect()
    }

    pub fn put(&self, entry: &gtk::Entry, text: &Styled) {
        wipe(entry);
        entry.set_text(&text.plain());
        self.0.replace(text.letters().map(|(_, style)| style).collect());
        self.paint(entry);
    }

    /// If the whole selection has the style already, it is taken away.
    fn switch(&self, entry: &gtk::Entry, style: Style) {
        let Some((from, to)) = entry.selection_bounds() else { return };
        if let Some(chosen) = self.0.borrow_mut().get_mut(from as usize..to as usize) {
            let has = chosen.iter().all(|s| s & style != 0);
            chosen.iter_mut().for_each(|s| *s = if has { *s & !style } else { *s | style });
        }
        self.paint(entry);
    }

    fn paint(&self, entry: &gtk::Entry) {
        let styles = self.0.borrow();
        let runs = runs(entry.text().chars().zip(styles.iter().copied()));
        let all = attributes(&runs);
        // Whoever writes the hidden words has to read them.
        for run in runs.iter().filter(|run| run.style & HIDDEN != 0) {
            add(&all, run, pango::AttrColor::new_background(0x9000, 0x9000, 0x9000));
            add(&all, run, pango::AttrInt::new_background_alpha(0x6000));
        }
        entry.set_attributes(&all);
    }
}

fn number(values: &[glib::Value], i: usize) -> Option<usize> {
    values.get(i)?.get::<u32>().ok()?.try_into().ok()
}

fn attributes(runs: &[Run]) -> pango::AttrList {
    let all = pango::AttrList::new();
    for run in runs {
        for (style, attribute) in [
            (BOLD, pango::AttrInt::new_weight(pango::Weight::Bold)),
            (ITALIC, pango::AttrInt::new_style(pango::Style::Italic)),
            (UNDERLINE, pango::AttrInt::new_underline(pango::Underline::Single)),
            (STRIKE, pango::AttrInt::new_strikethrough(true)),
        ] {
            if run.style & style != 0 {
                add(&all, run, attribute);
            }
        }
    }
    all
}

fn add(all: &pango::AttrList, run: &Run, attribute: impl Into<pango::Attribute>) {
    let mut attribute = attribute.into();
    attribute.set_start_index(u32::try_from(run.start).unwrap_or(u32::MAX));
    attribute.set_end_index(u32::try_from(run.end).unwrap_or(u32::MAX));
    all.insert(attribute);
}

/// The only tags in it are ours: everything from the letter is escaped.
pub(crate) fn markup(plain: &str, links: &[Link]) -> String {
    let part = |from, to| glib::markup_escape_text(plain.get(from..to).unwrap_or_default());
    let (mut out, mut at) = (String::new(), 0);
    for link in links {
        let address = glib::markup_escape_text(&link.address);
        out += &part(at, link.start);
        out += &format!("<a href=\"{address}\">{}</a>", part(link.start, link.end));
        at = link.end;
    }
    out + &part(at, plain.len())
}

impl App {
    /// The words of a letter: the beginning of a long one, and what is hidden under sand until it is pressed. Somebody
    /// else's text must not draw anything but itself.
    pub(crate) fn words(self: &Rc<Self>, m: &Message, text: &Styled) -> gtk::Widget {
        let (whole, seq) = (m.translated().unwrap_or(text), m.seq);
        let head = if self.chat.unfolded.borrow().contains(&seq) { None } else { whole.head() };
        let text = head.as_ref().unwrap_or(whole);
        let runs = text.runs();
        let covered = !self.chat.uncovered.borrow().contains(&seq);
        let hides = |link: &Link| {
            let over = |run: &&Run| run.start < link.end && link.start < run.end;
            covered && runs.iter().filter(over).any(|run| run.style & HIDDEN != 0)
        };
        // Found in the whole text: cut in two, an address would lead elsewhere.
        let (mut links, seen) = (m.links(), text.plain());
        links.retain(|link| link.end <= seen.len() && !hides(link));
        let label = gtk::Label::builder().name(format!("text-{seq}")).wrap(true).selectable(true);
        let label = label.wrap_mode(pango::WrapMode::WordChar).max_width_chars(60).xalign(0.0);
        let label = label.attributes(&attributes(&runs)).build();
        if links.is_empty() {
            label.set_label(&seen);
        } else {
            label.set_markup(&markup(&seen, &links));
            let app = Rc::downgrade(self);
            label.connect_activate_link(move |_, address| {
                let link = links.iter().find(|l| l.address == address);
                if let Some((app, link)) = app.upgrade().zip(link) {
                    app.ask_open(link, seq);
                }
                glib::Propagation::Stop
            });
        }
        let hidden = covered && runs.iter().any(|run| run.style & HIDDEN != 0);
        let shown = if hidden { self.veiled(&label, text, seq).upcast() } else { label.upcast() };
        if head.is_none() {
            return shown;
        }
        let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let more = gtk::Button::builder().name(format!("whole-{seq}")).halign(gtk::Align::Start);
        let words = gtk::Label::builder().label(tr("Click to see it in full")).wrap(true);
        let words = words.xalign(0.0).build();
        let more = more.child(&words).css_classes(["flat", "more"]).build();
        let app = Rc::downgrade(self);
        more.connect_clicked(move |_| app.upgrade().iter().for_each(|app| app.unfold(seq)));
        column.append(&shown);
        column.append(&more);
        column.upcast()
    }

    fn veiled(self: &Rc<Self>, label: &gtk::Label, text: &Styled, seq: u64) -> Veil {
        let veil = Veil::over(label, text);
        veil.set_widget_name(&format!("veil-{seq}"));
        let click = gtk::GestureClick::new();
        let app = Rc::downgrade(self);
        click.connect_released(move |click, _, x, y| {
            let veil = click.widget().and_downcast::<Veil>();
            if let Some(app) = app.upgrade().filter(|_| veil.is_some_and(|v| v.covers(x, y))) {
                app.reveal(seq);
            }
        });
        veil.add_controller(click);
        self.chat.veils.borrow_mut().push(veil.downgrade());
        veil
    }

    /// Shows the hidden words of a letter until the chat is left.
    pub(crate) fn reveal(self: &Rc<Self>, seq: u64) {
        if !self.chat.uncovered.borrow_mut().insert(seq) {
            return;
        }
        let act = self.act(move |app| app.renew_letters(|m| m.seq == seq));
        match self.part_of(&format!("veil-{seq}")).and_downcast::<Veil>() {
            Some(veil) => veil.lift(act),
            None => act(),
        }
    }

    /// The whole of a long letter. What is above it stays where it is.
    pub(crate) fn unfold(self: &Rc<Self>, seq: u64) {
        if self.chat.unfolded.borrow_mut().insert(seq) {
            self.chat.follow.set(false);
            self.renew_letters(|m| m.seq == seq);
        }
    }

    fn ask_open(self: &Rc<Self>, link: &Link, seq: u64) {
        if link.own {
            return self.ask_join(&link.address, Some(seq));
        }
        self.shut();
        self.bind(seq, &self.ask_site(link));
    }

    /// The text of a link may say anything, so the person sees where it really leads.
    pub(crate) fn ask_site(self: &Rc<Self>, link: &Link) -> adw::AlertDialog {
        // The address may be long, so it comes last.
        let about = tr(
            "The browser opens it directly, not through Tor: the site will see your IP address.",
        );
        let mut text = about.to_owned();
        if let Some(name) = &link.name {
            text += &format!("\n\n{}", fill(tr("The name of the site: {name}"), &[("name", name)]));
        }
        text += &format!("\n\n{}", link.address);
        let dialog = adw::AlertDialog::new(Some(tr("Open the link?")), Some(&text));
        dialog.add_responses(&[
            ("cancel", tr("Cancel")),
            ("copy", tr("Copy")),
            ("open", tr("Open")),
        ]);
        dialog.set_close_response("cancel");
        outlive_layout(&dialog);
        let (app, address) = (self.clone(), link.address.clone());
        dialog.connect_response(None, move |_, answer| match answer {
            "open" => app.launch(&address),
            "copy" => {
                app.window.clipboard().set_text(&address);
                app.toast(tr("Link copied"));
            }
            _ => {}
        });
        dialog.present(Some(&self.window));
        dialog
    }
}

#[cfg(test)]
mod tests {
    use msgr_core::styled::links;

    use super::*;

    #[test]
    fn a_letter_brings_no_tags_of_its_own() {
        let text = "<b>да</b> & \"a.com/?x=1&y='2'\" <a href=\"evil\">";
        let made = markup(text, &links(text));
        let (_, shown, _) = pango::parse_markup(
            &made.replace("<a href=", "<span size=\"1\" lang=").replace("</a>", "</span>"),
            '\0',
        )
        .unwrap();
        assert_eq!(shown, text);
        assert_eq!(made.matches("<a href=").count(), 1);
        assert!(made.contains("<a href=\"https://a.com/?x=1&amp;y=%272\">"), "{made}");
    }
}
