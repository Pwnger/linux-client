//! The right column: the chat and its letters.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use msgr_core::channels::ChannelView;
use msgr_core::client::{ClientError, ContactView};
use msgr_core::groups::GroupView;
use msgr_core::media::{decode_voice, preview_photo};
use msgr_core::model::{Body, Kind, Message, MessageStatus, Standing};
use msgr_core::styled::Styled;

use crate::emphasis::Emphasis;
use crate::letter::letter_of;
use crate::menu::{choices, choices_button};
use crate::tr::{fill, tr};
use crate::wave::Wave;
use crate::{App, channels, fading, files, focus_in_place, groups, icon_button, signs};

/// So many messages are shown at once, and "Show earlier" adds as many.
const STEP: usize = 200;
/// So many pictures at once, each up to 4 MB: the way to an old letter may lead past hundreds of them.
const PHOTOS: usize = 100;
/// Twice the side they are shown with, for sharp screens.
const PREVIEW: u32 = 1024;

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
    pub list: gtk::Box,
    pub scroll: gtk::ScrolledWindow,
    /// The letters in the list, for the menu of a letter.
    pub(crate) letters: RefCell<Vec<Message>>,
    /// The same letters as they are drawn. Their buttons know the window, so it must not hold them itself.
    rows: RefCell<Vec<glib::WeakRef<gtk::Widget>>>,
    moving: RefCell<HashMap<u64, Moving>>,
    pub(crate) menu: gtk::Popover,
    follow: Cell<bool>,
    pub shown: Cell<usize>,
    /// The last letter that is drawn: what comes after it comes before the eyes.
    newest: Cell<u64>,
    /// The last to come of the letters that have been on the screen since the chat was opened.
    seen: Cell<u64>,
    /// In so many frames we look what is on the screen.
    looking: Cell<u8>,
    composer: gtk::Box,
    /// The message being answered, above the input field.
    quote: gtk::Box,
    quoted: gtk::Label,
    unquote: gtk::Button,
    /// Instead of the input line in someone else's channel.
    reader: gtk::Label,
    /// A photo or any file.
    attach: gtk::MenuButton,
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
    record: gtk::Button,
    cancel: gtk::Button,
    send: gtk::Button,
}

impl Chat {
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
        let files = [
            ("win.photo", "image-x-generic-symbolic", tr("Photo…")),
            ("win.file", "text-x-generic-symbolic", tr("File as it is…")),
        ];
        let attach = choices_button("list-add-symbolic", tr("Attach"), &files);
        attach.set_direction(gtk::ArrowType::Up);
        attach.set_widget_name("attach");
        let once = gtk::ToggleButton::builder().name("once").label("1").css_classes(["circular"]);
        let label = tr("Can be heard once");
        let once = once.tooltip_text(label).build();
        once.update_property(&[gtk::accessible::Property::Label(label)]);
        let label = tr("Message");
        let entry = gtk::Entry::builder().name("entry").hexpand(true).placeholder_text(label);
        let entry = entry.build();
        entry.update_property(&[gtk::accessible::Property::Label(label)]);
        let voice = gtk::Box::builder().name("recorded").spacing(10).hexpand(true).build();
        let dot = gtk::Box::builder().css_classes(["on-air"]).valign(gtk::Align::Center).build();
        let listen = icon_button("listen", "media-playback-start-symbolic", tr("Play"));
        let wave = Wave::new(tr("Recording"));
        wave.area.set_widget_name("wave-own");
        wave.area.set_hexpand(true);
        // In a narrow window the buttons beside it need the room.
        wave.area.set_content_width(60);
        let keys = tr(
            "Arrows move through it, with Shift they cut the beginning, with Ctrl or Alt the end",
        );
        wave.area.update_property(&[gtk::accessible::Property::Description(keys)]);
        let recording = gtk::Label::builder().name("recording").css_classes(["numeric"]);
        let recording = recording.width_chars(5).build();
        let parts: [&gtk::Widget; 4] =
            [dot.upcast_ref(), listen.upcast_ref(), wave.area.upcast_ref(), recording.upcast_ref()];
        parts.iter().for_each(|part| voice.append(*part));
        let record = icon_button("record", "audio-input-microphone-symbolic", "");
        let label = tr("Discard the recording");
        let cancel = icon_button("cancel", "user-trash-symbolic", label);
        let send = icon_button("send", "mail-send-symbolic", tr("Send"));
        send.add_css_class("suggested-action");
        let composer = gtk::Box::builder().spacing(6).margin_top(6).margin_bottom(6);
        let composer = composer.margin_start(12).margin_end(12).build();
        composer.append(&attach);
        composer.append(&cancel);
        composer.append(&entry);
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
        talk.append(&scroll);
        talk.append(&quote);
        talk.append(&composer);
        let reader = gtk::Label::builder().name("reader").wrap(true).css_classes(["dim-label"]);
        let reader = reader.margin_top(12).margin_bottom(12).margin_start(12).margin_end(12);
        let reader = reader.justify(gtk::Justification::Center).visible(false).build();
        talk.append(&reader);

        let empty = adw::StatusPage::builder()
            .icon_name("user-available-symbolic")
            .title(tr("Choose a contact"))
            .build();
        let body = gtk::Stack::new();
        body.add_named(&empty, Some("empty"));
        body.add_named(&talk, Some("talk"));
        let view = adw::ToolbarView::builder().content(&body).build();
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
            list,
            scroll,
            letters: RefCell::default(),
            rows: RefCell::default(),
            moving: RefCell::default(),
            menu: letter,
            follow: Cell::new(true),
            shown: Cell::new(STEP),
            newest: Cell::new(u64::MAX),
            seen: Cell::default(),
            looking: Cell::default(),
            composer,
            quote,
            quoted,
            unquote,
            reader,
            attach,
            once,
            emphasis: Emphasis::of(&entry),
            entry,
            taking: Cell::new(Taking::No),
            voice,
            dot,
            listen,
            wave,
            recording,
            record,
            cancel,
            send,
        };
        chat.show_taking(Taking::No);
        chat
    }

    pub fn clear(&self) {
        self.letters.take();
        self.moving.take();
        self.menu.popdown();
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        self.entry.set_text("");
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
        let on = now != Taking::No;
        // The pressed button goes away, and the keyboard would be left at the other end of the window.
        let here = before != now && self.composer.focus_child().is_some();
        self.cancel.set_visible(on);
        self.entry.set_visible(!on);
        self.voice.set_visible(on);
        self.dot.set_visible(now == Taking::Live);
        self.listen.set_visible(now == Taking::Held);
        self.once.set_visible(on);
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
            _ => {}
        }
    }

    /// An empty field offers a recording and an attachment, a begun letter only to send it.
    fn show_buttons(&self) {
        let (now, empty) = (self.taking.get(), self.entry.text().trim().is_empty());
        self.attach.set_visible(now == Taking::No && empty);
        self.record.set_visible(now == Taking::Live || now == Taking::No && empty);
        self.send.set_visible(now != Taking::No || !empty);
    }

    pub(crate) fn may_write(&self) -> bool {
        self.composer.get_sensitive()
    }
}

/// What a line in the middle of the chat says. `None`: it is a letter.
pub(crate) fn event(m: &Message, other: &str) -> Option<String> {
    let who = m.from.as_ref().map_or("", |(_, name)| name);
    Some(match &m.body {
        Body::Joined => format!("{}: {who}", tr("Joined the group")),
        Body::Left => format!("{}: {who}", tr("No longer in the group")),
        Body::Timer(seconds) => fading::event(m, *seconds, other),
        Body::Called(name) => {
            fill(tr("{who} now goes by “{name}”"), &[("who", other), ("name", name)])
        }
        _ => return None,
    })
}

fn line(text: &str) -> gtk::Widget {
    let label = gtk::Label::builder().label(text).wrap(true);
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

/// Whether a letter looks the same as before. How much of its file has gone is shown without drawing it anew.
fn alike(old: &Message, new: &Message) -> bool {
    let still = |m: &Message| Message { progress: None, unplaced: 0, unacked: 0, ..m.clone() };
    old == new || old.progress.is_some() == new.progress.is_some() && still(old) == still(new)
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
            let text = text.plain();
            let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
            line.chars().take(200).collect()
        }
        Body::Media { kind: Kind::File, name, .. } => name.clone(),
        Body::Media { kind, .. } => files::sort(*kind).into(),
        Body::Spot(_) => tr("Location").into(),
        _ => String::new(),
    }
}

/// The name or the kind of an attachment, and its size.
fn about_file(body: &Body) -> gtk::Label {
    let size = if let Body::Media { size, .. } = body { u64::from(*size) } else { 0 };
    let text = format!("{}, {}", gist(body), files::megabytes(size));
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
    let at = i64::try_from(ms / 1000).ok().and_then(|s| glib::DateTime::from_unix_local(s).ok());
    at.and_then(|t| t.format("%d.%m %H:%M").ok()).map(Into::into).unwrap_or_default()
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
                draft.text
            }
            _ => Styled::default(),
        };
        // Opened again, the same chat keeps what was recorded for it, and what it answers.
        if self.current.get() != id {
            self.discard_recording();
            self.unquote();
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
        self.chat.moving.take();
        self.chat.emphasis.put(&self.chat.entry, &draft);
        self.chat.follow.set(end);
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
        self.show_contacts();
        self.show_messages();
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

    /// The chat is no more, and what was typed there must not come back with it.
    pub(crate) fn chat_gone(self: &Rc<Self>, id: u32) {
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
        self.show_timer(channel.is_none());
        let foreign = channel.filter(|c| !c.mine);
        self.chat.composer.set_visible(foreign.is_none());
        self.chat.reader.set_visible(foreign.is_some());
        let write = |may: bool| {
            self.chat.composer.set_sensitive(may);
            if !may {
                // Its buttons do not work any more, and the microphone would go on.
                self.discard_recording();
            }
        };
        if let Some(c) = channel {
            self.chat.title.set_title(channels::title(c));
            self.chat.title.set_subtitle(channels::standing(c));
            write(c.mine);
            return self.chat.reader.set_label(channels::silence(c));
        }
        if let Some(g) = group {
            self.chat.title.set_title(&g.name);
            write(g.standing == Standing::Member);
            let about = groups::trouble(g).map_or_else(|| groups::standing(g), Into::into);
            return self.chat.title.set_subtitle(&about);
        }
        self.chat.title.set_title(current.map_or("", |c| &c.name));
        write(current.is_some_and(|c| c.confirmed));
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
        let mut touched = HashSet::new();
        let mut kept = Vec::with_capacity(all.len());
        for m in &all {
            let old = before.remove(&m.seq);
            if old.as_ref().is_some_and(|(old, _)| old.reactions != m.reactions) {
                touched.insert(m.seq);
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
        // Whole pictures lie here, megabytes each.
        self.pictures.borrow_mut().retain(|blob, _| here(blob));
        self.trim_voices(here);
        self.show_moving(&all);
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
            let row = event(m, &title).map(|text| line(&text));
            let row = row.unwrap_or_else(|| self.bubble(m, other).upcast());
            if m.seq > newest {
                row.add_css_class("fresh");
            }
            if touched.contains(&m.seq) {
                row.add_css_class("touched");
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
        if let Some((name, from, to)) = selected
            && let Some(label) = self.letter_text(&name)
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
    fn renew_photo(self: &Rc<Self>, blob: u64) {
        let rest = |m: &Message| !matches!(m.body, Body::Media { blob: b, .. } if b == blob);
        let drawn = self.chat.letters.take().into_iter().zip(self.chat.rows.take());
        let (letters, rows) = drawn.filter(|(m, _)| rest(m)).unzip();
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
    fn selected(&self) -> Option<(glib::GString, i32, i32)> {
        let label = gtk::prelude::GtkWindowExt::focus(&self.window).and_downcast::<gtk::Label>()?;
        let (from, to) = label.selection_bounds()?;
        label.is_ancestor(&self.chat.list).then(|| (label.widget_name(), from, to))
    }

    pub(crate) fn letter_text(&self, name: &str) -> Option<gtk::Label> {
        let letters = std::iter::successors(self.chat.list.first_child(), WidgetExt::next_sibling);
        // What a letter says stands in a column, the reactions lie over it.
        let columns = letters.filter_map(|letter| letter.first_child());
        let mut parts = columns.flat_map(|column| {
            std::iter::successors(column.first_child(), WidgetExt::next_sibling)
        });
        parts.find(|part| part.widget_name() == name).and_downcast()
    }

    /// Something has moved: soon what is on the screen will have been read.
    pub(crate) fn saw(self: &Rc<Self>) {
        // Counted anew at every change: the place of a message is known only after the layout, that is from the second
        // frame on.
        if self.chat.looking.replace(3) > 0 {
            return;
        }
        let app = Rc::downgrade(self);
        self.chat.list.add_tick_callback(move |_, _| {
            let Some(app) = app.upgrade() else { return glib::ControlFlow::Break };
            app.chat.looking.set(app.chat.looking.get() - 1);
            if app.chat.looking.get() > 0 {
                return glib::ControlFlow::Continue;
            }
            app.look();
            glib::ControlFlow::Break
        });
    }

    fn look(self: &Rc<Self>) {
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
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
        self.chat.follow.set(a.value() + a.page_size() >= a.upper() - 40.0);
        self.saw();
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
                    move || client.remove_message(id, seq),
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
            return gtk::Label::new(Some(&gist(&m.body))).upcast();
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
            Body::Text(text) => {
                let label = self.words(text, m.seq);
                label.set_widget_name(&format!("text-{}", m.seq));
                label.upcast()
            }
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
            Body::Media { .. } => about_file(&m.body).upcast(),
            Body::Spot(spot) => self.pin(m.seq, *spot),
            // Not a message: `event` tells about the members of the group.
            Body::Joined | Body::Left | Body::Timer(_) | Body::Called(_) => {
                return gtk::Overlay::default();
            }
        };
        // Ours on its way: the ring lies on the photo itself, and stands before anything else.
        let ready = matches!(m.body, Body::Media { ready: true, .. });
        let content = if m.outgoing && ready && m.progress.is_some() {
            let ring = self.ring_of(m);
            if matches!(m.body, Body::Media { kind: Kind::Photo { .. }, once: false, .. }) {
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
        if self.channel().is_none() {
            let name = format!("react-{}", m.seq);
            let react = icon_button(&name, "face-smile-symbolic", tr("Reaction"));
            for class in ["flat", "tight", "react"] {
                react.add_css_class(class);
            }
            let (app, m) = (self.clone(), m.clone());
            react.connect_clicked(move |_| app.ask_reaction(&m));
            foot.append(&react);
        }
        // In a narrow window the words go to the next line.
        let label = gtk::Label::builder().label(about.trim_end()).wrap(true).xalign(1.0);
        let label = label.natural_wrap_mode(gtk::NaturalWrapMode::None);
        foot.append(&label.css_classes(["caption", "dim-label"]).build());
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
        self.chat.follow.set(false);
        // shortcut: everything from there to the end is built, thousands of letters take seconds; a list that builds only
        // what is on the screen, once somebody has such chats.
        self.chat.shown.set(self.chat.shown.get().max(depth + 20));
        self.show_messages();
        let (app, frames) = (Rc::downgrade(self), Cell::new(0));
        // The place of a message is known only after the layout, that is from the second frame on.
        self.chat.list.add_tick_callback(move |list, _| {
            if frames.replace(frames.get() + 1) < 2 {
                return glib::ControlFlow::Continue;
            }
            let name = format!("letter-{seq}");
            let all = std::iter::successors(list.first_child(), WidgetExt::next_sibling);
            let found = all.into_iter().find(|w| w.widget_name() == name);
            if let (Some(app), Some(letter)) = (app.upgrade(), found) {
                if let Some(view) = app.chat.scroll.child().and_downcast::<gtk::Viewport>() {
                    view.scroll_to(&letter, None);
                }
                letter.add_css_class("aimed");
                glib::timeout_add_local_once(Duration::from_secs(2), move || {
                    letter.remove_css_class("aimed");
                });
            }
            glib::ControlFlow::Break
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
        self.background(work, |app, result| {
            if app.check(result).is_some() {
                let text = tr("Saved. This file is no longer encrypted");
                app.toast(text);
            }
        });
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
        let Some(client) = self.client() else { return Photo::Damaged };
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
        let work = move || {
            let p = preview_photo(&client.media(blob).ok()??, PREVIEW).ok()?;
            let (w, h) = (i32::try_from(p.width).ok()?, i32::try_from(p.height).ok()?);
            let bytes = glib::Bytes::from_owned(p.rgba);
            let format = gdk::MemoryFormat::R8g8b8a8;
            Some(gdk::MemoryTexture::new(w, h, format, &bytes, p.width as usize * 4).upcast())
        };
        self.background(work, move |app, texture| {
            if let Some(place) = app.pictures.borrow_mut().get_mut(&blob) {
                *place = texture.map_or(Photo::Damaged, Photo::Ready);
            }
            app.renew_photo(blob);
        });
        Photo::Loading
    }

    /// Whether the chat is on the screen: a narrow window has room either for it or for the list.
    fn chat_open(&self) -> bool {
        !self.split.is_collapsed() || self.split.shows_content()
    }

    /// In a narrow window the chat leaves the screen by Back, and no other one is opened.
    fn turned(self: &Rc<Self>) {
        let now = self.current.get().filter(|_| self.chat_open());
        if now.is_none() {
            self.discard_recording();
            self.close_once();
        }
        // A change of the width alone is not a new visit: it must not renew what comes by itself.
        if self.active.replace(now) != now
            && let Some(client) = self.client()
        {
            client.set_active(now);
        }
        self.saw();
    }

    pub(crate) fn connect_chat(self: &Rc<Self>) {
        let act = self.act(|app| app.turned());
        self.split.connect_show_content_notify(move |_| act());
        let act = self.act(|app| app.turned());
        self.split.connect_collapsed_notify(move |_| act());
        self.connect_voice();
        let act = self.act(App::send);
        self.chat.entry.connect_activate(move |_| act());
        let act = self.act(|app| app.chat.show_buttons());
        self.chat.entry.connect_changed(move |_| act());
        type Action = fn(&Rc<App>);
        let buttons: [(&gtk::Button, Action); 4] = [
            (&self.chat.send, App::send),
            (&self.chat.record, App::toggle_recording),
            (&self.chat.cancel, |app| app.discard_recording()),
            (&self.chat.unquote, |app| app.unquote()),
        ];
        for (button, run) in buttons {
            let act = self.act(run);
            button.connect_clicked(move |_| act());
        }
        // A photo can also be dragged into the chat window.
        let drop = gtk::DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
        // A slow program gives the file some time after it has been let go, and another chat may be open by then.
        let aimed = Rc::new(Cell::new(None));
        let (app, aim) = (Rc::downgrade(self), aimed.clone());
        let over = move |_: &gtk::DropTarget, _: f64, _: f64| {
            aim.set(
                app.upgrade().map(|app| (app.turns.get(), (app.current.get(), app.quoted.get()))),
            );
            gdk::DragAction::COPY
        };
        drop.connect_enter(over.clone());
        drop.connect_motion(over);
        let app = Rc::downgrade(self);
        drop.connect_drop(move |_, value, _, _| {
            let (Some(app), Ok(file)) = (app.upgrade(), value.get::<gio::File>()) else {
                return false;
            };
            // Locked meanwhile: the same number may be another person's by now.
            let Some((_, aim)) = aimed.take().filter(|(turn, _)| *turn == app.turns.get()) else {
                return false;
            };
            app.send_dropped(&file, aim);
            true
        });
        self.chat.body.add_controller(drop);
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
        if self.recorder.borrow().is_some() {
            return self.send_recording();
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
