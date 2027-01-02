//! The right column: the chat and its letters.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use msgr_core::channels::ChannelView;
use msgr_core::client::{ClientError, ContactView};
use msgr_core::echoes::brief;
use msgr_core::groups::GroupView;
use msgr_core::media::{decode_voice, preview_photo};
use msgr_core::model::{Body, Echoed, Kind, Message, MessageStatus, Standing};
use msgr_core::styled::Styled;
use zeroize::Zeroizing;

use crate::carry::{Held, landing};
use crate::edit::Waiting;
use crate::emphasis::Emphasis;
use crate::letter::letter_of;
use crate::lists::Points;
use crate::menu::{Choice, choices, choices_button, offer};
use crate::pins::Pins;
use crate::stickers::Stage;
use crate::tr::{fill, tr};
use crate::veil::Veil;
use crate::wave::Wave;
use crate::{
    App, channels, fading, files, focus_in_place, groups, icon_button, leave_corner, signs, wipe,
};

/// So many messages are shown at once, and "Show earlier" adds as many.
const STEP: usize = 200;
/// A press this soon after files have gone is the second one of a double click.
const AGAIN: Duration = Duration::from_millis(500);

/// Whether the next press may still be the second one of a double one.
pub(crate) fn just(at: &Cell<Option<Instant>>) -> bool {
    at.get().is_some_and(|at| at.elapsed() < AGAIN)
}
/// So many pictures at once, each up to 4 MB: the way to an old letter may lead past hundreds of them.
const PHOTOS: usize = 100;
/// Twice the side they are shown with, for sharp screens.
const PREVIEW: u32 = 1024;
/// While the chat is being scrolled we look at it once in so many frames: each look may write to the database.
const GLANCE: u8 = 15;

/// Photos are decoded in the background while the window shows the chat.
#[derive(Clone)]
pub enum Photo {
    Loading,
    Damaged,
    /// There are too many already: this one waits for a click.
    Far,
    Ready(gdk::Texture),
}

/// What the line below the letters is busy with.
#[derive(Clone, Copy, PartialEq)]
pub enum Taking {
    /// Words.
    No,
    /// The microphone is on.
    Live,
    /// A recording waits for a decision.
    Held,
    /// Files wait for it. One of a sound can be heard.
    File { sounds: bool },
}

/// A file on its way: the ring and how much of it has gone. The letter itself is not drawn anew for that.
struct Moving {
    way: adw::TimedAnimation,
    percent: gtk::Label,
}

pub struct Chat {
    pub page: adw::NavigationPage,
    pub(crate) title: adw::WindowTitle,
    /// The name at the top opens the page of the contact, the group or the channel.
    about: gtk::Button,
    find: gtk::Button,
    timer: gtk::Button,
    /// The buttons that a system puts on the left stand here while the list of chats is too narrow for them.
    pub controls: gtk::WindowControls,
    body: gtk::Stack,
    /// Where things are dropped, and what is seen while they are held over it.
    pub(crate) ground: gtk::Overlay,
    landing: gtk::Revealer,
    pub list: gtk::Box,
    pub scroll: gtk::ScrolledWindow,
    /// The letters in the list, for the menu of a letter.
    pub(crate) letters: RefCell<Vec<Message>>,
    /// The same letters as they are drawn. Their buttons know the window, so it must not hold them itself.
    rows: RefCell<Vec<glib::WeakRef<gtk::Widget>>>,
    moving: RefCell<HashMap<u64, Moving>>,
    /// The lists that can be ticked, by their letters.
    pub(crate) points: RefCell<HashMap<u64, Points>>,
    /// The stickers of the letters, by their numbers.
    pub(crate) stickers: RefCell<HashMap<u64, Rc<Stage>>>,
    /// Letters whose hidden words have been uncovered, and long ones that are shown in full. Until the chat is left.
    pub(crate) uncovered: RefCell<HashSet<u64>>,
    pub(crate) unfolded: RefCell<HashSet<u64>>,
    pub(crate) menu: gtk::Popover,
    pub(crate) follow: Cell<bool>,
    pub shown: Cell<usize>,
    /// The last letter that is drawn: what comes after it comes before the eyes.
    newest: Cell<u64>,
    /// The last to come of the letters that have been on the screen since the chat was opened.
    pub(crate) seen: Cell<u64>,
    /// In so many frames we look what is on the screen.
    looking: Cell<u8>,
    /// Since that was decided the letters have moved on.
    moved: Cell<bool>,
    /// So many times we are on the way to a letter.
    jumps: Cell<u8>,
    /// A way to a letter that has not left the end of the chat yet, and whether the list has begun to move.
    leaves: Cell<Option<bool>>,
    /// The newest order where to stand: one before it, still on its way, is over.
    aim: Cell<u32>,
    /// The sand over hidden words: it drifts only where it is seen.
    pub(crate) veils: RefCell<Vec<glib::WeakRef<Veil>>>,
    pub(crate) pins: Pins,
    composer: gtk::Box,
    /// Stickers that go with the emoji in the field.
    pub(crate) hints: gtk::Revealer,
    /// When files that waited by the field were sent.
    pub(crate) sent: Cell<Option<Instant>>,
    /// The same of words. Words may follow words at once, a file may not.
    pub(crate) wrote: Cell<Option<Instant>>,
    /// The message being answered, above the input field.
    quote: gtk::Box,
    quoted: gtk::Label,
    unquote: gtk::Button,
    /// Instead of the input line in someone else's channel.
    reader: gtk::Label,
    unblock: gtk::Button,
    /// The field with what stands in it: emoji on the left, and on the right a photo, any file or a list.
    field: gtk::Box,
    pub(crate) smiles: gtk::MenuButton,
    attach: gtk::MenuButton,
    /// The files that wait by the field, the sound of the only one, and the photos still to be looked over.
    pub(crate) held: RefCell<Vec<Held>>,
    /// They were told to go, and are being looked at first. The same press is known by the same pointer.
    pub(crate) asking: RefCell<Option<Rc<()>>>,
    pub(crate) sound: RefCell<Option<Arc<Zeroizing<Vec<i16>>>>>,
    pub(crate) photos: RefCell<VecDeque<Waiting>>,
    /// One of them is being read or waits for its place on the screen.
    pub(crate) opening: Cell<bool>,
    /// Changes whenever the chat is left: a photo that was meant for the last visit opens nowhere.
    pub(crate) visit: Cell<u32>,
    /// As long as the chat stays open: what is being read for its letters is wanted no longer.
    staying: RefCell<Arc<()>>,
    /// How many times the field has been changed.
    pub(crate) edits: Cell<u32>,
    /// Whether a list can be sent here.
    lists: Cell<bool>,
    /// Their name and size.
    file: gtk::Box,
    file_name: gtk::Label,
    file_size: gtk::Label,
    /// The recording is for one hearing.
    pub(crate) once: gtk::ToggleButton,
    pub(crate) entry: gtk::Entry,
    pub(crate) emphasis: Emphasis,
    taking: Cell<Taking>,
    /// Instead of the input field while recording: a red dot or the button to listen, the picture and the time.
    voice: gtk::Box,
    dot: gtk::Box,
    pub(crate) listen: gtk::Button,
    pub(crate) wave: Wave,
    pub(crate) recording: gtk::Label,
    /// What it is said to be.
    pub(crate) recorded: gtk::Box,
    record: gtk::Button,
    pub(crate) cancel: gtk::Button,
    pub(crate) send: gtk::Button,
}

impl Chat {
    /// Something else is about to go with the button. A finger that is on it already has not seen that: its press comes to nothing.
    pub(crate) fn let_press_go(&self) {
        if self.send.state_flags().contains(gtk::StateFlags::ACTIVE) {
            self.send.set_sensitive(false);
            self.send.set_sensitive(true);
        }
    }

    pub fn new() -> Self {
        let title = adw::WindowTitle::new("", "");
        let about = gtk::Button::builder().name("about").child(&title).css_classes(["flat"]);
        let about = about.tooltip_text(tr("Profile")).visible(false).build();
        about.set_action_name(Some("win.about"));
        let find = icon_button("find-here", "edit-find-symbolic", tr("Search this chat"));
        find.set_action_name(Some("win.find-here"));
        let timer = gtk::Button::builder().name("timer").child(&signs::sign(signs::FADING, ""));
        // As the theme knows a button with an icon of its own.
        let timer = timer.action_name("win.timer").css_classes(["image-button", "flat"]).build();
        let controls = gtk::WindowControls::new(gtk::PackType::Start);
        controls.set_visible(false);
        let header = adw::HeaderBar::builder().title_widget(&about).build();
        header.pack_start(&controls);
        leave_corner(&header);
        header.pack_end(&timer);
        header.pack_end(&find);

        let list = gtk::Box::builder().name("messages").spacing(6).margin_top(12);
        let list = list.orientation(gtk::Orientation::Vertical);
        let list = list.margin_bottom(12).margin_start(12).margin_end(12).build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        // The content has its natural height: the minimum height of a photo, which can shrink, is zero.
        if let Some(view) = scroll.child().and_downcast::<gtk::Viewport>() {
            view.set_vscroll_policy(gtk::ScrollablePolicy::Natural);
        }
        // Not in the list: that one is built anew under an open menu.
        let letter = choices();
        letter.set_parent(&scroll);
        let last = letter.clone();
        scroll.connect_destroy(move |_| last.unparent());
        let attach = choices_button("mail-attachment-symbolic", tr("Attach"), &attachments(true));
        attach.set_direction(gtk::ArrowType::Up);
        attach.set_widget_name("attach");
        let label = tr("Emoji");
        let smiles = gtk::MenuButton::builder().name("smiles").icon_name("face-smile-symbolic");
        let smiles = smiles.tooltip_text(label).direction(gtk::ArrowType::Up).build();
        smiles.update_property(&[gtk::accessible::Property::Label(label)]);
        let once = gtk::ToggleButton::builder().name("once").label("1").css_classes(["circular"]);
        let label = tr("Can be heard once");
        let once = once.tooltip_text(label).build();
        once.update_property(&[gtk::accessible::Property::Label(label)]);
        let label = tr("Message");
        let entry = gtk::Entry::builder().name("entry").hexpand(true).placeholder_text(label);
        let entry = entry.build();
        entry.update_property(&[gtk::accessible::Property::Label(label)]);
        let field = gtk::Box::builder().css_classes(["field"]).hexpand(true).build();
        field.append(&smiles);
        field.append(&entry);
        field.append(&attach);
        let voice = gtk::Box::builder().name("recorded").spacing(10).hexpand(true).build();
        let dot = gtk::Box::builder().css_classes(["on-air"]).valign(gtk::Align::Center).build();
        let listen = icon_button("listen", "media-playback-start-symbolic", tr("Play"));
        let wave = Wave::new(tr("Recording"));
        wave.area.set_widget_name("wave-own");
        wave.area.set_hexpand(true);
        // In a narrow window the buttons beside it need the room.
        wave.area.set_content_width(60);
        let recording = gtk::Label::builder().name("recording").css_classes(["numeric"]);
        let recording = recording.accessible_role(gtk::AccessibleRole::Presentation);
        let recording = recording.width_chars(5).build();
        // The label would give out its text as it is, whatever it is called.
        let recorded = gtk::Box::builder().accessible_role(gtk::AccessibleRole::Group).build();
        recorded.append(&recording);
        let file_name = gtk::Label::builder().name("held").xalign(0.0).build();
        file_name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let file_size = gtk::Label::builder().css_classes(["caption", "dim-label"]).build();
        file_size.set_xalign(0.0);
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        words.append(&file_name);
        words.append(&file_size);
        words.set_valign(gtk::Align::Center);
        let file = gtk::Box::builder().spacing(10).css_classes(["comes"]).build();
        file.append(&gtk::Image::from_icon_name("text-x-generic-symbolic"));
        file.append(&words);
        let parts: [&gtk::Widget; 5] = [
            dot.upcast_ref(),
            file.upcast_ref(),
            listen.upcast_ref(),
            wave.area.upcast_ref(),
            recorded.upcast_ref(),
        ];
        parts.iter().for_each(|part| voice.append(*part));
        let record = icon_button("record", "audio-input-microphone-symbolic", "");
        let cancel = icon_button("cancel", "user-trash-symbolic", "");
        let send = icon_button("send", "mail-send-symbolic", tr("Send"));
        send.add_css_class("suggested-action");
        let composer = gtk::Box::builder().spacing(6).margin_top(6).margin_bottom(6);
        let composer = composer.margin_start(12).margin_end(12).build();
        composer.append(&cancel);
        composer.append(&field);
        composer.append(&voice);
        composer.append(&once);
        composer.append(&record);
        composer.append(&send);
        let quoted = gtk::Label::builder().xalign(0.0).hexpand(true);
        let quoted = quoted.ellipsize(gtk::pango::EllipsizeMode::End).build();
        let unquote = icon_button("unquote", "window-close-symbolic", tr("Cancel reply"));
        unquote.add_css_class("flat");
        let quote = gtk::Box::builder().name("quote").spacing(6).margin_start(12).margin_end(12);
        let quote = quote.margin_top(6).css_classes(["quote"]).visible(false).build();
        quote.append(&quoted);
        quote.append(&unquote);
        let talk = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let pins = Pins::new();
        talk.append(&pins.bar);
        talk.append(&scroll);
        talk.append(&quote);
        let hints = gtk::Revealer::builder().name("hints");
        let hints = hints.transition_type(gtk::RevealerTransitionType::SlideUp).build();
        // Where nobody may write, nothing is offered either.
        composer.bind_property("sensitive", &hints, "sensitive").sync_create().build();
        talk.append(&hints);
        talk.append(&composer);
        let reader = gtk::Label::builder().name("reader").wrap(true).css_classes(["dim-label"]);
        let reader = reader.margin_top(12).margin_bottom(12).margin_start(12).margin_end(12);
        let reader = reader.justify(gtk::Justification::Center).visible(false).build();
        talk.append(&reader);
        let unblock = gtk::Button::builder().name("unblock").label(tr("Unblock")).visible(false);
        let unblock = unblock.halign(gtk::Align::Center).margin_bottom(12).build();
        unblock.set_action_name(Some("win.unblock"));
        talk.append(&unblock);

        let empty = adw::StatusPage::builder()
            .icon_name("user-available-symbolic")
            .title(tr("Choose a contact"))
            .build();
        let body = gtk::Stack::new();
        body.add_named(&empty, Some("empty"));
        body.add_named(&talk, Some("talk"));
        body.add_css_class("ground");
        let (ground, landing) = (gtk::Overlay::builder().child(&body).build(), landing());
        ground.add_overlay(&landing);
        ground.add_css_class("ground-of");
        let view = adw::ToolbarView::builder().content(&ground).build();
        view.add_top_bar(&header);
        let page = adw::NavigationPage::new(&view, tr("Messages"));
        let chat = Self {
            page,
            title,
            about,
            find,
            timer,
            controls,
            body,
            ground,
            landing,
            list,
            scroll,
            letters: RefCell::default(),
            rows: RefCell::default(),
            moving: RefCell::default(),
            points: RefCell::default(),
            stickers: RefCell::default(),
            uncovered: RefCell::default(),
            unfolded: RefCell::default(),
            menu: letter,
            follow: Cell::new(true),
            shown: Cell::new(STEP),
            newest: Cell::new(u64::MAX),
            seen: Cell::default(),
            looking: Cell::default(),
            moved: Cell::default(),
            jumps: Cell::default(),
            leaves: Cell::default(),
            aim: Cell::default(),
            veils: RefCell::default(),
            pins,
            composer,
            hints,
            sent: Cell::default(),
            wrote: Cell::default(),
            quote,
            quoted,
            unquote,
            reader,
            unblock,
            field,
            smiles,
            attach,
            held: RefCell::default(),
            asking: RefCell::default(),
            sound: RefCell::default(),
            photos: RefCell::default(),
            opening: Cell::default(),
            visit: Cell::default(),
            staying: RefCell::default(),
            edits: Cell::default(),
            lists: Cell::new(true),
            file,
            file_name,
            file_size,
            once,
            emphasis: Emphasis::of(&entry),
            entry,
            taking: Cell::new(Taking::No),
            voice,
            dot,
            listen,
            wave,
            recording,
            recorded,
            record,
            cancel,
            send,
        };
        chat.show_taking(Taking::No);
        chat
    }

    /// Ends when the chat is left.
    pub(crate) fn stay(&self) -> Weak<()> {
        Arc::downgrade(&self.staying.borrow())
    }

    /// Nothing that was uncovered here is remembered when somebody comes back.
    fn leave(&self) {
        self.staying.take();
        self.moving.take();
        self.stickers.take();
        self.points.take();
        self.uncovered.take();
        self.unfolded.take();
        self.pins.leave();
        self.renew_panel();
    }

    /// The photos that wait here are for nobody any more. One that is being read still must not hold up those of the next chat.
    pub(crate) fn drop_photos(&self) {
        self.photos.take();
        self.opening.set(false);
        self.visit.set(self.visit.get().wrapping_add(1));
    }

    /// The panel is filled anew when it is opened next: the sets in it have changed or belong to somebody else.
    pub(crate) fn renew_panel(&self) {
        self.smiles.popover().iter().for_each(|panel| panel.set_child(gtk::Widget::NONE));
        self.hints.set_reveal_child(false);
        self.hints.set_can_target(false);
        self.hints.set_child(gtk::Widget::NONE);
    }

    /// Something is held over the chat.
    pub(crate) fn hover(&self, on: bool) {
        self.landing.set_reveal_child(on);
        if on {
            self.body.add_css_class("aside");
        } else {
            self.body.remove_css_class("aside");
        }
    }

    pub(crate) fn show_held(&self, name: &str, size: &str) {
        self.file_name.set_label(name);
        self.file_name.set_tooltip_text(Some(name));
        self.file_size.set_label(size);
    }

    pub fn clear(&self) {
        self.letters.take();
        self.leave();
        self.menu.popdown();
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        wipe(&self.entry);
        // The contact's name must not stay on a locked screen either.
        self.title.set_title("");
        self.title.set_subtitle("");
        self.show_taking(Taking::No);
        self.show_quote("");
    }

    pub(crate) fn show_quote(&self, text: &str) {
        self.quoted.set_label(text);
        self.quote.set_visible(!text.is_empty());
    }

    pub(crate) fn show_taking(&self, now: Taking) {
        let before = self.taking.replace(now);
        let (icon, label) = if now == Taking::Live {
            ("media-playback-stop-symbolic", tr("Stop"))
        } else {
            ("audio-input-microphone-symbolic", tr("Record voice"))
        };
        self.record.set_icon_name(icon);
        self.record.set_tooltip_text(Some(label));
        self.record.update_property(&[gtk::accessible::Property::Label(label)]);
        let files = matches!(now, Taking::File { .. });
        let label = if files { tr("Remove the files") } else { tr("Discard the recording") };
        self.cancel.set_tooltip_text(Some(label));
        self.cancel.update_property(&[gtk::accessible::Property::Label(label)]);
        let on = now != Taking::No;
        // The pressed button goes away, and the keyboard would be left at the other end of the window.
        let here = before != now && self.composer.focus_child().is_some();
        self.cancel.set_visible(on);
        self.field.set_visible(!on);
        self.hints.set_visible(!on);
        self.voice.set_visible(on);
        self.dot.set_visible(now == Taking::Live);
        self.file.set_visible(files);
        let sounds = now != Taking::File { sounds: false };
        self.listen.set_visible(sounds && now != Taking::Live);
        self.wave.area.set_visible(sounds);
        self.recorded.set_visible(sounds);
        // A file goes as it is, and cannot vanish.
        self.once.set_visible(on && !files);
        if before == Taking::No {
            self.once.set_active(false);
        }
        self.show_buttons();
        match now {
            Taking::No if here => {
                self.entry.grab_focus_without_selecting();
            }
            Taking::Held if here => {
                self.listen.grab_focus();
            }
            // Enter sends what has just been pasted.
            Taking::File { .. } if before == Taking::No => {
                self.send.grab_focus();
            }
            _ => {}
        }
    }

    /// An empty field offers a recording and an attachment, a begun letter only to send it.
    fn show_buttons(&self) {
        let (now, empty) = (self.taking.get(), self.entry.text().trim().is_empty());
        self.attach.set_visible(empty);
        self.record.set_visible(now == Taking::Live || now == Taking::No && empty);
        self.send.set_visible(now != Taking::No || !empty);
    }

    /// There are no lists in a channel: nobody could answer them.
    fn offer(&self, lists: bool) {
        let menu = self.attach.popover().filter(|_| self.lists.replace(lists) != lists);
        menu.iter().for_each(|menu| offer(menu, &attachments(lists)));
    }

    pub(crate) fn may_write(&self) -> bool {
        self.composer.get_sensitive()
    }
}

fn attachments(lists: bool) -> Vec<Choice<'static>> {
    let mut all = vec![
        ("win.photo", "image-x-generic-symbolic", tr("Photo…")),
        ("win.sticker", "face-smile-big-symbolic", tr("Sticker from a picture…")),
        ("win.file", "text-x-generic-symbolic", tr("File as it is…")),
    ];
    if lists {
        all.push(("win.list", "view-continuous-symbolic", tr("List…")));
    }
    all
}

/// What a line in the middle of the chat says. `None`: it is a letter.
pub(crate) fn event(m: &Message, other: &str) -> Option<String> {
    let who = m.from.as_ref().map_or("", |(_, name)| name);
    Some(match &m.body {
        Body::Joined => format!("{}: {who}", tr("Joined the group")),
        Body::Left => format!("{}: {who}", tr("No longer in the group")),
        Body::Timer(seconds) => fading::event(m, *seconds, other),
        Body::Pinned { on, .. } => match (m.outgoing, on) {
            (true, true) => tr("You pinned a message").into(),
            (true, false) => tr("You unpinned a message").into(),
            (false, on) => {
                let words = if *on {
                    tr("{name} pinned a message")
                } else {
                    tr("{name} unpinned a message")
                };
                fill(words, &[("name", if m.from.is_some() { who } else { other })])
            }
        },
        Body::Called(name) => {
            fill(tr("{who} now goes by “{name}”"), &[("who", other), ("name", name)])
        }
        _ => return None,
    })
}

fn line(text: &str) -> gtk::Widget {
    let label = gtk::Label::builder().label(text).wrap(true);
    let label = label.wrap_mode(gtk::pango::WrapMode::WordChar);
    label.css_classes(["caption", "dim-label"]).build().upcast()
}

/// How far a letter has gone: a sign, and words only where something is wrong.
fn state(m: &Message) -> (Option<gtk::DrawingArea>, &'static str) {
    let sign = |path, spoken| (Some(signs::sign(path, spoken)), "");
    match m.status {
        MessageStatus::Waiting => sign(signs::WAITING, tr("waiting")),
        MessageStatus::Sent => sign(signs::SENT, tr("sent")),
        MessageStatus::Delivered => sign(signs::DELIVERED, tr("delivered")),
        MessageStatus::Failed if m.outgoing => {
            (Some(signs::sign(signs::FAILED, "")), tr("not delivered"))
        }
        MessageStatus::Failed => (None, tr("could not be downloaded")),
        MessageStatus::Cancelled => (None, tr("the sender took it back")),
        MessageStatus::Received => (None, ""),
    }
}

/// Whether a letter looks the same as before. How much of its file has gone, what is ticked in it and how many have seen it
/// is shown without drawing it anew.
fn alike(old: &Message, new: &Message) -> bool {
    let still = |m: &Message| {
        let m = m.clone();
        let echo = m.echo.map(|echo| Echoed { views: 0, ..echo });
        Message { progress: None, unplaced: 0, unacked: 0, ticks: Vec::new(), echo, ..m }
    };
    old == new || old.progress.is_some() == new.progress.is_some() && still(old) == still(new)
}

/// How many have seen a post.
fn views(count: u32) -> gtk::Box {
    let spoken = fill(tr("Views: {count}"), &[("count", &count.to_string())]);
    let row = gtk::Box::builder().spacing(3).css_classes(["dim-label"]).build();
    row.append(&signs::sign(signs::SEEN, &spoken));
    let number = gtk::Label::builder().label(brief(count)).css_classes(["caption", "numeric"]);
    let number = number.accessible_role(gtk::AccessibleRole::Presentation).build();
    row.append(&number);
    row
}

fn part((done, all): (usize, usize)) -> f64 {
    done as f64 / all.max(1) as f64
}

fn percent(progress: (usize, usize)) -> String {
    format!("{:.0} %", part(progress) * 100.0)
}

/// Signs that can be read on any picture.
fn over(photo: &gtk::Widget, signs: &gtk::Widget) -> gtk::Widget {
    signs.add_css_class("over");
    signs.set_halign(gtk::Align::Center);
    signs.set_valign(gtk::Align::Center);
    let both = gtk::Overlay::builder().child(photo).build();
    both.add_overlay(signs);
    both.upcast()
}

/// The whole photo and no taller than 320 points, even if the proportions in the message are absurd.
fn framed(photo: &gdk::Paintable) -> gtk::Widget {
    // Not more than there is of it: GTK 4.14 counts the room as if the photo were enlarged.
    let height = photo.intrinsic_height().clamp(40, 320);
    let picture = gtk::Picture::builder()
        .alternative_text(tr("Photo"))
        .content_fit(gtk::ContentFit::ScaleDown)
        .paintable(photo)
        .build();
    let width = f64::from(height) * photo.intrinsic_aspect_ratio();
    let clamp = |child: &gtk::Widget, side, size| {
        let clamp = adw::Clamp::builder().orientation(side).maximum_size(size);
        clamp.tightening_threshold(size).child(child).build().upcast::<gtk::Widget>()
    };
    let size = width.clamp(40.0, 700.0) as i32;
    let narrow = clamp(picture.upcast_ref(), gtk::Orientation::Horizontal, size);
    if width >= 40.0 {
        // The height follows from the width. Libadwaita 1.5 would not ask, and leave an empty place in a narrow window.
        return narrow;
    }
    clamp(&narrow, gtk::Orientation::Vertical, height)
}

/// Room for a photo is taken at once: otherwise the chat would jump under the hand.
fn empty_photo(width: u16, height: u16) -> gdk::Paintable {
    gdk::Paintable::new_empty(i32::from(width).max(1), i32::from(height).max(1))
}

/// A message in one line: for a quote, a search result and a notification.
pub(crate) fn gist(body: &Body) -> String {
    match body {
        Body::Text(text) => {
            let text = text.veiled();
            let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
            line.chars().take(200).collect()
        }
        Body::Media { kind: Kind::File, name, .. } => name.clone(),
        Body::Media { kind: Kind::Set { .. }, name, .. } => {
            fill(tr("Sticker set: {name}"), &[("name", name)])
        }
        Body::Media { kind, .. } => files::sort(*kind).into(),
        Body::Spot(_) => tr("Location").into(),
        Body::Sticker(sticker) => format!("{} {}", sticker.emoji, tr("Sticker")),
        Body::List(list) => {
            let name = Some(&list.title).filter(|title| !title.is_empty()).or(list.points.first());
            fill(tr("List: {name}"), &[("name", name.map_or("", |name| name))])
        }
        _ => String::new(),
    }
}

/// The name or the kind of an attachment, and its size.
fn about_file(body: &Body) -> gtk::Label {
    let size = if let Body::Media { size, .. } = body { u64::from(*size) } else { 0 };
    let text = format!("{}, {}", gist(body), files::weight(size));
    let label = gtk::Label::builder().label(text).wrap(true).xalign(0.0);
    label.wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(48).build()
}

/// The same photo in a mist: one sees that it is there, not what is on it.
pub(crate) fn fogged(photo: &gdk::Texture) -> gdk::Paintable {
    let (w, h) = (photo.width() as f32, photo.height() as f32);
    let whole = gtk::graphene::Rect::new(0.0, 0.0, w, h);
    let snapshot = gtk::Snapshot::new();
    snapshot.push_clip(&whole);
    snapshot.push_blur(f64::from(w.max(h)) / 12.0);
    snapshot.append_texture(photo, &whole);
    snapshot.pop();
    snapshot.pop();
    let size = gtk::graphene::Size::new(w, h);
    // The blur did not work out: we show an empty place, not the photo itself.
    let empty = || gdk::Paintable::new_empty(photo.width(), photo.height());
    snapshot.to_paintable(Some(&size)).unwrap_or_else(empty)
}

/// Sound into a file any player can open: 16 kHz, mono, 16 bits.
fn wav(samples: &[i16]) -> Vec<u8> {
    let size = u32::try_from(2 * samples.len()).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(44 + 2 * samples.len());
    out.extend(b"RIFF");
    out.extend(size.saturating_add(36).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1u16, 1].map(u16::to_le_bytes).concat());
    out.extend([16_000u32, 32_000].map(u32::to_le_bytes).concat());
    out.extend([2u16, 16].map(u16::to_le_bytes).concat());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}

pub(crate) fn clock(ms: u64) -> String {
    moment(ms, "%d.%m %H:%M")
}

pub(crate) fn moment(ms: u64, form: &str) -> String {
    let at = i64::try_from(ms / 1000).ok().and_then(|s| glib::DateTime::from_unix_local(s).ok());
    at.and_then(|t| t.format(form).ok()).map(Into::into).unwrap_or_default()
}

impl App {
    /// Opens a chat or the empty page.
    pub(crate) fn select(self: &Rc<Self>, id: Option<u32>) {
        self.open_chat(id, true);
    }

    /// `end`: show the newest letters. Coming from a search they are not on the screen yet.
    pub(crate) fn open_chat(self: &Rc<Self>, id: Option<u32>, end: bool) {
        // At once: keeping the draft may wait for the database, and an opening would get its turn meanwhile.
        self.unwanted();
        // Every contact has their own draft: otherwise text would go to the wrong one.
        let kept = self.keep_draft();
        let draft = match (self.client(), id) {
            (Some(client), Some(id)) => {
                // The words are still in the field, and nothing has taken their place yet.
                let next = kept.and_then(|()| client.draft(id));
                let Some(draft) = self.check(next) else { return self.show_contacts() };
                self.unsaved.borrow_mut().remove(&id).unwrap_or(draft.text)
            }
            _ => {
                self.check(kept.inspect_err(|_| self.put_by()));
                Styled::default()
            }
        };
        // Opened again, the same chat keeps what was recorded for it, and what it answers.
        if self.current.get() != id {
            self.discard_recording();
            // Of a chat that was being hidden nothing was said then.
            let cut_off = id.is_some_and(|id| self.cut_off.borrow_mut().remove(&id));
            if self.let_go() || cut_off {
                self.toast(tr("Not sent: you left the chat while the files were being checked"));
            }
            self.unquote();
            self.chat.drop_photos();
        }
        // What was being opened to be seen once belongs to the previous chat.
        self.close_once();
        self.current.set(id);
        if id.is_none() {
            // At once: the list may not be read this time, and the name of a hidden chat would stay.
            self.chat.title.set_title("");
            self.chat.title.set_subtitle("");
        }
        self.stop_sound();
        self.opened.take();
        self.pictures.take();
        self.trim_voices(|_| false);
        self.chat.leave();
        self.chat.emphasis.put(&self.chat.entry, &draft);
        self.chat.seen.set(0);
        self.chat.newest.set(u64::MAX);
        self.chat.shown.set(STEP);
        // A narrow window shows only one of the columns.
        self.split.set_show_content(id.is_some());
        self.chat.body.set_visible_child_name(if id.is_some() { "talk" } else { "empty" });
        let Some(client) = self.client() else { return };
        self.active.set(id);
        client.set_active(id);
        // The name first: quotes and events in the chat repeat it.
        if self.check(self.draw_contacts()).is_none() {
            // The name of the former chat must not stand over this one, and nothing may be written to nobody knows whom.
            self.chat.title.set_title("");
            self.chat.title.set_subtitle("");
            self.chat.composer.set_sensitive(false);
        }
        // The draft has come before it was known whether one may write here.
        self.offer_stickers();
        self.show_messages();
        // Here and not with the layout: GTK reports nothing when the letters are as tall as those before. It also ends
        // whatever scrolls still.
        if end {
            let place = self.chat.scroll.vadjustment();
            place.set_value(place.upper());
        }
        self.chat.follow.set(end);
        self.chat.leaves.set(None);
        // Also if the same chat was chosen once more.
        self.chat.aim.set(self.chat.aim.get().wrapping_add(1));
    }

    /// Unsent text is kept by the encrypted database, not by the window.
    pub(crate) fn keep_draft(&self) -> Result<(), ClientError> {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return Ok(()) };
        match client.set_draft(id, self.chat.emphasis.read(&self.chat.entry)) {
            // The contact has just been deleted: nobody needs the draft.
            Err(ClientError::NotFound) => Ok(()),
            other => other,
        }
    }

    /// The disk has refused the words, and the field is about to be emptied: they wait in memory.
    pub(crate) fn put_by(&self) {
        if let Some(id) = self.current.get() {
            let words = self.chat.emphasis.read(&self.chat.entry);
            self.unsaved.borrow_mut().insert(id, words);
        }
    }

    /// Another try with what the disk has refused.
    pub(crate) fn save_again(&self) -> Result<(), ClientError> {
        let Some(client) = self.resident() else { return Ok(()) };
        let mut wrong = Ok(());
        let mut refused = |done| match done {
            // The chat has been deleted: nobody needs it.
            Ok(()) | Err(ClientError::NotFound) => false,
            Err(e) => {
                wrong = Err(e);
                true
            }
        };
        let (mut words, mut lists) = (self.unsaved.borrow_mut(), self.unlisted.borrow_mut());
        words.retain(|id, words| refused(client.set_draft(*id, words.clone())));
        lists.retain(|id, list| refused(client.draft_list(*id, Some(list.clone()))));
        wrong
    }

    /// The chat is no more, and what was typed there must not come back with it.
    pub(crate) fn chat_gone(self: &Rc<Self>, id: u32) {
        self.unsaved.borrow_mut().remove(&id);
        self.unlisted.borrow_mut().remove(&id);
        if self.current.get() == Some(id) {
            self.current.set(None);
            self.select(None);
        }
    }

    pub(crate) fn show_title(
        &self,
        all: &[ContactView],
        groups: &[GroupView],
        channels: &[ChannelView],
    ) {
        let mine = |id: u32| Some(id) == self.current.get();
        let current = all.iter().find(|c| mine(c.id));
        let group = groups.iter().find(|g| mine(g.id));
        let channel = channels.iter().find(|c| mine(c.id));
        // Everything in a channel stays for its readers.
        self.chat.once.set_sensitive(channel.is_none());
        let any = current.is_some() || group.is_some() || channel.is_some();
        self.chat.about.set_visible(any);
        self.chat.find.set_visible(any);
        let blocked = current.is_some_and(|c| c.blocked);
        self.show_timer(channel.is_none() && !blocked);
        self.chat.offer(channel.is_none());
        let foreign = channel.filter(|c| !c.mine);
        self.chat.composer.set_visible(foreign.is_none() && !blocked);
        self.chat.reader.set_visible(foreign.is_some() || blocked);
        self.chat.unblock.set_visible(blocked);
        // `true`: files that were told to go do not go any more.
        let write = |may: bool| {
            if !may && self.chat.may_write() {
                self.chat.drop_photos();
                self.unquote();
            }
            self.chat.composer.set_sensitive(may);
            self.chat.pins.off.set_visible(may);
            if !may {
                // Its buttons do not work any more, and the microphone would go on.
                self.discard_recording();
            }
            !may && self.let_go()
        };
        if let Some(c) = channel {
            self.chat.title.set_title(channels::title(c));
            self.chat.title.set_subtitle(channels::standing(c));
            write(c.mine);
            return self.chat.reader.set_label(channels::silence(c));
        }
        if let Some(g) = group {
            self.chat.title.set_title(&g.name);
            let about = groups::trouble(g).map_or_else(|| groups::standing(g), Into::into);
            if write(g.standing == Standing::Member) {
                self.toast(&about);
            }
            return self.chat.title.set_subtitle(&about);
        }
        self.chat.title.set_title(current.map_or("", |c| &c.name));
        let why = tr("You have blocked this person");
        if write(current.is_some_and(|c| c.confirmed) && !blocked) {
            match self.current.get().filter(|_| !any) {
                // Hidden just now, perhaps: nothing may be said before it is opened again.
                Some(id) => _ = self.cut_off.borrow_mut().insert(id),
                None if blocked => self.toast(why),
                None => {}
            }
        }
        self.chat.reader.set_label(why);
        // All is well, so there is nothing to say.
        self.chat.title.set_subtitle(match current {
            Some(c) if !c.confirmed => tr("waiting for the reply"),
            Some(c) if !c.verified => tr("code not verified"),
            _ => "",
        });
    }

    /// The clock at the top is lit while messages disappear here.
    fn show_timer(&self, may: bool) {
        let (client, id) = (self.client(), self.current.get());
        let now = client.zip(id).filter(|_| may).and_then(|(client, id)| client.timer(id).ok());
        let timer = &self.chat.timer;
        timer.set_visible(now.is_some());
        let on = now.filter(|seconds| *seconds > 0);
        let class =
            |on| if on { timer.add_css_class("accent") } else { timer.remove_css_class("accent") };
        class(on.is_some());
        let title = tr("Disappearing messages");
        let words = on.map_or_else(|| title.into(), |s| format!("{title}: {}", fading::words(s)));
        timer.set_tooltip_text(Some(&words));
        timer.update_property(&[gtk::accessible::Property::Label(&words)]);
    }

    /// Draws every letter anew: something they do not know themselves has changed, a name or a picture.
    pub(crate) fn show_messages(self: &Rc<Self>) {
        self.chat.rows.take();
        self.renew_messages();
    }

    /// Draws the letters that have changed. All of them at every step of a letter on its way would make the window stumble.
    pub(crate) fn renew_messages(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        let (chat, shown) = (self.current.get(), self.chat.shown.get());
        let all = chat.and_then(|id| self.check(client.messages(id, shown))).unwrap_or_default();
        let before = self.chat.letters.take().into_iter().zip(self.chat.rows.take());
        let mut before: HashMap<_, _> = before.map(|both| (both.0.seq, both)).collect();
        let newest = all.iter().map(|m| m.seq).max().unwrap_or_default();
        let newest = self.chat.newest.replace(newest);
        let (mut touched, mut turned, mut seen) = (HashSet::new(), HashSet::new(), Vec::new());
        let mut kept = Vec::with_capacity(all.len());
        for m in &all {
            let old = before.remove(&m.seq);
            if old.as_ref().is_some_and(|(old, _)| old.reactions != m.reactions) {
                touched.insert(m.seq);
            }
            if old.as_ref().is_some_and(|(old, _)| old.translated() != m.translated()) {
                turned.insert(m.seq);
            }
            if let (Some((old, _)), Some(echo)) = (&old, m.echo)
                && old.echo != m.echo
            {
                seen.push((m.seq, echo.views));
            }
            kept.push(old.filter(|(old, _)| alike(old, m)).and_then(|(_, row)| row.upgrade()));
        }
        let stay: HashSet<gtk::Widget> = kept.iter().flatten().cloned().collect();
        let focused =
            self.focused().filter(|name| stay.iter().all(|row| row.widget_name() != *name));
        let selected = self.selected().filter(|_| focused.is_some());
        // GTK 4.14 leaves a removed widget only in the next frame, and would take the focus from the new one then.
        if focused.is_some() {
            gtk::prelude::GtkWindowExt::set_focus(&self.window, gtk::Widget::NONE);
        }
        // Removed first: letters of the previous chat must not outlive it.
        let list = &self.chat.list;
        let drawn: Vec<_> =
            std::iter::successors(list.first_child(), WidgetExt::next_sibling).collect();
        drawn.iter().filter(|row| !stay.contains(*row)).for_each(|row| list.remove(row));
        // The time of a letter is up: it is not heard any longer.
        if self.heard.get().is_some_and(|letter| !self.here(letter)) {
            self.stop_sound();
        }
        let Some(id) = chat else { return };
        let here = |blob: &u64| {
            let its = |m: &Message| matches!(m.body, Body::Media { blob: b, .. } if b == *blob);
            all.iter().any(its)
        };
        let heard = |blob: &u64| here(blob) || self.listed.borrow().contains(blob);
        // Whole pictures lie here, megabytes each.
        self.pictures.borrow_mut().retain(|blob, _| here(blob));
        self.trim_voices(heard);
        self.show_moving(&all);
        self.chat.stickers.borrow_mut().retain(|seq, _| all.iter().any(|m| m.seq == *seq));
        self.chat.points.borrow_mut().retain(|seq, _| all.iter().any(|m| m.seq == *seq));
        let showing = self.showing.borrow().as_ref().map(|(seq, _)| *seq);
        if showing.is_some_and(|seq| self.check(client.is_here(id, seq)) == Some(false)) {
            self.shut();
        }
        let channel = self.channel().is_some();
        let other = if channel { tr("Channel") } else { tr("Contact") };
        let mut last = None;
        if all.len() == shown {
            let label = tr("Show earlier messages");
            let earlier = gtk::Button::builder().name("earlier").label(label).css_classes(["flat"]);
            let earlier = earlier.halign(gtk::Align::Center).build();
            let app = self.clone();
            earlier.connect_clicked(move |_| {
                app.chat.shown.set(shown + STEP);
                app.chat.follow.set(false);
                app.renew_messages();
            });
            list.prepend(&earlier);
            last = Some(earlier.upcast());
        }
        // The newest photos take the places first: the chat opens at them.
        for m in all.iter().rev() {
            if let Body::Media {
                kind: Kind::Photo { .. }, blob, ready: true, once: false, ..
            } = m.body
            {
                self.photo(blob);
            }
        }
        self.tales.set(all.iter().any(|m| m.story.is_some()));
        let title = self.chat.title.title();
        let build = |m: &Message| {
            let row = event(m, &title).map(|text| match m.body {
                Body::Pinned { seq, .. } => self.pin_line(m, seq, &text),
                _ => line(&text),
            });
            let row = row.unwrap_or_else(|| self.bubble(m, other).upcast());
            if m.seq > newest {
                row.add_css_class("fresh");
            }
            if touched.contains(&m.seq) {
                row.add_css_class("touched");
            }
            if turned.contains(&m.seq) {
                row.add_css_class("turned");
            }
            row
        };
        let mut rows = Vec::with_capacity(all.len());
        for (m, row) in all.iter().zip(kept) {
            let row = row.unwrap_or_else(|| {
                let row: gtk::Widget = build(m);
                list.insert_child_after(&row, last.as_ref());
                row
            });
            // Two letters change places when the one that stood between them goes.
            if row.prev_sibling() != last {
                list.reorder_child_after(&row, last.as_ref());
            }
            rows.push(row.downgrade());
            last = Some(row);
        }
        self.chat.letters.replace(all);
        self.chat.rows.replace(rows);
        for (seq, count) in seen {
            let place = self.part_of(&format!("views-{seq}")).and_downcast::<adw::Bin>();
            let now = views(count);
            now.add_css_class("comes");
            place.iter().for_each(|place| place.set_child(Some(&now)));
        }
        self.show_ticks();
        self.show_pins();
        for page in ["ticked", "gallery", "media"] {
            let open = self.renew.borrow().get(page).cloned();
            open.iter().for_each(|draw| draw());
        }
        // Not in a letter that has been translated meanwhile: other words stand there.
        if let Some((name, words, from, to)) = selected
            && let Some(label) = self.letter_text(&name).filter(|label| label.text() == words)
        {
            focus_in_place(&label);
            label.select_region(from, to);
        } else if let Some(name) = focused {
            let mut letters =
                std::iter::successors(self.chat.list.first_child(), WidgetExt::next_sibling);
            letters.find(|letter| letter.widget_name() == name).iter().for_each(focus_in_place);
        }
        if let Some(to) = self.quoted.get()
            && self.check(client.is_here(id, to)) == Some(false)
        {
            self.unquote();
            self.toast(tr("The message you were answering is gone"));
        }
        self.saw();
    }

    /// The picture is ready or uncovered: its letter does not know.
    pub(crate) fn renew_photo(self: &Rc<Self>, blob: u64) {
        self.renew_letters(|m| matches!(m.body, Body::Media { blob: b, .. } if b == blob));
    }

    /// Draws these letters anew.
    pub(crate) fn renew_letters(self: &Rc<Self>, these: impl Fn(&Message) -> bool) {
        let drawn = self.chat.letters.take().into_iter().zip(self.chat.rows.take());
        let (letters, rows) = drawn.filter(|(m, _)| !these(m)).unzip();
        self.chat.letters.replace(letters);
        self.chat.rows.replace(rows);
        self.renew_messages();
    }

    /// The letter the keyboard is at: after a redraw it has to be there still.
    fn focused(&self) -> Option<glib::GString> {
        let focus = gtk::prelude::GtkWindowExt::focus(&self.window)?;
        Some(letter_of(&focus).filter(|l| l.is_ancestor(&self.chat.list))?.widget_name())
    }

    /// The part of a letter the person has selected to copy it: the list is about to be built anew.
    fn selected(&self) -> Option<(glib::GString, glib::GString, i32, i32)> {
        let label = gtk::prelude::GtkWindowExt::focus(&self.window).and_downcast::<gtk::Label>()?;
        let (from, to) = label.selection_bounds()?;
        label.is_ancestor(&self.chat.list).then(|| (label.widget_name(), label.text(), from, to))
    }

    pub(crate) fn letter_text(&self, name: &str) -> Option<gtk::Label> {
        self.part_of(name).and_downcast()
    }

    /// Something in the letters by its name.
    pub(crate) fn part_of(&self, name: &str) -> Option<gtk::Widget> {
        fn look(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
            let mut parts = std::iter::successors(root.first_child(), WidgetExt::next_sibling);
            parts.find_map(
                |part| {
                    if part.widget_name() == name { Some(part) } else { look(&part, name) }
                },
            )
        }
        look(self.chat.list.upcast_ref(), name)
    }

    /// Something has moved: soon what is on the screen will have been read.
    pub(crate) fn saw(self: &Rc<Self>) {
        // Counted anew at every change: the place of a message is known only after the layout, that is from the second
        // frame on.
        if self.chat.looking.replace(3) > 0 {
            return;
        }
        let (app, waited) = (Rc::downgrade(self), Cell::new(0));
        self.chat.list.add_tick_callback(move |_, _| {
            let Some(app) = app.upgrade() else { return glib::ControlFlow::Break };
            app.chat.looking.set(app.chat.looking.get() - 1);
            waited.set(waited.get() + 1);
            // While a file goes, the changes do not end.
            if app.chat.looking.get() > 0 && waited.get() < GLANCE {
                return glib::ControlFlow::Continue;
            }
            waited.set(0);
            app.look();
            app.play_stickers();
            app.chat.veils.borrow_mut().retain(|veil| veil.upgrade().map(|v| v.drift()).is_some());
            // Put off to the end of a long way, the look would miss everything that passes by.
            if app.chat.moved.take() && app.chat.looking.get() == 0 {
                app.chat.looking.set(GLANCE);
            }
            match app.chat.looking.get() {
                0 => glib::ControlFlow::Break,
                _ => glib::ControlFlow::Continue,
            }
        });
    }

    fn look(self: &Rc<Self>) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        // On the way to a letter others stand in the window that nobody has read.
        if self.chat.jumps.get() > 0 {
            return;
        }
        // Behind a dialog or a photo over the whole window nothing is seen.
        let covered = self.window.visible_dialog().is_some() || !self.chat.list.is_mapped();
        if !self.window.is_active() || !self.chat_open() || covered {
            return;
        }
        let now = self.on_screen();
        let newest = now.iter().copied().fold(self.chat.seen.get(), u64::max);
        self.chat.seen.set(newest);
        // Nothing there: a chat without letters, for instance an invitation to a group.
        let last = now.last().copied().unwrap_or(0);
        self.check(client.mark_read(id, last, newest, &now.into_iter().collect()));
    }

    /// The letters that the person can see now, at least in part.
    pub(crate) fn on_screen(&self) -> Vec<u64> {
        let visible = |row: &gtk::Widget| within(row, &self.chat.scroll);
        let number = |row: gtk::Widget| row.widget_name().strip_prefix("letter-")?.parse().ok();
        let rows = std::iter::successors(self.chat.list.first_child(), WidgetExt::next_sibling);
        rows.filter(visible).filter_map(number).collect()
    }

    /// Whoever looks at the end of the chat keeps seeing it however the list grows.
    fn watch(self: &Rc<Self>, a: &gtk::Adjustment) {
        match self.chat.leaves.get() {
            None => self.chat.follow.set(at_end(a)),
            // From now on whoever comes to the end has gone there themselves.
            Some(true) if !at_end(a) => self.chat.leaves.set(None),
            Some(_) => {}
        }
        if self.chat.looking.get() > 0 {
            self.chat.moved.set(true);
        } else {
            self.saw();
        }
    }

    /// How much of every file has gone. The letters stay as they are.
    fn show_moving(&self, all: &[Message]) {
        let mut moving = self.chat.moving.borrow_mut();
        moving.retain(|seq, _| all.iter().any(|m| m.seq == *seq && m.progress.is_some()));
        for m in all {
            if let (Some(now), Some(shown)) = (m.progress, moving.get(&m.seq)) {
                signs::flow(&shown.way, part(now));
                shown.percent.set_label(&percent(now));
            }
        }
    }

    /// The ring of a file on its way. The button in it calls ours back, and puts off or asks for one that comes.
    fn ring_of(self: &Rc<Self>, m: &Message) -> gtk::Box {
        let progress = m.progress.unwrap_or_default();
        let (icon, label, name) = match (m.outgoing, m.held) {
            (true, _) => ("window-close-symbolic", tr("Cancel sending"), "stop"),
            (_, true) => ("folder-download-symbolic", tr("Download"), "hold"),
            (_, false) => ("media-playback-pause-symbolic", tr("Later"), "hold"),
        };
        let button = icon_button(&format!("{name}-{}", m.seq), icon, label);
        button.add_css_class("circular");
        button.add_css_class("flat");
        let (app, seq, outgoing, held) = (self.clone(), m.seq, m.outgoing, m.held);
        button.connect_clicked(move |_| {
            let (Some(client), Some(id)) = (app.client(), app.current.get()) else { return };
            if outgoing {
                // Wiping a big file takes a while.
                app.background(
                    move || client.cancel_sending(id, seq),
                    |app, done| {
                        app.check(done);
                    },
                );
            } else {
                app.check(client.hold_file(id, seq, !held));
            }
        });
        // Drawn anew, it goes on from where it was.
        let before = self.chat.moving.borrow().get(&m.seq).map(|shown| shown.way.value());
        let (area, way) = signs::ring(before.unwrap_or_else(|| part(progress)));
        // Nothing turns while the file waits for the person.
        area.set_visible(!m.held || progress.0 > 0);
        let ring = gtk::Overlay::builder().child(&area).valign(gtk::Align::Center).build();
        ring.set_size_request(44, 44);
        button.set_halign(gtk::Align::Center);
        button.set_valign(gtk::Align::Center);
        ring.add_overlay(&button);
        let share = gtk::Label::builder().name(format!("percent-{}", m.seq));
        let share = share.label(percent(progress)).css_classes(["caption", "numeric"]).build();
        let row = gtk::Box::builder().spacing(8).build();
        row.append(&ring);
        row.append(&share);
        signs::flow(&way, part(progress));
        self.chat.moving.borrow_mut().insert(m.seq, Moving { way, percent: share });
        row
    }

    /// A file that is not here yet.
    fn coming(self: &Rc<Self>, m: &Message) -> gtk::Widget {
        if matches!(m.status, MessageStatus::Failed | MessageStatus::Cancelled) {
            let label = gtk::Label::builder().label(gist(&m.body)).wrap(true).xalign(0.0);
            let label = label.wrap_mode(gtk::pango::WrapMode::WordChar).max_width_chars(48);
            return label.build().upcast();
        }
        let ring = self.ring_of(m);
        if let Body::Media { kind: Kind::Photo { width, height }, once: false, .. } = m.body
            && !m.held
        {
            return over(&framed(&empty_photo(width, height)), ring.upcast_ref());
        }
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.append(&ring);
        let about = gtk::Box::builder().orientation(gtk::Orientation::Vertical);
        let about = about.valign(gtk::Align::Center).build();
        // What it is and how big: nobody can decide without that.
        about.append(&about_file(&m.body));
        let state =
            if m.held { tr("Waits for your decision") } else { tr("The attachment is loading") };
        let state = gtk::Label::builder().label(state).wrap(true).xalign(0.0);
        about.append(&state.css_classes(["caption", "dim-label"]).build());
        row.append(&about);
        row.upcast()
    }

    pub(crate) fn bubble(self: &Rc<Self>, m: &Message, other: &str) -> gtk::Overlay {
        let content: gtk::Widget = match &m.body {
            Body::Text(text) => self.words(m, text),
            Body::List(list) => self.points(m, list),
            Body::Media { ready: false, .. } => self.coming(m),
            Body::Media { once: true, kind, blob, .. } => self.sealed(m, *kind, *blob),
            Body::Media { kind: Kind::Photo { width, height }, blob, .. } => {
                match self.photo(*blob) {
                    Photo::Damaged => gtk::Label::new(Some(tr("Damaged photo"))).upcast(),
                    Photo::Loading => framed(&empty_photo(*width, *height)),
                    Photo::Far => {
                        let open = gtk::Button::builder().label(tr("Show the photo"));
                        let open = open.name(format!("far-{blob}")).build();
                        let (app, blob) = (self.clone(), *blob);
                        open.connect_clicked(move |_| {
                            app.load_photo(blob);
                            app.show_messages();
                        });
                        open.upcast()
                    }
                    Photo::Ready(texture)
                        if self.settings.borrow().blur && !self.opened.borrow().contains(blob) =>
                    {
                        let label = tr("Blurred photo, click to reveal");
                        let open = gtk::Button::builder().name(format!("open-{blob}"));
                        let open = open.child(&framed(&fogged(&texture)));
                        let open = open.css_classes(["flat", "picture"]);
                        let open = open.tooltip_text(label).build();
                        open.update_property(&[gtk::accessible::Property::Label(label)]);
                        let (app, blob) = (self.clone(), *blob);
                        open.connect_clicked(move |_| {
                            app.opened.borrow_mut().insert(blob);
                            app.renew_photo(blob);
                        });
                        open.upcast()
                    }
                    Photo::Ready(texture) => {
                        let label = tr("Open the photo");
                        let open = gtk::Button::builder().name(format!("photo-{blob}"));
                        let open = open.child(&framed(texture.upcast_ref()));
                        let open = open.css_classes(["flat", "picture"]).build();
                        open.update_property(&[gtk::accessible::Property::Label(label)]);
                        open.set_cursor_from_name(Some("zoom-in"));
                        let (app, m, blob) = (self.clone(), m.clone(), *blob);
                        open.connect_clicked(move |_| app.view_photo(&m, blob, &texture));
                        open.upcast()
                    }
                }
            }
            Body::Media { kind: Kind::Voice { ms }, blob, .. } => {
                self.voice(m.seq, *blob, *ms, m.outgoing && m.progress.is_some())
            }
            Body::Sticker(_) | Body::Media { kind: Kind::Sticker { .. }, .. } => self.sticker(m),
            Body::Media { kind: Kind::Set { count }, name, ready: true, .. } => {
                self.pack_letter(m, name, *count)
            }
            Body::Media { .. } => about_file(&m.body).upcast(),
            Body::Spot(spot) => self.pin(m.seq, *spot),
            // Not a message: `event` tells about the members of the group.
            Body::Joined | Body::Left | Body::Timer(_) | Body::Called(_) | Body::Pinned { .. } => {
                return gtk::Overlay::default();
            }
        };
        let sticker = matches!(
            m.body,
            Body::Sticker(_) | Body::Media { kind: Kind::Sticker { .. }, ready: true, .. }
        );
        // Ours on its way: the ring lies on the photo itself, and stands before anything else.
        let ready = matches!(m.body, Body::Media { ready: true, .. });
        let content = if m.outgoing && ready && m.progress.is_some() {
            let ring = self.ring_of(m);
            if sticker
                || matches!(m.body, Body::Media { kind: Kind::Photo { .. }, once: false, .. })
            {
                over(&content, ring.upcast_ref())
            } else {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                row.append(&ring);
                row.append(&content);
                row.upcast()
            }
        } else {
            content
        };
        let (sign, words) = state(m);
        let mut about = [clock(m.time_ms).as_str(), words].join(" ");
        if m.missed > 0 {
            about += ", ";
            let missed = tr("did not get it: {count}");
            about += &fill(missed, &[("count", &m.missed.to_string())]);
        }
        if let Some(fading) = m.fading {
            let until = fading::words(fading.seconds);
            let until = fill(tr("disappears: {time}"), &[("time", &until)]);
            about = format!("{} · {until}", about.trim_end());
        }
        let foot = gtk::Box::builder().spacing(6).halign(gtk::Align::End).build();
        if m.may_react() {
            let name = format!("react-{}", m.seq);
            let react = icon_button(&name, "face-smile-symbolic", tr("Reaction"));
            for class in ["flat", "tight", "react"] {
                react.add_css_class(class);
            }
            let (app, m) = (self.clone(), m.clone());
            react.connect_clicked(move |_| app.ask_reaction(&m));
            foot.append(&react);
        }
        if let Some(echo) = m.echo {
            let place = adw::Bin::builder().name(format!("views-{}", m.seq));
            foot.append(&place.child(&views(echo.views)).build());
        }
        // In a narrow window the words go to the next line.
        let label = gtk::Label::builder().label(about.trim_end()).wrap(true).xalign(1.0);
        let label = label.natural_wrap_mode(gtk::NaturalWrapMode::None);
        foot.append(&label.css_classes(["caption", "dim-label"]).build());
        if m.translated().is_some() {
            foot.append(&signs::sign(crate::tongues::SIGN, tr("Translated")));
        }
        sign.iter().for_each(|sign| foot.append(sign));
        let side = if m.outgoing { gtk::Align::End } else { gtk::Align::Start };
        let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
        // As wide as the window lets it be, but it is always seen whose side it is on. A voice is never that
        // wide, and with this it would not fit into a narrow window.
        let voice = matches!(m.body, Body::Media { kind: Kind::Voice { .. }, .. });
        let aside = if voice { 0 } else { 64 };
        let (left, right) = if m.outgoing { (aside, 0) } else { (0, aside) };
        let bubble = gtk::Overlay::builder()
            .child(&column)
            .halign(side)
            .margin_start(left)
            .margin_end(right)
            .name(format!("letter-{}", m.seq))
            // The menu key works on what has the focus.
            .focusable(true)
            .css_classes(["bubble", if m.outgoing { "mine" } else { "theirs" }])
            .accessible_role(gtk::AccessibleRole::Group)
            .build();
        // It has an outline of its own.
        if sticker {
            bubble.add_css_class("bare");
        }
        // Side and color show the author to the eye; a screen reader needs the word.
        let name = m.from.as_ref().map(|(_, name)| name.as_str());
        let author = if m.outgoing { tr("You") } else { name.unwrap_or(other) };
        bubble.update_property(&[gtk::accessible::Property::Label(author)]);
        if let Some(name) = name.filter(|_| !m.outgoing) {
            let label =
                gtk::Label::builder().label(name).xalign(0.0).css_classes(["caption-heading"]);
            column.append(&label.ellipsize(gtk::pango::EllipsizeMode::End).build());
        }
        if m.reply.is_some() {
            column.append(&self.quote(m));
        }
        if let Some(story) = self.about_story(m) {
            column.append(&story);
        }
        column.append(&content);
        column.append(&foot);
        if !m.reactions.is_empty() {
            let (row, width) = self.reactions(m);
            bubble.add_overlay(&row);
            // Even a short letter is as wide as what lies on it.
            column.set_width_request(width);
            // They hang over the edge, and the next letter must not cover them.
            bubble.set_margin_bottom(16);
        }
        bubble
    }

    /// What this message answers; a tap shows the original.
    fn quote(self: &Rc<Self>, m: &Message) -> gtk::Widget {
        let Some(q) = &m.quote else {
            let gone = tr("The original message is gone");
            let label = gtk::Label::builder().label(gone).xalign(0.0);
            return label.css_classes(["quote", "dim-label"]).build().upcast();
        };
        let title = self.chat.title.title();
        let name = q.from.as_ref().map_or(title.as_str(), |(_, name)| name);
        let who = if q.outgoing { tr("You") } else { name };
        let text = gtk::Label::builder().label(format!("{who}: {}", gist(&q.body))).xalign(0.0);
        let text = text.ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(48).build();
        let button = gtk::Button::builder().name(format!("quoted-{}", m.seq)).child(&text);
        let button = button.css_classes(["flat", "quote"]).build();
        let (app, seq) = (self.clone(), q.seq);
        button.connect_clicked(move |_| app.jump(seq));
        button.upcast()
    }

    pub(crate) fn unquote(&self) {
        self.quoted.set(None);
        self.chat.show_quote("");
    }

    /// Shows a message, even one far in the past.
    pub(crate) fn jump(self: &Rc<Self>, seq: u64) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        let Some(depth) = self.check(client.depth(id, seq)) else { return };
        let place = self.chat.scroll.vadjustment();
        let (end, from) = (at_end(&place), place.value());
        self.chat.follow.set(false);
        self.chat.leaves.set(Some(false));
        // shortcut: everything from there to the end is built, thousands of letters take seconds; a list that builds only
        // what is on the screen, once somebody has such chats.
        self.chat.shown.set(self.chat.shown.get().max(depth + 20));
        // What was looked for may stand at the end of a long one.
        self.chat.unfolded.borrow_mut().insert(seq);
        self.renew_letters(|m| m.seq == seq);
        self.chat.jumps.set(self.chat.jumps.get() + 1);
        let (app, frames, place) = (Rc::downgrade(self), Cell::new(0), Cell::new(f64::NAN));
        let aim = self.chat.aim.get().wrapping_add(1);
        self.chat.aim.set(aim);
        // The place of a message is known only after the layout, that is from the second frame on.
        self.chat.list.add_tick_callback(move |list, _| {
            let frame = frames.replace(frames.get() + 1);
            let Some(app) = app.upgrade() else { return glib::ControlFlow::Break };
            // Without its page the list has no frames: the same chat may have been opened anew by now.
            if app.chat.aim.get() != aim {
                app.chat.jumps.set(app.chat.jumps.get() - 1);
                return glib::ControlFlow::Break;
            }
            if frame < 2 {
                return glib::ControlFlow::Continue;
            }
            if frame > 2 {
                // The way there is over when the list stands still. A person may also turn it all the time.
                let now = app.chat.scroll.vadjustment().value();
                let moves = place.replace(now) != now;
                if frame < 6 || moves && frame < 60 {
                    return glib::ControlFlow::Continue;
                }
                app.chat.jumps.set(app.chat.jumps.get() - 1);
                app.chat.leaves.set(None);
                // Without a way to go nobody has said that this is the end of the chat.
                app.watch(&app.chat.scroll.vadjustment());
                return glib::ControlFlow::Break;
            }
            let name = format!("letter-{seq}");
            let all = std::iter::successors(list.first_child(), WidgetExt::next_sibling);
            let found = all.into_iter().find(|w| w.widget_name() == name);
            if let Some(letter) = found {
                let (scroll, place) = (&app.chat.scroll, app.chat.scroll.vadjustment());
                // How much lower the end stands by now, if something has come meanwhile.
                let left = place.upper() - place.page_size() - place.value();
                let top =
                    letter.compute_bounds(scroll).map_or(f64::NEG_INFINITY, |b| f64::from(b.y()));
                if end && top >= left {
                    // It is seen from the end too: whoever was there stays there, or where they have turned the list since.
                    app.chat.leaves.set(None);
                    if place.value() >= from {
                        app.chat.follow.set(true);
                        place.set_value(place.upper());
                    }
                } else if let Some(view) = scroll.child().and_downcast::<gtk::Viewport>() {
                    view.scroll_to(&letter, None);
                    app.chat.leaves.set(at_end(&place).then_some(true));
                }
                letter.add_css_class("aimed");
                glib::timeout_add_local_once(Duration::from_secs(2), move || {
                    letter.remove_css_class("aimed");
                });
            }
            glib::ControlFlow::Continue
        });
    }

    /// Puts an attachment as an ordinary file where the person pointed.
    pub(crate) fn save_file(self: &Rc<Self>, to: &gio::File, blob: u64, kind: Kind) {
        let (Some(client), Some(path)) = (self.client(), to.path()) else { return };
        let work = move || {
            if !matches!(kind, Kind::Voice { .. }) {
                return client.save_file(blob, &path);
            }
            let voice = decode_voice(&client.media(blob)?.ok_or(ClientError::NotFound)?)?;
            client.save_made(&wav(&voice), &path)
        };
        self.saves(work, tr("Saved. This file is no longer encrypted"));
    }

    /// The ready photo or its state; the first request starts decoding.
    fn photo(self: &Rc<Self>, blob: u64) -> Photo {
        if let Some(photo) = self.pictures.borrow().get(&blob) {
            return photo.clone();
        }
        if self.pictures.borrow().len() >= PHOTOS {
            return Photo::Far;
        }
        self.load_photo(blob)
    }

    fn load_photo(self: &Rc<Self>, blob: u64) -> Photo {
        let (client, stay) = (self.weak(), self.chat.stay());
        let mut pictures = self.pictures.borrow_mut();
        // Asked for by hand when all the places are taken: the one furthest from it gives way.
        if pictures.len() >= PHOTOS {
            let far = pictures
                .iter()
                .max_by_key(|(o, p)| (!matches!(p, Photo::Loading), o.abs_diff(blob)))
                .map(|(other, _)| *other);
            far.and_then(|far| pictures.remove(&far));
        }
        pictures.insert(blob, Photo::Loading);
        drop(pictures);
        let here = stay.clone();
        let work = move || {
            // For a chat that has been left nothing is read any more.
            here.upgrade()?;
            let p = preview_photo(&client.upgrade()?.media(blob).ok()??, PREVIEW).ok()?;
            let (w, h) = (i32::try_from(p.width).ok()?, i32::try_from(p.height).ok()?);
            let bytes = glib::Bytes::from_owned(p.rgba);
            let format = gdk::MemoryFormat::R8g8b8a8;
            Some(gdk::MemoryTexture::new(w, h, format, &bytes, p.width as usize * 4).upcast())
        };
        self.background(work, move |app, texture| {
            if stay.upgrade().is_none() {
                return;
            }
            let ready = texture.map_or(Photo::Damaged, Photo::Ready);
            let place = app.pictures.borrow_mut().get_mut(&blob).map(|place| *place = ready);
            // Nobody waits for it once the chat is left.
            if place.is_some() {
                app.renew_photo(blob);
            }
        });
        Photo::Loading
    }

    /// Whether the chat is on the screen: a narrow window has room either for it or for the list.
    pub(crate) fn chat_open(&self) -> bool {
        !self.split.is_collapsed() || self.split.shows_content()
    }

    /// Whether this very chat is on the screen still: what comes late is not for the one that has taken its place.
    pub(crate) fn looks_at(&self, id: u32) -> bool {
        self.current.get() == Some(id) && self.chat_open()
    }

    /// Whether nothing lies over it: keys meant for that must not press the buttons of what opens by itself.
    pub(crate) fn bare(&self) -> bool {
        let main = self.pages.visible_child_name().is_some_and(|name| name == "main");
        // The keys go to a menu or to the panel with the emoji, or to the window where a file is being chosen.
        let inside = gtk::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| w.ancestor(gtk::Popover::static_type()).is_some());
        main && self.top_dialog().is_none() && !inside && self.choosing.get().is_none()
    }

    /// What has the keyboard on the page, unless it is the field or something by it.
    pub(crate) fn elsewhere(&self) -> Option<gtk::Widget> {
        let focus = gtk::prelude::GtkWindowExt::focus(&self.window)?;
        let there = focus.is_ancestor(&self.split) && !focus.is_ancestor(&self.chat.composer);
        there.then_some(focus)
    }

    /// In a narrow window the chat leaves the screen by Back, and no other one is opened.
    fn turned(self: &Rc<Self>) {
        if self.current.get().is_none() || !self.chat_open() {
            self.discard_recording();
            self.close_once();
            self.chat.drop_photos();
            self.cover_letters();
        }
        self.attend();
        self.saw();
    }

    /// What was uncovered is covered again: made wider, the window shows the chat to whoever is there then.
    fn cover_letters(self: &Rc<Self>) {
        let (photos, words) = (self.opened.take(), self.chat.uncovered.take());
        let bared: HashSet<u64> = {
            let mut all = self.chat.stickers.borrow_mut();
            let bared = all.iter().filter(|(_, stage)| stage.is_bared()).map(|(seq, _)| *seq);
            let bared = bared.collect();
            all.retain(|seq, _| !HashSet::contains(&bared, seq));
            bared
        };
        if photos.is_empty() && words.is_empty() && bared.is_empty() {
            return;
        }
        self.renew_letters(|m| {
            let photo = matches!(m.body, Body::Media { blob, .. } if photos.contains(&blob));
            photo || words.contains(&m.seq) || bared.contains(&m.seq)
        });
    }

    /// Tells the core which chat is on the screen: it looks for its people first, and into a channel far more often.
    pub(crate) fn attend(&self) {
        let seen = self.window.is_visible() && !self.window.is_suspended() && self.chat_open();
        let now = self.current.get().filter(|_| seen);
        // A change of the width alone is not a new visit: it must not renew what comes by itself.
        if self.active.replace(now) != now
            && let Some(client) = self.client()
        {
            client.set_active(now);
        }
    }

    pub(crate) fn connect_chat(self: &Rc<Self>) {
        let act = self.act(|app| app.turned());
        self.split.connect_show_content_notify(move |_| act());
        let act = self.act(|app| app.turned());
        self.split.connect_collapsed_notify(move |_| act());
        self.connect_voice();
        let act = self.act(App::send);
        self.chat.entry.connect_activate(move |_| act());
        let act = self.act(|app| {
            app.chat.edits.set(app.chat.edits.get().wrapping_add(1));
            app.chat.show_buttons();
            app.offer_stickers();
        });
        self.chat.entry.connect_changed(move |_| act());
        // Whoever has gone to another place of the page does not mean what comes to the field by then.
        let act = self.act(|app| {
            if app.elsewhere().is_some() {
                app.chat.edits.set(app.chat.edits.get().wrapping_add(1));
            }
        });
        self.window.connect_focus_widget_notify(move |_| act());
        type Action = fn(&Rc<App>);
        let buttons: [(&gtk::Button, Action); 4] = [
            (&self.chat.send, App::send),
            (&self.chat.record, App::toggle_recording),
            (&self.chat.cancel, |app| {
                app.discard_recording();
                app.let_go();
            }),
            (&self.chat.unquote, |app| app.unquote()),
        ];
        for (button, run) in buttons {
            let act = self.act(run);
            button.connect_clicked(move |_| act());
        }
        self.connect_carrying();
        self.connect_smiles();
        let scroll = self.chat.scroll.vadjustment();
        let app = Rc::downgrade(self);
        scroll.connect_value_changed(move |a| {
            if let Some(app) = app.upgrade() {
                app.watch(a);
            }
        });
        let app = Rc::downgrade(self);
        scroll.connect_changed(move |a| match app.upgrade() {
            Some(app) if app.chat.follow.get() => {
                a.set_value(a.upper());
                // This comes in the middle of a layout, where GTK forgets to move what has been laid out already.
                let list = app.chat.list.clone();
                glib::idle_add_local_once(move || list.queue_resize());
            }
            // Everything fits without scrolling.
            Some(app) => app.watch(a),
            None => {}
        });
    }

    fn send(self: &Rc<Self>) {
        // What opens by itself from now on must not take the next press.
        self.chat.edits.set(self.chat.edits.get().wrapping_add(1));
        // The second press of a double one is not for what has come meanwhile.
        if just(&self.chat.sent) {
            return;
        }
        if self.recorder.borrow().is_some() {
            // Nor must the words under it, or a file that comes to its place.
            self.chat.sent.set(Some(Instant::now()));
            return self.send_recording();
        }
        if !self.chat.held.borrow().is_empty() {
            if !just(&self.chat.wrote) {
                self.send_held();
            }
            return;
        }
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        let text = self.chat.emphasis.read(&self.chat.entry);
        if text.trim().is_empty() {
            return;
        }
        self.hush();
        // First the draft: the core forgets the one it sends, so a crash cannot leave the words in both places.
        let kept = self.keep_draft();
        let sent = kept.and_then(|()| client.answer_text(id, self.quoted.get(), text));
        // Refused or not: the second press was meant for the words.
        self.chat.wrote.set(Some(Instant::now()));
        if self.check(sent).is_some() {
            self.chat.entry.set_text("");
            // The button that was pressed is gone.
            self.chat.entry.grab_focus();
            self.unquote();
            // Usually nothing is left to do: the core forgets a draft it has sent.
            self.check(self.keep_draft());
        }
    }

    /// The attachment is gone. While it was prepared, the person may have begun to answer another message.
    pub(crate) fn answered(
        self: &Rc<Self>,
        result: Result<(), ClientError>,
        id: u32,
        to: Option<u64>,
    ) {
        if self.check(result).is_some() && (self.current.get(), self.quoted.get()) == (Some(id), to)
        {
            self.unquote();
        }
    }
}

/// Whether the chat stands at its newest letters, or nearly.
fn at_end(place: &gtk::Adjustment) -> bool {
    place.value() + place.page_size() >= place.upper() - 40.0
}

/// Whether something of it can be seen in the frame it is scrolled in.
pub(crate) fn within(what: &impl IsA<gtk::Widget>, frame: &impl IsA<gtk::Widget>) -> bool {
    let height = frame.height() as f32;
    let place = what.compute_bounds(frame);
    place.is_some_and(|p| p.height() > 0.0 && p.y() < height && p.y() + p.height() > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_voice_is_a_real_wav_file() {
        let file = wav(&[1, -2, 300]);
        assert_eq!((&file[..4], &file[8..16], file.len()), (&b"RIFF"[..], &b"WAVEfmt "[..], 50));
        let number = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        assert_eq!((number(4), number(24), number(28), number(40)), (42, 16_000, 32_000, 6));
        assert_eq!(file[44..], [1, 0, 254, 255, 44, 1]);
    }
}
