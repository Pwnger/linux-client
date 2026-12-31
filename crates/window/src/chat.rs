//! The right column: the chat, photos and voice.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use msgr_core::channels::ChannelView;
use msgr_core::client::{ClientError, ContactView};
use msgr_core::groups::GroupView;
use msgr_core::media::{
    MAX_PICTURE, VOICE_RATE, decode_voice, encode_voice, prepare_photo, preview_photo, read_most,
};
use msgr_core::model::{Body, Kind, Message, MessageStatus, Standing};
use msgr_core::styled::Styled;
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::audio::{Player, Recorder};
use crate::emphasis::Emphasis;
use crate::letter::letter_of;
use crate::tr::{fill, tr};
use crate::{App, channels, fading, files, groups, icon_button, menu_button};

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

pub struct Chat {
    pub page: adw::NavigationPage,
    pub(crate) title: adw::WindowTitle,
    code: gtk::Button,
    members: gtk::Button,
    link: gtk::Button,
    more: gtk::MenuButton,
    /// Actions for a contact, a group and a channel.
    menus: [gio::Menu; 3],
    body: gtk::Stack,
    pub list: gtk::Box,
    pub scroll: gtk::ScrolledWindow,
    /// The letters in the list, for the menu of a letter.
    pub(crate) letters: RefCell<Vec<Message>>,
    pub(crate) menu: gtk::PopoverMenu,
    follow: Cell<bool>,
    pub shown: Cell<usize>,
    /// The last to come of the letters that have been on the screen since the chat was opened.
    seen: Cell<u64>,
    /// In so many frames we look what is on the screen.
    looking: Cell<u8>,
    composer: gtk::Box,
    /// The message being answered, above the input field.
    quote: gtk::Box,
    quoted: gtk::Label,
    unquote: gtk::Button,
    /// Search, pinning and hiding: the common part of all three menus.
    corner: gio::Menu,
    pub pinned: Cell<bool>,
    pub hidden: Cell<bool>,
    /// Instead of the input line in someone else's channel.
    reader: gtk::Label,
    /// A photo, a photo for one viewing or any file.
    attach: gtk::MenuButton,
    /// The recording is for one hearing.
    once: gtk::ToggleButton,
    pub(crate) entry: gtk::Entry,
    pub(crate) emphasis: Emphasis,
    /// Instead of the input field while recording.
    recording: gtk::Label,
    record: gtk::Button,
    cancel: gtk::Button,
    send: gtk::Button,
}

impl Chat {
    pub fn new() -> Self {
        let title = adw::WindowTitle::new("", "");
        let code = icon_button("code", "security-medium-symbolic", tr("Security code"));
        code.set_action_name(Some("win.code"));
        let corner = gio::Menu::new();
        let menu = gio::Menu::new();
        menu.append_section(None, &corner);
        let timer = tr("Disappearing messages…");
        menu.append(Some(timer), Some("win.timer"));
        menu.append(Some(tr("Photo and profile…")), Some("win.person"));
        menu.append(Some(tr("Rename…")), Some("win.rename"));
        menu.append(Some(tr("Delete contact…")), Some("win.delete"));
        let label = tr("Actions");
        let more = menu_button("view-more-symbolic", label, &menu);
        let group = gio::Menu::new();
        group.append_section(None, &corner);
        group.append(Some(tr("Members…")), Some("win.members"));
        group.append(Some(timer), Some("win.timer"));
        group.append(Some(tr("Leave the group…")), Some("win.leave"));
        group.append(Some(tr("Delete group…")), Some("win.delete"));
        let members = icon_button("members", "system-users-symbolic", tr("Members"));
        members.set_action_name(Some("win.members"));
        let channel = gio::Menu::new();
        channel.append_section(None, &corner);
        let label = tr("Link and QR code");
        channel.append(Some(&format!("{label}…")), Some("win.link"));
        channel.append(Some(tr("Delete channel…")), Some("win.delete"));
        let link = icon_button("link", "insert-link-symbolic", label);
        link.set_action_name(Some("win.link"));
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        header.pack_end(&more);
        header.pack_end(&code);
        header.pack_end(&members);
        header.pack_end(&link);

        let list = gtk::Box::builder().name("messages").spacing(6).margin_top(12);
        let list = list.orientation(gtk::Orientation::Vertical);
        let list = list.margin_bottom(12).margin_start(12).margin_end(12).build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&adw::Clamp::builder().maximum_size(760).child(&list).build())
            .build();
        // The content has its natural height: the minimum height of a photo, which can shrink, is zero.
        if let Some(view) = scroll.child().and_downcast::<gtk::Viewport>() {
            view.set_vscroll_policy(gtk::ScrollablePolicy::Natural);
        }
        // Not in the list: that one is built anew under an open menu.
        let letter = gtk::PopoverMenu::from_model(None::<&gio::MenuModel>);
        letter.set_has_arrow(false);
        letter.set_halign(gtk::Align::Start);
        letter.set_parent(&scroll);
        let last = letter.clone();
        scroll.connect_destroy(move |_| last.unparent());
        let menu_of_files = gio::Menu::new();
        menu_of_files.append(Some(tr("Photo…")), Some("win.photo"));
        let label = tr("Photo to be seen once…");
        menu_of_files.append(Some(label), Some("win.photo-once"));
        menu_of_files.append(Some(tr("File as it is…")), Some("win.file"));
        let attach = menu_button("list-add-symbolic", tr("Attach"), &menu_of_files);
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
        let recording = gtk::Label::builder().name("recording").hexpand(true).xalign(0.0);
        let recording = recording.ellipsize(gtk::pango::EllipsizeMode::End).build();
        let record = icon_button("record", "audio-input-microphone-symbolic", "");
        let label = tr("Discard the recording");
        let cancel = icon_button("cancel", "user-trash-symbolic", label);
        let send = icon_button("send", "mail-send-symbolic", tr("Send"));
        send.add_css_class("suggested-action");
        let composer = gtk::Box::builder().spacing(6).margin_top(6).margin_bottom(6);
        let composer = composer.margin_start(12).margin_end(12).build();
        composer.append(&attach);
        composer.append(&entry);
        composer.append(&recording);
        composer.append(&once);
        for button in [&cancel, &record, &send] {
            composer.append(button);
        }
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
            code,
            members,
            link,
            more,
            menus: [menu, group, channel],
            body,
            list,
            scroll,
            letters: RefCell::default(),
            menu: letter,
            follow: Cell::new(true),
            shown: Cell::new(STEP),
            seen: Cell::default(),
            looking: Cell::default(),
            composer,
            quote,
            quoted,
            unquote,
            corner,
            pinned: Cell::default(),
            hidden: Cell::default(),
            reader,
            attach,
            once,
            emphasis: Emphasis::of(&entry),
            entry,
            recording,
            record,
            cancel,
            send,
        };
        chat.show_recording(false);
        chat
    }

    pub fn clear(&self) {
        self.letters.take();
        self.menu.popdown();
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        self.entry.set_text("");
        // The contact's name must not stay on a locked screen either.
        self.title.set_title("");
        self.title.set_subtitle("");
        self.show_recording(false);
        self.show_quote("");
    }

    pub(crate) fn show_quote(&self, text: &str) {
        self.quoted.set_label(text);
        self.quote.set_visible(!text.is_empty());
    }

    /// The menu changes only together with the state: an open one would close under the hand otherwise.
    fn show_corner(&self, pinned: bool, hidden: bool) {
        let before = (self.pinned.replace(pinned), self.hidden.replace(hidden));
        if before == (pinned, hidden) && self.corner.n_items() > 0 {
            return;
        }
        self.corner.remove_all();
        let pin = if pinned { tr("Unpin") } else { tr("Pin") };
        let hide = if hidden { tr("Stop hiding") } else { tr("Hide…") };
        self.corner.append(Some(tr("Search this chat…")), Some("win.find-here"));
        self.corner.append(Some(pin), Some("win.pin"));
        self.corner.append(Some(hide), Some("win.hide"));
    }

    fn show_recording(&self, on: bool) {
        let label = if on { tr("Stop and send") } else { tr("Record voice") };
        self.record.set_icon_name(if on {
            "media-playback-stop-symbolic"
        } else {
            "audio-input-microphone-symbolic"
        });
        self.cancel.set_visible(on);
        self.record.set_tooltip_text(Some(label));
        self.record.update_property(&[gtk::accessible::Property::Label(label)]);
        self.entry.set_visible(!on);
        self.recording.set_visible(on);
        self.once.set_visible(on);
        if on {
            self.once.set_active(false);
        }
        self.show_recorded(0, true);
        self.show_buttons();
    }

    /// An empty field offers a recording and an attachment, a begun letter only to send it. A "Send" button next to
    /// a recording would send the hidden draft, not the voice.
    fn show_buttons(&self) {
        let (on, empty) = (self.recording.get_visible(), self.entry.text().trim().is_empty());
        self.attach.set_visible(!on && empty);
        self.record.set_visible(on || empty);
        self.send.set_visible(!on && !empty);
    }

    /// `live` — the microphone still listens. Otherwise what was said waits for a decision.
    fn show_recorded(&self, ms: u32, live: bool) {
        let words = if live { tr("Recording {time}") } else { tr("Recorded, not sent: {time}") };
        self.recording.set_label(&fill(words, &[("time", &seconds(ms))]));
    }
}

/// The voice button says what a press will do.
fn show_playing(button: &gtk::Button, on: bool) {
    let (icon, label) = if on {
        ("media-playback-stop-symbolic", tr("Stop"))
    } else {
        ("media-playback-start-symbolic", tr("Play"))
    };
    button.set_icon_name(icon);
    button.set_tooltip_text(Some(label));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
}

/// A line in the middle of the chat: who came and who left.
fn event(text: &str, m: &Message) -> gtk::Widget {
    let who = m.from.as_ref().map_or("", |(_, name)| name);
    line(&format!("{text}: {who}"))
}

fn line(text: &str) -> gtk::Widget {
    let label = gtk::Label::builder().label(text).wrap(true);
    label.css_classes(["caption", "dim-label"]).build().upcast()
}

fn state(m: &Message) -> &'static str {
    match m.status {
        MessageStatus::Waiting => tr("waiting"),
        MessageStatus::Sent => tr("sent"),
        MessageStatus::Delivered => tr("delivered"),
        MessageStatus::Failed if m.outgoing => tr("not delivered"),
        MessageStatus::Failed => tr("could not be downloaded"),
        MessageStatus::Cancelled => tr("the sender took it back"),
        MessageStatus::Received => "",
    }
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
    let width = (f64::from(height) * photo.intrinsic_aspect_ratio()).clamp(40.0, 700.0);
    let clamp = |child: &gtk::Widget, side, size| {
        let clamp = adw::Clamp::builder().orientation(side).maximum_size(size);
        clamp.tightening_threshold(size).child(child).build().upcast::<gtk::Widget>()
    };
    let narrow = clamp(picture.upcast_ref(), gtk::Orientation::Horizontal, width as i32);
    clamp(&narrow, gtk::Orientation::Vertical, height)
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
fn fogged(photo: &gdk::Texture) -> gdk::Paintable {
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

fn seconds(ms: u32) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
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
        self.discard_recording();
        // What was being opened to be seen once belongs to the previous chat.
        self.close_once();
        self.current.set(id);
        if id.is_none() {
            // At once: the list may not be read this time, and the name of a hidden chat would stay.
            self.chat.title.set_title("");
            self.chat.title.set_subtitle("");
        }
        self.unquote();
        self.stop_sound();
        self.opened.take();
        self.pictures.take();
        self.chat.emphasis.put(&self.chat.entry, &draft);
        self.chat.follow.set(end);
        self.chat.seen.set(0);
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
        let current = all.iter().find(|c| Some(c.id) == self.current.get());
        let group = groups.iter().find(|g| Some(g.id) == self.current.get());
        let corner = current.map(|c| (c.pinned, c.hidden));
        let corner = corner.or_else(|| group.map(|g| (g.pinned, g.hidden)));
        let feed = channels.iter().find(|c| Some(c.id) == self.current.get());
        let corner = corner.or_else(|| feed.map(|c| (c.pinned, c.hidden)));
        let (pinned, hidden) = corner.unwrap_or_default();
        self.chat.show_corner(pinned, hidden);
        // Everything in a channel stays for its readers.
        self.chat.once.set_sensitive(feed.is_none());
        if let Some(action) =
            self.window.lookup_action("photo-once").and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(feed.is_none());
        }
        self.chat.code.set_visible(current.is_some());
        self.chat.members.set_visible(group.is_some());
        let channel = feed;
        self.chat.link.set_visible(channel.is_some());
        self.chat.more.set_visible(current.is_some() || group.is_some() || channel.is_some());
        let [contact, crowd, feed] = &self.chat.menus;
        let menu = if channel.is_some() { feed } else { contact };
        self.chat.more.set_menu_model(Some(if group.is_some() { crowd } else { menu }));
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
        let ready = current.is_some_and(|c| c.confirmed);
        write(ready);
        let state = match current {
            None => "",
            Some(c) if !c.confirmed => tr("waiting for the reply"),
            Some(c) if c.verified => tr("code verified"),
            Some(_) => tr("code not verified"),
        };
        let online = current.filter(|c| c.online).map(|_| tr("online"));
        let about: Vec<&str> = online.into_iter().chain([state]).collect();
        self.chat.title.set_subtitle(&about.join(" · "));
        let verified = current.is_some_and(|c| c.verified);
        let icon = if verified { "security-high-symbolic" } else { "security-medium-symbolic" };
        self.chat.code.set_icon_name(icon);
    }

    pub(crate) fn show_messages(self: &Rc<Self>) {
        let Some(client) = self.client() else { return };
        let (selected, focused) = (self.selected(), self.focused());
        self.chat.letters.take();
        // GTK 4.14 leaves a removed widget only in the next frame, and would take the focus from the new one then.
        if focused.is_some() {
            gtk::prelude::GtkWindowExt::set_focus(&self.window, gtk::Widget::NONE);
        }
        // Cleared first: letters of the previous chat must not outlive it.
        while let Some(child) = self.chat.list.first_child() {
            self.chat.list.remove(&child);
        }
        self.voices.borrow_mut().clear();
        // The time of a letter is up: it is not heard any longer.
        if self.heard.get().is_some_and(|letter| !self.here(letter)) {
            self.stop_sound();
        }
        let Some(id) = self.current.get() else { return };
        let shown = self.chat.shown.get();
        let all = self.check(client.messages(id, shown)).unwrap_or_default();
        let here = |blob: &u64| {
            let its = |m: &Message| matches!(m.body, Body::Media { blob: b, .. } if b == *blob);
            all.iter().any(its)
        };
        // Whole pictures lie here, megabytes each.
        self.pictures.borrow_mut().retain(|blob, _| here(blob));
        let showing = self.showing.borrow().as_ref().map(|(seq, _)| *seq);
        if showing.is_some_and(|seq| self.check(client.is_here(id, seq)) == Some(false)) {
            self.shut();
        }
        let channel = self.channel().is_some();
        let other = if channel { tr("Channel") } else { tr("Contact") };
        if all.len() == shown {
            let label = tr("Show earlier messages");
            let earlier = gtk::Button::builder().name("earlier").label(label).css_classes(["flat"]);
            let earlier = earlier.halign(gtk::Align::Center).build();
            let app = self.clone();
            earlier.connect_clicked(move |_| {
                app.chat.shown.set(shown + STEP);
                app.chat.follow.set(false);
                app.show_messages();
            });
            self.chat.list.append(&earlier);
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
        for m in &all {
            self.chat.list.append(&match &m.body {
                Body::Joined => event(tr("Joined the group"), m),
                Body::Left => event(tr("No longer in the group"), m),
                Body::Timer(seconds) => line(&fading::event(m, *seconds, &title)),
                Body::Called(name) => {
                    let words = tr("{who} now goes by “{name}”");
                    line(&fill(words, &[("who", &title), ("name", name)]))
                }
                _ => self.bubble(m, other).upcast(),
            });
        }
        self.chat.letters.replace(all);
        let view = self.chat.scroll.child().and_downcast::<gtk::Viewport>();
        let grab = |part: &gtk::Widget| {
            // The new list has no layout yet: the view would jump to its top.
            view.iter().for_each(|view| view.set_scroll_to_focus(false));
            part.grab_focus();
            view.iter().for_each(|view| view.set_scroll_to_focus(true));
        };
        if let Some((name, from, to)) = selected
            && let Some(label) = self.letter_text(&name)
        {
            grab(label.upcast_ref());
            label.select_region(from, to);
        } else if let Some(name) = focused {
            let mut letters =
                std::iter::successors(self.chat.list.first_child(), WidgetExt::next_sibling);
            letters.find(|letter| letter.widget_name() == name).iter().for_each(grab);
        }
        if let Some(to) = self.quoted.get()
            && self.check(client.is_here(id, to)) == Some(false)
        {
            self.unquote();
            self.toast(tr("The message you were answering is gone"));
        }
        self.saw();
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
        let mut parts = letters.flat_map(|letter| {
            std::iter::successors(letter.first_child(), WidgetExt::next_sibling)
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
        if !self.window.is_active() || !self.chat_open() || self.window.visible_dialog().is_some() {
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

    pub(crate) fn bubble(self: &Rc<Self>, m: &Message, other: &str) -> gtk::Box {
        let content: gtk::Widget = match &m.body {
            Body::Text(text) => {
                let label = self.words(text, m.seq);
                label.set_widget_name(&format!("text-{}", m.seq));
                label.upcast()
            }
            Body::Media { ready: false, .. } => {
                if matches!(m.status, MessageStatus::Failed | MessageStatus::Cancelled) {
                    gtk::Label::new(Some(&gist(&m.body))).upcast()
                } else {
                    let (here, all) = m.progress.unwrap_or_default();
                    let done = here as f64 / all.max(1) as f64;
                    let state = if m.held {
                        tr("Waits for your decision")
                    } else {
                        tr("The attachment is loading")
                    };
                    let text = format!("{state}: {:.0} %", done * 100.0);
                    let bar = gtk::ProgressBar::builder().show_text(true).text(text);
                    let bar = bar.name("progress").fraction(done).width_request(220).build();
                    let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
                    // What it is and how big: nobody can decide without that.
                    row.append(&about_file(&m.body));
                    row.append(&bar);
                    // A big file waits for the person; any other can be put off.
                    let label = if m.held { tr("Download") } else { tr("Later") };
                    let hold = gtk::Button::builder().name(format!("hold-{}", m.seq)).label(label);
                    let hold = hold.halign(gtk::Align::Start).build();
                    let (app, seq, held) = (self.clone(), m.seq, m.held);
                    hold.connect_clicked(move |_| {
                        if let (Some(client), Some(id)) = (app.client(), app.current.get()) {
                            app.check(client.hold_file(id, seq, !held));
                        }
                    });
                    row.append(&hold);
                    row.upcast()
                }
            }
            Body::Media { once: true, kind, blob, .. } => self.sealed(m, *kind, *blob),
            Body::Media { kind: Kind::Photo { width, height }, blob, .. } => {
                // Room for the photo is taken at once: otherwise the chat would jump under the hand.
                let (width, height) = (i32::from(*width).max(1), i32::from(*height).max(1));
                match self.photo(*blob) {
                    Photo::Damaged => gtk::Label::new(Some(tr("Damaged photo"))).upcast(),
                    Photo::Loading => framed(&gdk::Paintable::new_empty(width, height)),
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
                        if !m.outgoing
                            && self.settings.borrow().blur
                            && !self.opened.borrow().contains(blob) =>
                    {
                        let label = tr("Blurred photo, click to reveal");
                        let open = gtk::Button::builder().name(format!("open-{blob}"));
                        let open = open.child(&framed(&fogged(&texture))).css_classes(["flat"]);
                        let open = open.tooltip_text(label).build();
                        open.update_property(&[gtk::accessible::Property::Label(label)]);
                        let (app, blob) = (self.clone(), *blob);
                        open.connect_clicked(move |_| {
                            app.opened.borrow_mut().insert(blob);
                            app.show_messages();
                        });
                        open.upcast()
                    }
                    Photo::Ready(texture) => framed(texture.upcast_ref()),
                }
            }
            Body::Media { kind: Kind::Voice { ms }, blob, .. } => {
                let (app, blob, seq) = (self.clone(), *blob, m.seq);
                let button = gtk::Button::builder().name(format!("play-{blob}")).build();
                let playing = self.player.borrow().as_ref().is_some_and(|(b, _)| *b == blob);
                show_playing(&button, playing);
                button.connect_clicked(move |_| app.play(seq, blob));
                self.voices.borrow_mut().insert(blob, button.clone());
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                row.append(&button);
                row.append(&gtk::Label::new(Some(&seconds(*ms))));
                row.upcast()
            }
            Body::Media { .. } => about_file(&m.body).upcast(),
            Body::Spot(spot) => self.pin(m.seq, *spot),
            // Not a message: `event` draws the line about the members of the group.
            Body::Joined | Body::Left | Body::Timer(_) | Body::Called(_) => {
                return gtk::Box::default();
            }
        };
        let mut about = [clock(m.time_ms).as_str(), state(m)].join(" ");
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
        if let Some((here, all)) = m.progress.filter(|_| m.outgoing) {
            about = format!("{} · {} %", about.trim_end(), 100 * here / all.max(1));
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
        let side = if m.outgoing { gtk::Align::End } else { gtk::Align::Start };
        let bubble = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .halign(side)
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
            bubble.append(&label.ellipsize(gtk::pango::EllipsizeMode::End).build());
        }
        if m.reply.is_some() {
            bubble.append(&self.quote(m));
        }
        if let Some(story) = self.about_story(m) {
            bubble.append(&story);
        }
        bubble.append(&content);
        bubble.append(&foot);
        if !m.reactions.is_empty() {
            bubble.append(&self.reactions(m));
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

    fn unquote(&self) {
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
            app.show_messages();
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

    pub(crate) fn choose_photo(self: &Rc<Self>, once: bool) {
        let dialog = crate::stories::photos(tr("Send a photo"));
        let Some(id) = self.current.get() else { return };
        self.pick(&dialog, false, move |app, file| {
            if app.current.get() == Some(id) {
                app.send_photo(file, once, id, app.quoted.get());
            }
        });
    }

    pub(crate) fn send_photo(
        self: &Rc<Self>,
        file: &gio::File,
        once: bool,
        id: u32,
        to: Option<u64>,
    ) {
        let (Some(client), Some(path)) = (self.client(), file.path()) else { return };
        let work = move || {
            let (photo, kind) = prepare_photo(&read_most(&path, MAX_PICTURE)?)?;
            client.answer_media(id, to, photo, kind, once)
        };
        self.background(work, move |app, result| app.answered(result, id, to));
    }

    fn toggle_recording(self: &Rc<Self>) {
        let Some(mut recorder) = self.stop_recording() else { return self.start_recording() };
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        if recorder.full() {
            self.toast(tr("The recording was cut to 5 minutes"));
        }
        let once = self.chat.once.is_active() && self.channel().is_none();
        if recorder.short() {
            return self.toast(tr("The recording is too short"));
        }
        recorder.stop();
        let (to, samples) = (self.quoted.get(), recorder.samples.clone());
        let work = move || {
            let samples = samples.lock().map_err(|_| ClientError::Internal)?;
            let (voice, kind) = encode_voice(&samples)?;
            client.answer_media(id, to, voice, kind, once)
        };
        self.sending.set(true);
        self.background(work, move |app, result| {
            app.sending.set(false);
            let failed = result.as_ref().err().copied();
            app.answered(result, id, to);
            // It has not gone: the person decides whether to try again.
            if let Some(why) = failed
                && app.current.get() == Some(id)
                && app.recorder.borrow().is_none()
                && app.chat.composer.get_sensitive()
            {
                // The letter being answered has disappeared meanwhile.
                if why == ClientError::NotFound {
                    app.unquote();
                }
                app.show_recorder(recorder);
                app.chat.once.set_active(once);
            }
        });
    }

    fn start_recording(self: &Rc<Self>) {
        // A voice to be heard once is being opened: it would be lost. So would the previous recording, if it
        // does not go.
        if self.wanted.borrow().is_some() || self.sending.get() {
            return;
        }
        self.stop_sound();
        self.hush();
        match Recorder::start() {
            Ok(recorder) => self.show_recorder(recorder),
            Err(_) => self.toast(tr("The microphone is unavailable")),
        }
    }

    fn show_recorder(self: &Rc<Self>, recorder: Recorder) {
        self.chat.show_recording(true);
        self.chat.show_recorded(recorder.ms(), recorder.live());
        self.recorder.replace(Some(recorder));
        let act = self.act(|app| {
            let look = |r: &mut Recorder| {
                if r.full() {
                    r.stop();
                }
                (r.ms(), r.failed(), r.live())
            };
            let Some((ms, failed, live)) = app.recorder.borrow_mut().as_mut().map(look) else {
                return;
            };
            app.chat.show_recorded(ms, live);
            if failed {
                app.toast(tr("The microphone has stopped. What was recorded can still be sent"));
            }
        });
        let tick = glib::timeout_add_local(Duration::from_millis(500), move || {
            act();
            glib::ControlFlow::Continue
        });
        self.ticking.replace(Some(tick));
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

    fn discard_recording(&self) {
        if self.stop_recording().is_some() {
            self.toast(tr("Recording discarded"));
        }
    }

    /// Stops the recording if there is one.
    pub(crate) fn stop_recording(&self) -> Option<Recorder> {
        let recorder = self.recorder.take()?;
        if let Some(tick) = self.ticking.take() {
            tick.remove();
        }
        self.chat.show_recording(false);
        Some(recorder)
    }

    /// Plays a voice message; a second press stops it.
    fn play(self: &Rc<Self>, seq: u64, blob: u64) {
        // A voice to be heard once is being opened: it would be lost.
        if self.wanted.borrow().is_some() || self.stop_sound() == Some(blob) {
            return;
        }
        let (Some(client), Some(id)) = (self.client(), self.current.get()) else { return };
        let turn = self.hushed.get();
        let work =
            move || client.media(blob).and_then(|v| decode_voice(&v.ok_or(ClientError::NotFound)?));
        self.background(work, move |app, voice| {
            // A recording may have started while decoding: the speaker would get into it.
            if app.recorder.borrow().is_none()
                && app.hushed.get() == turn
                && app.here((id, seq))
                && let Some(samples) = app.check(voice)
            {
                match Player::start() {
                    Ok(player) => app.sound((id, seq), blob, player, samples),
                    Err(_) => app.toast(tr("Sound is unavailable")),
                }
            }
        });
    }

    /// Cuts off the sound if there is one, and says which.
    pub(crate) fn stop_sound(&self) -> Option<u64> {
        self.hushed.set(self.hushed.get().wrapping_add(1));
        self.heard.set(None);
        let (blob, _) = self.player.take()?;
        if let Some(button) = self.voices.borrow().get(&blob) {
            show_playing(button, false);
        }
        Some(blob)
    }

    /// Whether this letter of this chat may still be shown and heard.
    pub(crate) fn here(&self, (chat, seq): (u32, u64)) -> bool {
        // A failed reading says nothing about the letter, and one opened once is nowhere else.
        let gone = |r| matches!(r, Ok(false) | Err(ClientError::NotFound));
        self.client().is_some_and(|client| !gone(client.is_here(chat, seq)))
    }

    pub(crate) fn sound(
        self: &Rc<Self>,
        letter: (u32, u64),
        blob: u64,
        (player, mut finished): (Player, mpsc::Receiver<()>),
        samples: Zeroizing<Vec<i16>>,
    ) {
        // An output that has died without a word must not look like a sound that goes on.
        let most =
            Duration::from_millis(samples.len() as u64 * 1000 / u64::from(VOICE_RATE) + 5000);
        // Another recording may have started playing while this one was being decoded.
        self.stop_sound();
        let turn = self.hushed.get();
        if let Some(button) = self.voices.borrow().get(&blob) {
            show_playing(button, true);
        }
        player.say(samples);
        self.player.replace(Some((blob, player)));
        self.heard.set(Some(letter));
        let app = self.clone();
        glib::spawn_future_local(async move {
            let _ = glib::future_with_timeout(most, finished.recv()).await;
            // Stopped earlier: something else may be playing by now.
            if app.hushed.get() == turn {
                app.stop_sound();
            }
        });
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
