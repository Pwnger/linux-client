//! Disappearing messages and reactions in a chat.

use std::rc::Rc;

use adw::prelude::*;
use msgr_core::echoes::brief;
use msgr_core::fading::USUAL;
use msgr_core::model::{Message, Reacted, Standing};

use crate::dialogs::{dialog, note};
use crate::tr::{fill, span, tr};
use crate::{App, put_away};

/// The time span in words, 0 means off.
pub(crate) fn words(seconds: u32) -> String {
    if seconds == 0 { tr("off").into() } else { span(seconds) }
}

/// A line in the middle of the chat: who changed the time.
pub(crate) fn event(m: &Message, seconds: u32, other: &str) -> String {
    let name = m.from.as_ref().map_or(other, |(_, name)| name);
    let who = if m.outgoing { tr("You") } else { name };
    let words_ = tr("{name}: disappearing messages: {time}");
    fill(words_, &[("name", who), ("time", &words(seconds))])
}

/// How many reactions stand under a letter.
const MOST: usize = 4;

impl App {
    pub(crate) fn ask_timer(self: &Rc<Self>) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        let Some(now) = self.check(client.timer(id)) else { return };
        let title = tr("Disappearing messages");
        let (dialog, body) = dialog("timer", title);
        body.append(&note(tr(
            "New messages will be erased for everyone: your own after this time since sending, \
             others after reading. A message that has not been delivered yet stays with you while we \
             keep trying. This does not stop a screenshot or a copy.",
        )));
        // In a group the leader sets the time.
        let ours = self.group().is_none_or(|g| g.leads && g.standing == Standing::Member);
        if !ours {
            let text = tr("The leader sets the time for everyone");
            body.append(&note(text));
        }
        let list = adw::PreferencesGroup::new();
        let mut spans = USUAL.to_vec();
        // Another client may have set a time that is not in our list.
        if !spans.contains(&now) {
            spans.push(now);
            spans.sort_unstable();
        }
        let mut first: Option<gtk::CheckButton> = None;
        for seconds in spans {
            let mark = gtk::CheckButton::builder().active(seconds == now).build();
            mark.set_group(first.as_ref());
            first.get_or_insert_with(|| mark.clone());
            let row = adw::ActionRow::builder().name(format!("timer-{seconds}"));
            let row = row.title(words(seconds)).activatable_widget(&mark).sensitive(ours).build();
            row.add_prefix(&mark);
            list.add(&row);
            let app = self.clone();
            mark.connect_toggled(move |mark| {
                let Some(client) = app.client().filter(|_| mark.is_active()) else { return };
                let done = client.set_timer(id, seconds);
                let Some(dialog) = app.top_dialog() else { return };
                if done.is_ok() {
                    dialog.set_widget_name(&format!("timer {seconds}"));
                } else {
                    // Drawn anew: the mark returns to the time in force. What went wrong is told there.
                    put_away(&dialog);
                    app.ask_timer();
                    app.check(done);
                }
            });
        }
        body.append(&list);
        dialog.set_widget_name(&format!("timer {now}"));
        dialog.present(Some(&self.window));
    }

    /// The other side has changed the time while the choice is on the screen.
    pub(crate) fn renew_timer(self: &Rc<Self>) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        let Some(dialog) = self.top_dialog() else { return };
        let name = dialog.widget_name();
        if let Some(shown) = name.strip_prefix("timer ")
            && let Some(now) = self.check(client.timer(id))
            && *shown != now.to_string()
        {
            put_away(&dialog);
            self.ask_timer();
        }
    }

    /// Puts a reaction, and takes our own same one away.
    fn react(self: &Rc<Self>, seq: u64, emoji: &str, mine: bool) -> bool {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return false };
        self.check(client.react(id, seq, if mine { "" } else { emoji })).is_some()
    }

    pub(crate) fn ask_reaction(self: &Rc<Self>, m: &Message) {
        let (dialog, body) = dialog("reaction", tr("Reaction"));
        let mine: Vec<_> = m.reactions.iter().filter(|r| r.mine).map(|r| r.emoji.clone()).collect();
        let (app, window, seq, ours) = (self.clone(), dialog.downgrade(), m.seq, mine.clone());
        let choose = move |emoji: &str| {
            let again = ours.iter().any(|own| own == emoji);
            if app.react(seq, emoji, again)
                && let Some(window) = window.upgrade()
            {
                window.close();
            }
        };
        // Under a post of a channel stand only these: with a free choice one could write to its readers.
        if m.post == 0 {
            body.append(&self.board(mine, choose));
        } else {
            body.append(&self.few(&mine, choose));
        }
        dialog.present(Some(&self.window));
    }

    /// Reactions over the lower edge of a message: a press adds the same one or takes ours away. And the room they take.
    pub(crate) fn reactions(self: &Rc<Self>, m: &Message) -> (gtk::Box, i32) {
        let row = gtk::Box::builder().spacing(4).css_classes(["reactions"]).build();
        row.set_halign(gtk::Align::Start);
        row.set_valign(gtk::Align::End);
        let mut all = m.reactions.clone();
        let said = |r: &Reacted| match r.count {
            1 => r.emoji.clone(),
            count => format!("{} {}", r.emoji, brief(u32::try_from(count).unwrap_or(u32::MAX))),
        };
        let wide = all.iter().any(|r| r.count > 99);
        let (most, each) = if wide { (MOST - 1, 76) } else { (MOST, 46) };
        // More would not fit into a narrow window: the rest is behind one button. Ours is always seen.
        if all.len() > most {
            all.sort_by_key(|r| !r.mine);
            let rest = all.split_off(most - 1);
            let words = rest.iter().map(said).collect::<Vec<_>>().join("  ");
            let more = gtk::Button::builder().name(format!("more-{}", m.seq)).tooltip_text(&words);
            let more = more.label(format!("+{}", rest.len())).css_classes(["reacted"]).build();
            more.update_property(&[gtk::accessible::Property::Label(&words)]);
            let (app, m) = (self.clone(), m.clone());
            more.connect_clicked(move |_| {
                if m.may_react() {
                    app.ask_reaction(&m);
                }
            });
            row.append(&more);
        }
        let width = each * i32::try_from(m.reactions.len().min(most)).unwrap_or_default();
        for r in all.into_iter().rev() {
            let label = said(&r);
            let Reacted { emoji, mine, .. } = r;
            let button = gtk::ToggleButton::builder().name(format!("reacted-{emoji}"));
            let button = button.label(label).active(mine).css_classes(["reacted"]).build();
            // An old post of a channel keeps its numbers, and nobody counts any longer.
            button.set_can_target(m.may_react());
            button.set_focusable(m.may_react());
            let (app, seq) = (self.clone(), m.seq);
            button.connect_clicked(move |button| {
                if !app.react(seq, &emoji, mine) {
                    button.set_active(mine);
                }
            });
            row.prepend(&button);
        }
        (row, width)
    }
}
