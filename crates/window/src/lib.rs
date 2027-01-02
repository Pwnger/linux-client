//! The messenger window: login, contacts, chat. All the logic is in `msgr-core`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Once, Weak};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use msgr_core::client::{Client, ClientError, Event, Options};
use msgr_core::db::DbError;
use msgr_core::model::Checklist;
use msgr_core::styled::Styled;
use tokio::task::JoinHandle;

mod audio;
mod carry;
mod channels;
mod chat;
mod contacts;
mod cover;
mod dialogs;
mod edit;
mod emphasis;
mod fading;
mod files;
pub mod finger;
mod gallery;
mod glide;
mod groups;
mod guard;
mod icons;
mod keys;
mod letter;
mod link;
mod lists;
mod menu;
mod packs;
mod pins;
mod prefs;
mod profiles;
mod qr;
mod scenes;
mod settings;
mod shelf;
mod signs;
mod sketch;
mod smiles;
mod start;
mod stickers;
mod stories;
#[cfg(test)]
mod tests;
mod tongues;
mod tr;
mod veil;
mod view;
mod voice;
mod wave;
mod welcome;

use tr::tr;

#[derive(Clone)]
pub struct Config {
    pub db: PathBuf,
    pub settings: PathBuf,
    /// A second launch shows the already open window.
    pub single: bool,
    pub options: Options,
    pub runtime: tokio::runtime::Handle,
    /// Whether the system has locked its screen or slept since the last question, for systems that do not tell it by themselves over D-Bus.
    pub locked: fn() -> bool,
    /// Keeps all windows of the program out of pictures and recordings of the screen or lets them in again. `None` where
    /// the system cannot do that.
    pub conceal: Option<fn(bool)>,
    /// `None` where nothing can ask for a fingerprint.
    pub finger: Option<finger::Finger>,
}

/// What a profile still has to tell whoever comes in.
type News = Rc<RefCell<Vec<&'static str>>>;

thread_local! {
    /// The previous sessions by their files: while background work holds one, the database is busy. Any window may ask for it next.
    static CLOSING: RefCell<HashMap<PathBuf, Weak<Client>>> = RefCell::default();
}

/// The open database. It stays open while the window is locked: letters go on arriving. The keys leave the memory with it.
struct Session {
    client: Arc<Client>,
    task: JoinHandle<()>,
}

/// From its own font a Mac finds the way to no letters of these writings (seen on macOS 26 and 27): empty boxes stood there.
const INDIAN: &str = "Kohinoor Devanagari,Mukta Mahee,Kohinoor Gujarati,Noto Sans Oriya,Tamil Sangam MN,\
                      Kohinoor Telugu,Noto Sans Kannada,Malayalam Sangam MN";

fn name_fonts() {
    let Some(settings) = gtk::Settings::default() else { return };
    let now = settings.gtk_font_name().unwrap_or_default();
    let mut font = gtk::pango::FontDescription::from_string(&now);
    let all = format!("{},{INDIAN}", font.family().unwrap_or_default());
    font.set_family(&all);
    settings.set_gtk_font_name(Some(&font.to_str()));
}

/// A Mac keeps the buttons of the window on the left whatever the direction of writing, and GTK keeps the room for them
/// where a line begins. For a language written from the right this puts them at the end, before anything else gets there.
fn leave_corner(header: &adw::HeaderBar) -> Option<gtk::WindowControls> {
    let from_right = gtk::Widget::default_direction() == gtk::TextDirection::Rtl;
    if !cfg!(target_os = "macos") || !from_right {
        return None;
    }
    header.set_show_start_title_buttons(false);
    let controls = gtk::WindowControls::new(gtk::PackType::Start);
    // By its name: it came in GTK 4.18, and we do with an older one elsewhere.
    if controls.find_property("use-native-controls").is_some() {
        controls.set_property("use-native-controls", true);
    }
    header.pack_end(&controls);
    Some(controls)
}

struct App {
    config: Config,
    /// The account of this window, and its database.
    profile: u32,
    db: PathBuf,
    settings: RefCell<settings::Settings>,
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    pages: gtk::Stack,
    split: adw::NavigationSplitView,
    start: start::Start,
    contacts: contacts::Contacts,
    chat: chat::Chat,
    session: RefCell<Option<Session>>,
    /// The window is locked: `client` is out of reach for everything that shows something.
    covered: Cell<bool>,
    /// The window keeps `App` alive until it is closed.
    alive: RefCell<Option<Rc<App>>>,
    /// The question to the reader of fingerprints, and whether it has come by itself since the locking.
    asking: RefCell<Option<glib::JoinHandle<()>>>,
    asked: Cell<bool>,
    /// When the person last did something in the window.
    touched: Cell<i64>,
    #[cfg(target_os = "linux")]
    watching: RefCell<Vec<gio::SignalSubscription>>,
    /// The unread messages of every chat at the previous event.
    unread: RefCell<HashMap<u32, u32>>,
    /// The chats that were hidden while their files were on their way out: they did not go.
    cut_off: RefCell<HashSet<u32>>,
    /// How many times the database was opened or closed: work started before that belongs to nobody.
    turns: Cell<u32>,
    /// When the system file dialog was opened.
    choosing: Cell<Option<i64>>,
    /// Closes that dialog.
    picker: RefCell<gio::Cancellable>,
    /// The letter that a dialog shows something of.
    showing: RefCell<Option<(u64, glib::WeakRef<gtk::Widget>)>>,
    /// The message being answered.
    quoted: Cell<Option<u64>>,
    /// So many letters were pressed twice. What waits to see whether a press stays alone looks here.
    doubles: Cell<u32>,
    /// Blurred attachments that have been opened already.
    opened: RefCell<HashSet<u64>>,
    /// Words and lists that the disk has refused to keep, by their chats.
    unsaved: RefCell<HashMap<u32, Styled>>,
    unlisted: RefCell<HashMap<u32, Checklist>>,
    /// The open chat.
    current: Cell<Option<u32>>,
    /// The same while it is on the screen.
    active: Cell<Option<u32>>,
    recorder: RefCell<Option<audio::Recorder>>,
    /// Updates the recording time on the screen.
    ticking: RefCell<Option<glib::SourceId>>,
    player: RefCell<Option<(u64, audio::Player)>>,
    /// The letter it plays.
    heard: Cell<Option<(u32, u64)>>,
    /// How many times sound was cut off: anything decoded after that must not play.
    hushed: Cell<u32>,
    /// A recording is on its way into the chat and may still come back.
    sending: Cell<bool>,
    /// A one-time letter is being opened, and while this says so somebody still waits for it.
    wanted: RefCell<Option<Arc<AtomicBool>>>,
    /// The voices now in the chat, and our own recording.
    voices: RefCell<HashMap<u64, voice::Voice>>,
    /// The voices that stand on the open page of everything sent.
    listed: RefCell<HashSet<u64>>,
    /// Their pictures. `None` while they are made.
    waves: RefCell<HashMap<u64, Option<Vec<f32>>>>,
    /// The voice that is being read before it sounds.
    opening: Cell<Option<u64>>,
    /// The last notification: it must be taken off a screen that is not its own.
    said: RefCell<Option<adw::Toast>>,
    /// Done behind the lock. The entrance has one line for everything, so it is told once more inside. What is being sent
    /// keeps hold of it: the failure finds whoever comes back to this profile, even in another window.
    news: RefCell<News>,
    pictures: RefCell<HashMap<u64, chat::Photo>>,
    /// Small pictures of people and stories. `None` while they are read.
    faces: RefCell<HashMap<u64, Option<gdk::Texture>>>,
    renew: stories::Renew,
    /// Our photo is being changed.
    facing: Cell<bool>,
    /// Some letters on the screen are about stories.
    tales: Cell<bool>,
    members: RefCell<Option<groups::Members>>,
    /// The open question about an invitation, and the group.
    invited: RefCell<Option<(u32, adw::Dialog)>>,
    link: RefCell<Option<link::Link>>,
    /// Takes out of the open search what is not there any more.
    finding: RefCell<Option<Box<dyn Fn()>>>,
    /// The field of the open search.
    sought: glib::WeakRef<gtk::SearchEntry>,
}

const STYLE: &str = "
.bubble { padding: 8px 12px; border-radius: 14px; }
.mine { background: alpha(@accent_bg_color, 0.25); }
.theirs { background: alpha(@window_fg_color, 0.08); }
/* The time on a coloured background: the usual paleness cannot be read there. */
.bubble .dim-label { opacity: 0.8; }
.tight { padding: 0 6px; min-height: 24px; }
.emoji { font-size: 1.5em; padding: 4px; font-weight: normal; min-width: 0; min-height: 0; }
.emoji label { transition: transform 140ms cubic-bezier(0.2, 1.7, 0.4, 1); }
.emoji:hover label { transform: scale(1.22); }
.emoji.small { font-size: 1.1em; }
.smiles { background: none; }
.others { background: @popover_bg_color; border-radius: 12px; margin: 6px 2px 2px;
          box-shadow: 0 1px 6px alpha(black, 0.3); }
.smiles > child, .smiles > child:hover { padding: 0; background: none; }
/* The field and the buttons in it are one. */
.field { border-radius: 18px; background: alpha(@window_fg_color, 0.08); transition: box-shadow 150ms; }
.field:focus-within { box-shadow: inset 0 0 0 2px alpha(@accent_color, 0.6); }
.field > entry, .field > entry:focus-within { background: none; outline: none; box-shadow: none; padding: 0 2px; }
.field > menubutton > button { background: none; border-radius: 99px; min-width: 32px; padding: 0; margin: 1px; }
.field > menubutton > button:hover, .field > menubutton > button:checked {
    background: alpha(@window_fg_color, 0.1); }
/* Reactions lie over the edge of the letter. */
.reactions { transform: translateY(18px); }
.reacted { padding: 0 8px; min-height: 26px; border-radius: 13px; background: @popover_bg_color;
           box-shadow: 0 1px 4px alpha(black, 0.3); }
.reacted:checked { background: mix(@popover_bg_color, @accent_bg_color, 0.45); }
@keyframes pop { from { transform: scale(0.2); } }
.touched .reacted { animation: pop 420ms cubic-bezier(0.2, 1.7, 0.4, 1); }
@keyframes turned { from { opacity: 0; } }
.turned label { animation: turned 450ms ease-out; }
@keyframes fresh { from { opacity: 0; transform: translateY(18px); } }
.fresh { animation: fresh 300ms cubic-bezier(0.2, 1, 0.4, 1); }
.picture { padding: 0; border-radius: 8px; }
.bubble.bare { background: none; padding: 2px 4px; }
.instead { font-size: 64px; }
.one-sticker { padding: 2px; border-radius: 12px; }
.sets { border-top: 1px solid alpha(currentColor, 0.15); padding-top: 6px; }
.pages { margin: 0 6px; }
.pages > button { min-height: 26px; padding: 0 10px; }
.seal { padding: 4px 8px 4px 4px; margin: -2px; }
.over { padding: 4px 12px 4px 4px; border-radius: 99px; background: alpha(black, 0.6); color: white; }
.wave, .beacon { color: @accent_color; }
@keyframes calls { from { box-shadow: 0 0 0 0 alpha(@accent_bg_color, 0.6); }
                   40% { transform: scale(1.12); }
                   to { box-shadow: 0 0 0 14px alpha(@accent_bg_color, 0); } }
.calls { color: @accent_color; animation: calls 1500ms ease-out infinite; }
.sought { background: alpha(@accent_bg_color, 0.14); }
@keyframes on-air { to { opacity: 0.25; } }
.on-air { min-width: 12px; min-height: 12px; border-radius: 99px; background: @error_color;
          animation: on-air 700ms ease-in-out infinite alternate; }
/* The list of chats. */
.dot { min-width: 9px; min-height: 9px; margin: 1px; border-radius: 99px; background: #9a9996;
       border: 1px solid white; box-shadow: 0 0 0 1px black; }
.dot.online { background: #2ec27e; }
.badge { padding: 3px; border-radius: 99px; background: @popover_bg_color;
         box-shadow: 0 0 0 1px alpha(@window_fg_color, 0.25); }
.unread { min-width: 8px; min-height: 18px; padding: 0 5px; border-radius: 99px; font-size: 0.75em;
          font-weight: bold; background: @accent_bg_color; color: @accent_fg_color; }
.afloat.link, .add > button { border-radius: 99px;
       box-shadow: 0 4px 14px alpha(black, 0.32), 0 1px 4px alpha(black, 0.28); }
/* Not \"floating\": libadwaita calls its dialogs so. */
.afloat { margin: 14px; }
.afloat.link { margin: 0; padding: 4px; background: @popover_bg_color; }
/* As tall as the button beside it. */
.finger { min-width: 42px; min-height: 42px; }
.add > button { min-width: 52px; min-height: 52px; padding: 0; background: @accent_bg_color;
                color: @accent_fg_color; transition: transform 200ms; }
.add > button:hover { transform: scale(1.06); }
.add.small > button { min-width: 46px; min-height: 46px; }
/* Its own measure: with that of the theme the photo may not fit into the narrow column. */
.slim > row { margin: 2px 12px; padding: 5px 0; min-width: 0; border-radius: 14px; }
.add image { transition: transform 260ms cubic-bezier(0.2, 1.4, 0.4, 1); }
.add > button:checked image { transform: rotate(45deg); }
.choices button { padding: 6px 12px; font-weight: normal; }
.comes { animation: fresh 300ms cubic-bezier(0.2, 1, 0.4, 1); }
/* A photo is looked at in the dark. */
.studio sheet, .studio headerbar, toolbarview.studio { background: black; color: white; }
.studio .once { border: 2px solid white; min-width: 30px; min-height: 30px; padding: 0; }
.studio .once:checked { background: white; color: black; }
.hue > trough, .shade > trough { min-height: 14px; border-radius: 99px; }
.hue > trough { background-image: linear-gradient(to right, red, yellow, lime, cyan, blue, magenta, red); }
.hue highlight, .shade highlight { background: none; }
.quote { padding: 4px 8px; border-left: 3px solid @accent_color; border-radius: 6px;
         font-weight: normal; }
.ring { padding: 2px; border: 2px solid alpha(@window_fg_color, 0.3); }
.ring.new { border-color: @accent_color; }
.aimed, .bubble:focus-visible { outline: 2px solid @accent_color; }
.react { opacity: 0; transition: opacity 120ms; }
.bubble:hover .react, .react:focus-visible { opacity: 1; }
.bubble { transition: transform 150ms ease-out; }
.pulled-left { transform: translateX(-24px); }
.pulled-right { transform: translateX(24px); }
.beta { margin-top: 8px; padding: 3px 10px; border-radius: 99px;
        background: @accent_bg_color; color: @accent_fg_color; }
.fact { padding: 7px 14px; border-radius: 12px; transition: background 400ms; }
.fact .about { font-weight: normal; }
.fact.good image { color: @accent_color; }
.fact.bad image { color: @warning_color; }
.fact.good:checked { background: alpha(@accent_bg_color, 0.25); }
.fact.bad:checked { background: alpha(@warning_bg_color, 0.25); }
@keyframes arrives { from { opacity: 0; transform: translateY(28px); } }
.here .arrives { animation: arrives 520ms cubic-bezier(0.2, 1.25, 0.35, 1) both; }
.words { font-family: monospace; font-size: 1.1em; }
/* What has been sent. */
.shelf { padding: 8px 4px; border-radius: 12px; }
.tile { border-radius: 10px; background: alpha(@window_fg_color, 0.08); }
.tile picture { transition: transform 260ms cubic-bezier(0.2, 1, 0.4, 1); }
button:hover > .tile picture { transform: scale(1.06); }
/* Something is held over the chat. */
.ground { transition: transform 220ms cubic-bezier(0.2, 1, 0.4, 1), opacity 180ms; }
.ground-of:drop(active) { box-shadow: none; }
.ground.aside { transform: scale(0.97); opacity: 0.35; }
.landing { margin: 14px; border-radius: 22px; border: 2px dashed @accent_color;
           background: alpha(@accent_bg_color, 0.12); color: @accent_color; }
@keyframes bobs { to { transform: translateY(10px); } }
.landing image { animation: bobs 620ms ease-in-out infinite alternate; }
.more { padding: 2px 8px; margin-left: -8px; min-height: 0; color: @accent_color; font-weight: normal; }
.more:dir(rtl) { margin-left: 0; margin-right: -8px; }
/* The pinned letters over the chat. */
.pinned { padding: 2px 6px; border-bottom: 1px solid alpha(@window_fg_color, 0.12); }
.pinned label { font-weight: normal; }
.pinned .caption-heading { color: @accent_color; font-weight: bold; }
.mark { min-width: 3px; min-height: 5px; border-radius: 99px; background: alpha(@accent_color, 0.3);
        transition: background 200ms; }
.mark.now { background: @accent_color; }
.event { padding: 2px 10px; min-height: 0; font-weight: normal; }
/* A list that is ticked. */
.point { padding: 4px 0; }
.point > check { border-radius: 99px; transition: background 200ms, border-color 200ms, transform 200ms; }
.point:checked > check { animation: pop 380ms cubic-bezier(0.2, 1.7, 0.4, 1); }
.point.theirs > check { background: alpha(@window_fg_color, 0.35); color: @window_bg_color; }
.point label { transition: opacity 200ms; }
.point:checked label { opacity: 0.6; text-decoration: line-through; }
.who { padding: 0 2px; min-width: 0; min-height: 26px; }
.face { border-radius: 99px; box-shadow: 0 0 0 2px @popover_bg_color; }
.pops { animation: pop 380ms cubic-bezier(0.2, 1.7, 0.4, 1); }
.more-faces { min-width: 22px; min-height: 22px; border-radius: 99px; font-weight: bold;
              background: @popover_bg_color; box-shadow: 0 1px 3px alpha(black, 0.35); }
.box { min-width: 14px; min-height: 14px; border-radius: 99px;
       border: 2px solid alpha(@window_fg_color, 0.3); }
";

/// The database given instead of the usual one. `--help` is not the name of a file.
pub fn given() -> Option<std::ffi::OsString> {
    std::env::args_os().nth(1).filter(|given| !given.as_encoded_bytes().starts_with(b"-"))
}

/// Our emoji lie beside the program. Without them there are those of the system, as on Windows and macOS.
#[cfg(target_os = "linux")]
fn take_emoji() {
    let beside = |exe: std::path::PathBuf| {
        let file = exe.parent()?.parent()?.join("share/pwnger/PwngerEmoji.ttf");
        file.is_file().then_some(file)
    };
    let own = std::env::current_exe().ok().and_then(beside);
    #[cfg(debug_assertions)]
    let own = own.or_else(|| {
        let file =
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../core/crates/emoji/font/PwngerEmoji.ttf");
        Some(file.into())
    });
    own.iter().for_each(|file| {
        msgr_emoji::font::take(file);
    });
}

pub fn application(config: Config) -> adw::Application {
    #[cfg(target_os = "linux")]
    take_emoji();
    let alone = gio::ApplicationFlags::NON_UNIQUE;
    let app = adw::Application::builder()
        .application_id("com.pwnall.pwnger")
        .flags(if config.single { gio::ApplicationFlags::empty() } else { alone })
        .build();
    // A second launch and a press on a notification show the same window. There may be none any more: the program still
    // finishes what was begun in it.
    app.connect_activate(move |app| match app.active_window() {
        Some(window) => window.present(),
        None => drop(App::open(app, config.clone())),
    });
    app.connect_shutdown(|_| msgr_core::db::finish_erasing());
    app
}

impl App {
    /// Opens the window on the profile that was used last.
    fn open(app: &adw::Application, config: Config) -> Rc<Self> {
        Self::open_profile(app, config, None)
    }

    fn open_profile(app: &adw::Application, config: Config, number: Option<u32>) -> Rc<Self> {
        let settings = settings::Settings::load(&config.settings);
        let all = profiles::all(&config.db);
        let last = Some(settings.profile).filter(|last| all.contains(last));
        let profile = number.or(last).or(all.first().copied()).unwrap_or(1);
        let db = profiles::place(&config.db, profile);
        // The window it takes the place of, if there is one.
        let (width, height) = app.active_window().map_or((920, 640), |old| old.default_size());
        tr::choose(settings.language);
        // GTK 4.14 on Wayland without the settings of GNOME: libadwaita would make everything as narrow as it can be.
        if let Some(screen) = gtk::Settings::default().filter(|screen| screen.gtk_xft_dpi() <= 0) {
            screen.set_gtk_xft_dpi(96 * 1024);
        }
        gtk::Window::set_default_icon_name("com.pwnall.pwnger");
        // Another profile or language opens another window in the same program.
        static STYLED: Once = Once::new();
        STYLED.call_once(|| {
            let css = gtk::CssProvider::new();
            css.load_from_string(&(STYLE.to_owned() + &welcome::delays()));
            if let Some(display) = gdk::Display::default() {
                let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
                gtk::style_context_add_provider_for_display(&display, &css, priority);
            }
            if cfg!(target_os = "macos") {
                name_fonts();
            }
        });
        let pages = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade);
        let pages = pages.hhomogeneous(false);
        let pages = pages.build();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&pages));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Pwnger")
            .default_width(width)
            .default_height(height)
            .width_request(360)
            // As GNOME asks of what is also used on a phone: one on its side has no more.
            .height_request(294)
            .content(&toasts)
            .build();
        icons::hold(&window);
        let (start, contacts, chat) =
            (start::Start::new(), contacts::Contacts::new(), chat::Chat::new());
        let split =
            adw::NavigationSplitView::builder().sidebar(&contacts.page).content(&chat.page).build();
        let most =
            |of, length| adw::BreakpointCondition::new_length(of, length, adw::LengthUnit::Px);
        let small = || {
            let film = &start.welcome.film;
            ["content-width", "content-height"]
                .map(|side| (film.upcast_ref::<glib::Object>(), side, 132.to_value()))
        };
        let truth = start.welcome.truth.upcast_ref::<glib::Object>();
        // A phone on its side: what a page says and its buttons are next to one another. The last one that fits is the one
        // that works, so a narrow window stays narrow over a keyboard.
        let flat = adw::Breakpoint::new(most(adw::BreakpointConditionLengthType::MaxHeight, 440.0));
        let across = gtk::Orientation::Horizontal.to_value();
        for frame in &start.welcome.frames {
            flat.add_setter(frame, "orientation", Some(&across));
            flat.add_setter(frame, "homogeneous", Some(&true.to_value()));
        }
        for side in ["width-request", "height-request"] {
            flat.add_setter(&start.welcome.emblem, side, Some(&104.to_value()));
        }
        flat.add_setter(&start.welcome.look, "size", Some(&72.to_value()));
        let narrow =
            adw::Breakpoint::new(most(adw::BreakpointConditionLengthType::MaxWidth, 640.0));
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        let down = gtk::Orientation::Vertical.to_value();
        for point in [&flat, &narrow] {
            point.add_setter(truth, "orientation", Some(&down));
            point.add_setter(truth, "homogeneous", Some(&false.to_value()));
            for (film, side, length) in small() {
                point.add_setter(film, side, Some(&length));
            }
        }
        window.add_breakpoint(flat);
        window.add_breakpoint(narrow);
        pages.add_named(&start.page, Some("start"));
        pages.add_named(&split, Some("main"));

        let app = Rc::new(Self {
            config,
            profile,
            db,
            settings: RefCell::new(settings),
            window,
            toasts,
            pages,
            split,
            start,
            contacts,
            chat,
            session: RefCell::default(),
            covered: Cell::default(),
            alive: RefCell::default(),
            asking: RefCell::default(),
            asked: Cell::default(),
            touched: Cell::new(guard::uptime()),
            #[cfg(target_os = "linux")]
            watching: RefCell::default(),
            unread: RefCell::default(),
            cut_off: RefCell::default(),
            turns: Cell::default(),
            choosing: Cell::default(),
            picker: RefCell::default(),
            showing: RefCell::default(),
            quoted: Cell::default(),
            doubles: Cell::default(),
            opened: RefCell::default(),
            unsaved: RefCell::default(),
            unlisted: RefCell::default(),
            current: Cell::default(),
            active: Cell::default(),
            recorder: RefCell::default(),
            ticking: RefCell::default(),
            player: RefCell::default(),
            heard: Cell::default(),
            hushed: Cell::default(),
            sending: Cell::default(),
            wanted: RefCell::default(),
            finding: RefCell::default(),
            sought: glib::WeakRef::new(),
            voices: RefCell::default(),
            waves: RefCell::default(),
            opening: Cell::default(),
            said: RefCell::default(),
            news: RefCell::default(),
            pictures: RefCell::default(),
            listed: RefCell::default(),
            faces: RefCell::default(),
            renew: RefCell::default(),
            facing: Cell::default(),
            tales: Cell::default(),
            members: RefCell::default(),
            invited: RefCell::default(),
            link: RefCell::default(),
        });
        app.connect_start();
        app.connect_welcome();
        app.connect_contacts();
        app.connect_chat();
        app.connect_letters();
        app.connect_pins();
        app.start.whose.set_label(&profiles::title(app.profile));
        app.connect_profiles(&app.start.profiles);
        app.guard();
        app.window.connect_is_active_notify({
            let app = Rc::downgrade(&app);
            move |_| {
                let Some(app) = app.upgrade() else { return };
                if app.window.is_active() {
                    if let Some(client) = app.client() {
                        client.hasten();
                    }
                    // What came while the window was aside is read now.
                    app.renew_messages();
                    app.welcome_back();
                } else {
                    app.away_from_finger();
                    app.veil();
                }
                // A story stops and goes on with the window.
                app.renew_open();
                app.notify_unread();
            }
        });
        // Letters that arrived under a dialog are seen once it is gone, and what is for one viewing is always hidden.
        let turned = app.act(|app| {
            app.conceal();
            app.saw();
            // What a dialog above the settings has changed is seen in them.
            let settings = app.renew.borrow().get("settings").cloned();
            settings.iter().for_each(|draw| draw());
        });
        app.window.connect_visible_dialog_notify(move |window| {
            turned();
            window.visible_dialog().iter().for_each(dialogs::close_by_miss);
        });
        glide::connect(&app.window);
        keys::connect(&app.window);
        keys::once(&app.window);
        app.alive.replace(Some(app.clone()));
        app.window.connect_close_request({
            let app = Rc::downgrade(&app);
            move |_| {
                let Some(app) = app.upgrade() else { return glib::Propagation::Proceed };
                if app.step_out() {
                    return glib::Propagation::Stop;
                }
                // Once closed, the keys are wiped.
                app.close_session();
                app.alive.take();
                glib::Propagation::Proceed
            }
        });
        app.show_start();
        app.window.present();
        app
    }

    /// A handler that does not own the window: otherwise a closed one would stay in memory.
    fn act(self: &Rc<Self>, run: impl Fn(&Rc<Self>) + 'static) -> impl Fn() + 'static {
        let app = Rc::downgrade(self);
        move || {
            if let Some(app) = app.upgrade() {
                run(&app);
            }
        }
    }

    /// The open database, unless the window is locked.
    fn client(&self) -> Option<Arc<Client>> {
        self.resident().filter(|_| !self.covered.get())
    }

    /// The same behind the lock too, for what goes on there without showing anything.
    fn resident(&self) -> Option<Arc<Client>> {
        self.session.borrow().as_ref().map(|s| s.client.clone())
    }

    fn toast(&self, text: &str) {
        // A new notification replaces the previous one: from a queue it would pop up on the wrong screen.
        self.hush();
        // Forms have their own place for words: a popup would cover the buttons.
        let top = self.top_dialog();
        let form = top.as_ref().and_then(|d| d.child()?.last_child());
        let start = self.pages.visible_child_name().is_some_and(|n| n == "start");
        let notice = form.and_downcast::<gtk::Label>();
        let prefs = top.and_downcast::<adw::PreferencesDialog>();
        let login = || self.start.place().cloned().filter(|_| start);
        if let Some(notice) = notice {
            // Beside what has gathered and is told here until the form closes.
            // What waits behind the lock is not for the forms of the entrance.
            let mut all =
                self.client().map_or_else(Vec::new, |_| self.news.borrow().borrow().clone());
            all.extend((!text.is_empty()).then_some(text));
            return notice.set_label(&all.join("\n"));
        }
        if let Some(notice) = login() {
            return notice.set_label(text);
        }
        // What failed behind a locked screen waits for whoever comes back.
        let timeout = if start { 0 } else { 5 };
        // Libadwaita cuts a title off at the end of its only line, and a phone is narrow.
        let words = gtk::Label::builder().label(text).wrap(true).xalign(0.0);
        let words =
            words.wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["heading"]).build();
        let toast = adw::Toast::builder().custom_title(&words).timeout(timeout).build();
        // For its own title it would do this itself.
        let window: &gtk::Window = self.window.upcast_ref();
        window.announce(text, gtk::AccessibleAnnouncementPriority::Medium);
        match prefs {
            Some(prefs) => prefs.add_toast(toast.clone()),
            None => self.toasts.add_toast(toast.clone()),
        }
        self.said.replace(Some(toast));
    }

    fn hush(&self) {
        if let Some(toast) = self.said.take() {
            toast.dismiss();
        }
    }

    /// Shows the error, if there is one.
    fn check<T>(self: &Rc<Self>, result: Result<T, ClientError>) -> Option<T> {
        let report = |e| {
            if e == ClientError::Db(DbError::Erased) {
                // The duress password was given: there is nothing more to show.
                self.sign_out();
            }
            self.toast(tr::error(e));
        };
        result.map_err(report).ok()
    }

    /// Heavy work off the interface thread, with the result back on it. If the window was locked in the
    /// meantime, the result is shown to nobody.
    fn background<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        self.background_or(work, then, |_, _| ());
    }

    /// The same for what is being sent: if it fails behind the lock, they are told so, or they would think it has gone.
    fn sends<T: Send + 'static, E: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce() -> Result<T, E> + Send + 'static,
        then: impl FnOnce(&Rc<Self>, Result<T, E>) + 'static,
    ) {
        self.tells(tr("Something could not be sent while the window was locked"), work, then);
    }

    /// The same for a file the person has chosen a place for: they would count on it.
    fn saves(
        self: &Rc<Self>,
        work: impl FnOnce() -> Result<(), ClientError> + Send + 'static,
        words: &'static str,
    ) {
        let lost = tr("Something could not be saved while the window was locked");
        self.tells(lost, work, move |app, saved| {
            if app.check(saved).is_some() {
                app.toast(words);
            }
        });
    }

    /// With `words` for a failure behind the lock.
    fn tells<T: Send + 'static, E: Send + 'static>(
        self: &Rc<Self>,
        words: &'static str,
        work: impl FnOnce() -> Result<T, E> + Send + 'static,
        then: impl FnOnce(&Rc<Self>, Result<T, E>) + 'static,
    ) {
        let late = self.later(words);
        self.background_or(work, then, move |app, done| {
            if done.is_err() {
                late(app);
            }
        });
    }

    /// What tells of a failure once the window was locked.
    fn later(&self, words: &'static str) -> impl FnOnce(&Rc<Self>) + 'static {
        let (sender, news) = (self.weak(), self.news.borrow().clone());
        move |app| {
            // Nobody else is told: another profile may have come meanwhile.
            let ours = |now: Arc<Client>| sender.ptr_eq(&Arc::downgrade(&now));
            let here = app.resident().is_some_and(ours) && !app.covered.get();
            add_news(&news, words);
            if here {
                app.tell_news();
            }
        }
    }

    fn background_or<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&Rc<Self>, T) + 'static,
        late: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        let app = self.clone();
        let before = self.turns.get();
        // The program does not end in the middle of it when its last window is closed.
        let hold = gio::Application::default().map(|program| program.hold());
        glib::spawn_future_local(async move {
            let Ok(done) = gio::spawn_blocking(work).await else { return };
            let _hold = hold;
            if app.turns.get() == before {
                then(&app, done);
            } else if !app.forget_erased() {
                late(&app, done);
            }
        });
    }

    /// The duress password was typed just before the window was locked: what it has erased must not go on behind the lock.
    fn forget_erased(self: &Rc<Self>) -> bool {
        let gone = self.resident().is_some_and(|now| now.is_erased());
        // If it was given at the lock itself, that goes on with the new one.
        if gone && !self.start.is_busy() {
            self.sign_out();
        }
        gone
    }

    /// The same for a button, or for all of a dialog that has several. A second press would do it again, and its refusal
    /// would cover the first answer.
    fn background_by<T: Send + 'static>(
        self: &Rc<Self>,
        button: &impl IsA<gtk::Widget>,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        self.background_by_or(button, work, then, |_, _| ());
    }

    fn background_by_or<T: Send + 'static>(
        self: &Rc<Self>,
        button: &impl IsA<gtk::Widget>,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&Rc<Self>, T) + 'static,
        late: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        button.set_sensitive(false);
        // It must not outlive its dialog: libadwaita 1.5 would write into the freed one then.
        let button = button.upcast_ref::<gtk::Widget>().downgrade();
        let back = move |app: &Rc<Self>, done| {
            button.upgrade().iter().for_each(|button| button.set_sensitive(true));
            then(app, done);
        };
        self.background_or(work, back, late);
    }

    fn open_session(self: &Rc<Self>, client: Client) {
        self.hush();
        let client = Arc::new(client);
        client.speaks(self.speaks());
        let mut events = client.events();
        let task = self.config.runtime.spawn({
            let client = client.clone();
            async move {
                // shortcut: BlueZ only, other systems exchange nearby over the local network until they get their own.
                #[cfg(target_os = "linux")]
                tokio::join!(client.run(), msgr_bluetooth::run(client.clone()));
                #[cfg(not(target_os = "linux"))]
                client.run().await;
            }
        });
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            use tokio::sync::broadcast::error::RecvError;
            let mut known = Default::default();
            loop {
                let event = events.recv().await;
                let Some(app) = app.upgrade() else { return };
                match &event {
                    Ok(Event::Status | Event::Languages) => {}
                    Ok(Event::Messages(id)) => app.contacts.forget(Some(*id)),
                    _ => app.contacts.forget(None),
                }
                if !matches!(event, Ok(Event::Status | Event::Languages) | Err(RecvError::Closed)) {
                    // How many letters wait to be sent. They go with a chat that is removed or hidden, too.
                    app.show_status();
                    if let Some(prune) = &*app.finding.borrow() {
                        prune();
                    }
                }
                match event {
                    Ok(Event::Messages(id)) if app.current.get() == Some(id) => {
                        app.renew_messages();
                        app.renew_timer();
                        // The last letter stands in the list too.
                        app.show_contacts();
                    }
                    Ok(Event::Status) => {
                        app.show_status();
                        app.tongues_changed();
                    }
                    Ok(Event::Languages) => app.tongues_changed(),
                    // Of another chat: a file that is on its way there says so many times a minute.
                    Ok(Event::Messages(_)) => app.show_contacts(),
                    Ok(_) => {
                        // Read before the header is drawn: a name that comes in between is noticed the next time.
                        let names = app.known();
                        app.show_contacts();
                        // They stand in quotes, notices and groups too. Among stories everything is drawn anew anyway.
                        if known != names && !app.tales.get() {
                            app.show_messages();
                        }
                        known = names;
                        app.stories_changed();
                    }
                    // We fell behind: read everything again.
                    Err(RecvError::Lagged(_)) => {
                        app.show_contacts();
                        app.show_messages();
                        app.stories_changed();
                        app.renew_timer();
                    }
                    Err(RecvError::Closed) => return,
                }
                app.notify_unread();
            }
        });
        self.session.replace(Some(Session { client, task }));
        self.turns.set(self.turns.get().wrapping_add(1));
        self.unread.take();
        self.cut_off.take();
        if self.settings.borrow().profile != self.profile {
            self.change_settings(|s| s.profile = self.profile);
        }
        self.come_in();
    }

    /// Shows the chats of the database that has been opened or uncovered.
    fn come_in(self: &Rc<Self>) {
        self.touched.set(guard::uptime());
        // First: whatever fails below is told here, or takes us back to the entrance.
        self.pages.set_visible_child_name("main");
        self.show_status();
        self.select(None);
        // What has gathered would take the place of an error that was told by itself.
        for done in [self.draw_contacts(), self.save_again()] {
            match done {
                Err(e) if e != ClientError::Db(DbError::Erased) => {
                    add_news(&self.news.borrow(), tr::error(e));
                }
                done => _ = self.check(done),
            }
        }
        if self.client().is_some() {
            self.tell_news();
        }
    }

    /// All at once: each is the only word about its matter, and the window may be locked again at any moment. One that comes
    /// while they are on the screen joins them.
    fn tell_news(&self) {
        let news = self.news.borrow().clone();
        let all = news.take();
        if all.is_empty() {
            return;
        }
        self.toast(&all.join("\n"));
        if let Some(toast) = self.said.borrow().as_ref() {
            news.replace(all);
            toast.connect_dismissed(move |_| _ = news.take());
        } else if let Some(form) = self.top_dialog() {
            news.replace(all);
            form.connect_closed(move |_| _ = news.take());
        }
    }

    /// About a new message while the window is out of sight. The name and the text only if the person decided so.
    fn notify_unread(&self) {
        let program = self.window.application();
        let (Some(client), Some(app)) = (self.resident(), program) else { return };
        let (Ok(all), Ok(groups)) = (client.contacts(), client.groups()) else { return };
        let Ok(channels) = client.channels() else { return };
        // Say nothing about a hidden chat, even while it is revealed.
        let counts = all.iter().map(|c| (c.id, c.unread, c.hidden));
        let counts = counts.chain(groups.iter().map(|g| (g.id, g.unread, g.hidden)));
        let counts = counts.chain(channels.iter().map(|c| (c.id, c.unread, c.hidden)));
        let now: HashMap<_, _> =
            counts.filter(|c| !c.2).map(|(id, unread, _)| (id, unread)).collect();
        // Over a locked window nobody sees that something has come.
        let seen = self.window.is_active() && !self.covered.get();
        let quiet = seen || now.values().all(|n| *n == 0);
        let before = self.unread.replace(now.clone());
        if quiet {
            return app.withdraw_notification("unread");
        }
        let grown = |(id, n): (&u32, &u32)| (before.get(id).unwrap_or(&0) < n).then_some(*id);
        let Some(id) = now.iter().find_map(grown) else { return };
        // The lock would hide nothing if the desktop showed names and texts beside it.
        let most = if self.covered.get() { 1 } else { 3 };
        let kind = self.settings.borrow().notify.min(most);
        if kind == 0 {
            return;
        }
        let name = self.name_of(id).filter(|_| kind > 1);
        let last = client.newest(id).ok().flatten();
        // The desktop keeps notifications: a disappearing letter would stay there.
        let text = last.filter(|m| kind > 2 && m.fading.is_none()).map(|m| chat::gist(&m.body));
        // The desktop may interpret markup: other people's text must not bring any.
        let plain = |t: String| t.replace('<', "‹").replace('&', "＆");
        let title = name.map_or_else(|| "Pwnger".into(), plain);
        let note = gio::Notification::new(&title);
        let text = text.filter(|t| !t.is_empty()).map(plain);
        note.set_body(Some(&text.unwrap_or_else(|| tr("New message").into())));
        app.send_notification(Some("unread"), &note);
    }

    /// Whether they were saved too: until the end of the program they hold anyway.
    fn change_settings(&self, change: impl FnOnce(&mut settings::Settings)) -> bool {
        change(&mut self.settings.borrow_mut());
        let saved = self.settings.borrow().save(&self.config.settings).is_ok();
        if !saved {
            self.toast(tr("The settings were not saved"));
        }
        saved
    }

    /// Labels are set when the window is created, so it is opened anew.
    fn switch_language(self: &Rc<Self>, tag: &'static str) -> Option<Rc<Self>> {
        let before = self.settings.borrow().language;
        if self.change_settings(|s| s.language = tag) {
            return self.give_way(self.profile);
        }
        // The new window would read the old language, and the reason would go with this one.
        self.settings.borrow_mut().language = before;
        self.start.show_language(before);
        None
    }

    /// What is ours in the clipboard is a link of an invitation, a piece of a chat or the recovery words.
    fn forget_copied(&self) {
        let display = WidgetExt::display(&self.window);
        for clipboard in [display.clipboard(), display.primary_clipboard()] {
            if clipboard.is_local() {
                let _ = clipboard.set_content(gdk::ContentProvider::NONE);
            }
        }
    }

    /// The one that stays on top: libadwaita 1.5 also calls a dialog visible that is closing already.
    pub(crate) fn top_dialog(&self) -> Option<adw::Dialog> {
        let all = self.window.dialogs();
        all.iter::<adw::Dialog>().flatten().filter(|d| !d.has_css_class(GOING)).last()
    }

    fn close_dialogs(&self) {
        let open: Vec<_> = self.window.dialogs().iter::<adw::Dialog>().flatten().collect();
        open.iter().rev().for_each(put_away);
    }

    /// Nothing of the chats stays on the screen or in the caches.
    fn clear_away(&self) {
        self.hush();
        // A dialog that closes draws the chat under it anew and brings up the next photo: for nobody any more.
        self.listed.take();
        self.chat.drop_photos();
        // First: what a dialog says about its closing must show that it was not the person who closed it.
        self.turns.set(self.turns.get().wrapping_add(1));
        self.close_dialogs();
        self.shut();
        self.renew.take();
        self.choosing.set(None);
        // It names the file, and nobody waits for the answer any more.
        self.picker.borrow().cancel();
        self.unwanted();
        self.sending.set(false);
        self.stop_recording();
        if self.let_go() {
            let words = tr("Something could not be sent while the window was locked");
            add_news(&self.news.borrow(), words);
        }
        self.stop_sound();
        self.voices.take();
        self.waves.take();
        self.pictures.take();
        self.faces.take();
        self.opened.take();
        // The window is covered now whatever happens.
        if self.keep_draft().is_err() {
            self.put_by();
        }
        self.current.set(None);
        if let Some(client) = self.resident().filter(|_| self.active.take().is_some()) {
            client.set_active(None);
        }
        self.chat.clear();
        self.contacts.clear();
        self.forget_copied();
        if let Some(app) = self.window.application() {
            app.withdraw_notification("unread");
        }
    }

    fn closing(&self) -> Weak<Client> {
        CLOSING.with_borrow(|all| all.get(&self.db).cloned()).unwrap_or_default()
    }

    /// Wipes the keys, the database and everything shown from memory.
    fn close_session(&self) {
        self.clear_away();
        self.unask_finger();
        self.news.take();
        self.covered.set(false);
        self.facing.set(false);
        // The last chance: there is nowhere to keep it after that.
        let _ = self.save_again();
        self.unsaved.take();
        self.unlisted.take();
        if let Some(Session { client, task }) = self.session.take() {
            task.abort();
            CLOSING.with_borrow_mut(|all| all.insert(self.db.clone(), Arc::downgrade(&client)));
            // The database closes when all exchanges have stopped: that is not waited for on the window thread.
            drop(client);
        }
    }
}

/// A dialog that is closing already.
pub(crate) const GOING: &str = "going";

/// Empties a field for whoever comes next. What has been rubbed out in it by hand must not come back with Ctrl+Z either: GTK
/// forgets that only together with a text it takes away itself.
pub(crate) fn wipe(field: &impl IsA<gtk::Editable>) {
    field.set_enable_undo(false);
    field.set_text("");
    field.set_enable_undo(true);
}

/// For whoever opens these chats the next time.
fn add_news(news: &RefCell<Vec<&'static str>>, words: &'static str) {
    let mut news = news.borrow_mut();
    if !news.contains(&words) {
        news.push(words);
    }
}

/// Closes a dialog without asking. Libadwaita forgets that for one that has not opened yet, two frames after `present`,
/// and it would come up over whatever stands there by then, the locked screen included. In a window that is out of sight
/// nothing is mapped, and nobody can tell one that is open from one that has been forgotten there.
pub(crate) fn put_away(dialog: &adw::Dialog) {
    dialog.add_css_class(GOING);
    let seen = dialog.root().is_some_and(|window| window.is_mapped());
    if let Some(child) = dialog.child().filter(|child| !child.is_mapped()) {
        let dialog = dialog.downgrade();
        child.connect_map(move |_| {
            let dialog = dialog.clone();
            // Not at once: it is in the middle of opening.
            glib::idle_add_local_once(move || {
                dialog.upgrade().iter().for_each(|d| d.force_close());
            });
        });
        if seen {
            return;
        }
    }
    dialog.force_close();
}

/// Focus for something just built. It has no layout yet: a view that goes to it would jump to its top.
fn focus_in_place(widget: &impl IsA<gtk::Widget>) {
    let view = widget.ancestor(gtk::Viewport::static_type()).and_downcast::<gtk::Viewport>();
    let height = view.as_ref().and_then(ScrollableExt::vadjustment);
    let at = height.as_ref().map(AdjustmentExt::value);
    view.iter().for_each(|view| view.set_scroll_to_focus(false));
    widget.grab_focus();
    view.iter().for_each(|view| view.set_scroll_to_focus(true));
    // A list box goes to its row by itself.
    height.iter().zip(at).for_each(|(height, at)| height.set_value(at));
}

/// An icon button with a label for the mouse and the screen reader.
fn icon_button(name: &str, icon: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::builder().name(name).icon_name(icon).tooltip_text(label).build();
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}
