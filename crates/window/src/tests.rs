//! A real window on X11 and Wayland: the test presses buttons, the peer answers through the test bed.
//! Screenshots: `MSGR_SHOTS=<folder> cargo test pictures_for`, the folder must exist.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use msgr_core::client::Status;
use msgr_core::identity::Seed;
use msgr_core::media::{MAX_PICTURE, decode_voice, encode_voice, prepare_photo, read_most};
use msgr_core::model::{
    Attached, Body, Kind, Message, MessageStatus, Reacted, Spot, Standing, Sticker, Ticked,
};
use msgr_core::sets::Pack;
use msgr_core::styled::{BOLD, HIDDEN, ITALIC, Run, STRIKE};
use msgr_net::local::Local;
use msgr_net::net::{Net, State};
use msgr_net::text::encode_link;
use msgr_words::first::{consent, facts, slogan};
use zeroize::Zeroizing;

use super::*;
use crate::tr::fill;

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("msgr-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs `scenario` in a separate process: GTK has one display and one language per process.
fn run_scenario(scenario: &str, dir: &Path, language: &str, port: u16, display: &[(&str, String)]) {
    // Files stand in for the microphone and the speaker.
    let tone: Vec<u8> = (0..48_000)
        .flat_map(|i| (((i as f32 * 0.2).sin() * 9000.0) as i16).to_le_bytes())
        .collect();
    std::fs::write(dir.join("mic.raw"), tone).unwrap();
    let asound = format!(
        "pcm.!default {{ type file slave.pcm {{ type null }} format raw file \"{0}/speaker.raw\" \
         infile \"{0}/mic.raw\" }}\nctl.!default {{ type hw card 0 }}\n",
        dir.display()
    );
    std::fs::write(dir.join("asound.conf"), asound).unwrap();
    // Our own D-Bus instead of the real ones: both session and system.
    let mut bus = Command::new("dbus-daemon");
    bus.args(["--session", "--nofork", "--print-address=1"]).stdout(Stdio::piped());
    let mut bus = Server(bus.stderr(Stdio::null()).spawn().unwrap());
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("tests::{scenario}"), "--ignored", "--nocapture"])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .envs(display.iter().map(|(k, v)| (k, v)))
        .env("ALSA_CONFIG_PATH", dir.join("asound.conf"))
        .env("DBUS_SESSION_BUS_ADDRESS", address.trim())
        .env("DBUS_SYSTEM_BUS_ADDRESS", address.trim())
        .env("GSETTINGS_BACKEND", "memory")
        .env("LANGUAGE", language)
        .env("LC_ALL", "C.UTF-8")
        .env("GSK_RENDERER", "cairo")
        .env("GTK_A11Y", "none")
        .env("MSGR_TEST_DIR", dir)
        .env("MSGR_TEST_PORT", port.to_string())
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
    std::fs::remove_dir_all(dir).unwrap();
}

fn on_x11(scenario: &str, language: &str, port: u16) {
    on_screen(scenario, language, port, "1000x720x24");
}

fn on_screen(scenario: &str, language: &str, port: u16, size: &str) {
    let dir = temp(&format!("{scenario}-{port}"));
    let mut server = Command::new("Xvfb");
    server.args(["-displayfd", "1", "-screen", "0", size, "-nolisten", "tcp"]);
    let mut server = Server(server.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
    let mut number = String::new();
    BufReader::new(server.0.stdout.take().unwrap()).read_line(&mut number).unwrap();
    let display = format!(":{}", number.trim());
    let display = [("DISPLAY", display), ("GDK_BACKEND", "x11".into())];
    run_scenario(scenario, &dir, language, port, &display);
}

#[test]
fn window_on_x11_in_russian() {
    on_x11("scenario", "ru", 29100);
}

#[test]
fn desk_on_x11_in_russian() {
    on_x11("desk", "ru", 29200);
}

#[test]
fn accounts_on_x11_in_russian() {
    on_x11("accounts", "ru", 29180);
}

/// PinePhone, Librem 5 and others: 360 × 720 points, and on its side.
#[test]
fn phone_upright_in_russian() {
    on_screen("phone", "ru", 29500, "360x720x24");
}

#[test]
fn phone_on_its_side_in_english() {
    on_screen("phone", "en", 29550, "720x360x24");
}

#[test]
fn stories_on_x11_in_russian() {
    on_x11("tales", "ru", 29300);
}

/// The pictures of the public README: window.png and window.ru.png.
#[test]
fn pictures_for_the_readme() {
    for (language, port) in [("en", 29400), ("ru", 29450)] {
        on_screen("poster", language, port, "1180x960x24");
    }
}

/// Arabic is written from the right: the whole window is turned around.
#[test]
fn window_in_the_other_languages() {
    let all = ["es", "hi", "ar", "zh", "fr", "pt", "uk", "cs", "de", "vi", "ja", "sw", "it"];
    // Four windows at a time are enough for one computer.
    for (some, first) in all.chunks(4).zip((29600..).step_by(200)) {
        std::thread::scope(|now| {
            for (language, port) in some.iter().zip((first..).step_by(50)) {
                now.spawn(move || on_x11("poster", language, port));
            }
        });
    }
}

#[test]
fn closed_windows_leave_memory() {
    on_x11("leaks", "en", 29250);
}

#[test]
fn window_on_wayland_in_english() {
    let dir = temp("wayland");
    let runtime = dir.join("run");
    std::fs::create_dir_all(&runtime).unwrap();
    let mut server = Command::new("weston");
    server.args(["--backend=headless", "--socket=msgr-test", "--idle-time=0"]);
    server.env("XDG_RUNTIME_DIR", &runtime).stdout(Stdio::null()).stderr(Stdio::null());
    let _server = Server(server.spawn().unwrap());
    let start = Instant::now();
    while !runtime.join("msgr-test").exists() {
        assert!(start.elapsed() < Duration::from_secs(10), "weston did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    let display = [
        ("WAYLAND_DISPLAY", "msgr-test".into()),
        ("XDG_RUNTIME_DIR", runtime.display().to_string()),
        ("GDK_BACKEND", "wayland".into()),
    ];
    run_scenario("scenario", &dir, "en", 29150, &display);
}

// --- scenario helpers ---

fn pump() {
    // On a slow machine the next frame is due before this one is drawn, and there is always something to do.
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(100)
        && glib::MainContext::default().iteration(false)
    {}
    std::thread::sleep(Duration::from_millis(5));
}

#[track_caller]
fn until<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        pump();
        if let Some(t) = ready() {
            return t;
        }
        // More of it on a slow machine or under a memory checker.
        let patience = std::env::var("MSGR_PATIENCE").ok().and_then(|n| n.parse().ok());
        if start.elapsed() > Duration::from_secs(20) * patience.unwrap_or(1) {
            picture(&format!("vain-{}", what.replace('/', " ")));
            panic!("waited in vain: {what}");
        }
    }
}

/// The whole screen into `MSGR_SHOTS`.
fn picture(name: &str) {
    let (Some(dir), Ok(display)) = (std::env::var_os("MSGR_SHOTS"), std::env::var("DISPLAY"))
    else {
        return;
    };
    let file = Path::new(&dir).join(format!("{name}.png"));
    let mut import = Command::new("import");
    import.args(["-display", &display, "-window", "root"]).arg(file);
    assert!(import.status().unwrap().success());
}

fn walk(root: &gtk::Widget, visit: &mut dyn FnMut(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    if visit(root) {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = walk(&c, visit) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

impl App {
    fn find<W: IsA<gtk::Widget>>(&self, name: &str) -> Option<W> {
        walk(self.window.upcast_ref(), &mut |w| w.widget_name() == name && w.is_mapped())?
            .downcast()
            .ok()
    }

    #[track_caller]
    fn get<W: IsA<gtk::Widget>>(&self, name: &str) -> W {
        until(name, || self.find(name))
    }

    #[track_caller]
    fn click(&self, name: &str) {
        self.get::<gtk::Button>(name).emit_clicked();
        pump();
    }

    /// Picks something in the menu of a letter.
    #[track_caller]
    fn letter(self: &Rc<Self>, seq: u64, action: &str) {
        self.letter_menu(&self.get(&format!("letter-{seq}")), None, false);
        // Headless Wayland has no mouse, and without one it opens no menus.
        if std::env::var_os("DISPLAY").is_some() {
            self.menu_is_open();
        }
        self.pick_in_menu(action);
    }

    fn menu_is_open(&self) {
        until("the menu", || self.chat.menu.is_mapped().then_some(()));
    }

    /// The menu of a letter by hand, once more if the chat was drawn anew under it.
    #[track_caller]
    fn menu_by<W: IsA<gtk::Widget>>(&self, on: impl Fn() -> W, at: (f32, f32), then: &str) {
        for _ in 0..5 {
            self.mouse(&on(), at, then);
            for _ in 0..20 {
                if self.chat.menu.is_mapped() {
                    return;
                }
                self.pause(50);
            }
        }
        panic!("no menu");
    }

    fn pick_in_menu(&self, action: &str) {
        self.chat.menu.popdown();
        self.chat.menu.activate_action(&format!("letter.{action}"), None).unwrap();
        pump();
    }

    /// The real mouse of the virtual screen: it comes to this point of the widget and does the rest.
    #[track_caller]
    fn mouse(&self, on: &impl IsA<gtk::Widget>, (x, y): (f32, f32), then: &str) {
        // In GTK 4.14 the coordinates of a menu do not lead to those of the window under it.
        let native = on.native().unwrap();
        // A pointer that has jumped there and stands is sometimes not noticed by GTK, and its press is lost; a letter that
        // has just come still slides away from under it.
        let rest = || {
            let (frames, last) = (Rc::new(Cell::new(0)), Cell::new(None));
            let (still, on, native) = (frames.clone(), on.clone(), native.clone());
            self.window.add_tick_callback(move |_, _| {
                let at = on.compute_point(&native, &gtk::graphene::Point::new(x, y));
                let now = Some(at.map(|p| (p.x(), p.y())));
                still.set(if last.replace(now) == now { still.get() + 1 } else { 0 });
                if still.get() < 3 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
            until("rest", || (frames.get() == 3).then_some(()));
        };
        rest();
        let at = on.compute_point(&native, &gtk::graphene::Point::new(x, y)).unwrap();
        let (mut left, mut top) = native.surface_transform();
        if let Some(menu) = native.surface().and_downcast::<gdk::Popup>() {
            left += f64::from(menu.position_x());
            top += f64::from(menu.position_y());
        }
        let (x, y) = (f64::from(at.x()) + left, f64::from(at.y()) + top);
        let hand = |what: &str| {
            let mut hand = Command::new("sh").args(["-c", what]).spawn().unwrap();
            assert!(until("xdotool", || hand.try_wait().unwrap()).success());
        };
        hand(&format!(
            "xdotool search --onlyvisible --name '^Pwnger$' mousemove --window %1 {} {y:.0}",
            x.round() - 1.0
        ));
        rest();
        hand(&format!("xdotool mousemove_relative 1 0 sleep 0.05 {then}"));
        self.pause(100);
    }

    /// The chat goes to its last letter.
    fn see_end(&self) {
        let end = self.chat.scroll.vadjustment();
        end.set_value(end.upper());
    }

    /// Agrees to the "are you sure" question.
    #[track_caller]
    fn agree(&self) {
        self.decide("yes");
    }

    fn decide(&self, name: &str) {
        let button = until("question", || {
            let dialog = self.window.visible_dialog()?.downcast::<adw::AlertDialog>().ok()?;
            let label = dialog.response_label(name);
            walk(dialog.upcast_ref(), &mut |w| {
                let button = w.downcast_ref::<gtk::Button>();
                button.is_some_and(|b| b.label().is_some_and(|l| l == label) && w.is_mapped())
            })
        });
        button.downcast::<gtk::Button>().unwrap().emit_clicked();
        until("reply", || {
            let dialog = self.window.visible_dialog();
            dialog.is_none_or(|d| !d.is::<adw::AlertDialog>()).then_some(())
        });
    }

    /// Closes the upper dialog, to the end.
    #[track_caller]
    fn close(&self) {
        let dialog = self.window.visible_dialog().unwrap();
        put_away(&dialog);
        // While it fades it still takes the presses.
        let gone = || self.window.visible_dialog().as_ref() != Some(&dialog) && !dialog.is_mapped();
        until("closed", || gone().then_some(()));
    }

    /// Libadwaita 1.5 calls a dialog visible until it has closed to the end.
    #[track_caller]
    fn no_dialog(&self) {
        until("no dialog", || self.window.visible_dialog().is_none().then_some(()));
    }

    /// Does something with a whole chat through its menu in the list.
    #[track_caller]
    fn deed(self: &Rc<Self>, chat: u32, what: &str) {
        self.chat_menu(&self.get(&format!("contact-{chat}")), None);
        self.contacts.menu.popdown();
        self.contacts.menu.activate_action(&format!("chat.{what}"), None).unwrap();
        pump();
    }

    /// Presses a row that leads somewhere.
    #[track_caller]
    fn enter(&self, name: &str) {
        self.get::<gtk::ListBoxRow>(name).emit_activate();
        pump();
    }

    /// Waits for a sign without words, by what it says to those who do not see it.
    #[track_caller]
    fn sign(&self, spoken: &str) {
        until(spoken, || {
            walk(self.window.upcast_ref(), &mut |w| {
                w.is::<gtk::DrawingArea>() && w.tooltip_text().as_deref() == Some(spoken)
            })
        });
    }

    #[track_caller]
    fn fill(&self, name: &str, text: &str) {
        self.get::<gtk::Widget>(name).dynamic_cast::<gtk::Editable>().unwrap().set_text(text);
    }

    #[track_caller]
    fn action(&self, name: &str) {
        gtk::prelude::WidgetExt::activate_action(&self.window, name, None).unwrap();
        pump();
    }

    /// Waits for a label that contains this text.
    #[track_caller]
    fn see(&self, text: &str) {
        until(text, || {
            walk(self.window.upcast_ref(), &mut |w| {
                w.downcast_ref::<gtk::Label>()
                    .is_some_and(|l| l.text().contains(text) && w.is_mapped())
            })
        });
    }

    /// The words of the notice that is on the screen.
    fn notice(&self) -> Option<String> {
        let words = self.said.borrow().as_ref()?.custom_title()?;
        words.downcast::<gtk::Label>().ok().map(|words| words.label().into())
    }

    #[track_caller]
    fn gone(&self, name: &str) {
        until(name, || self.find::<gtk::Widget>(name).is_none().then_some(()));
    }

    fn pause(&self, ms: u64) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            pump();
        }
    }

    fn shot(&self, name: &str) {
        let windows = gtk::Window::list_toplevels();
        let loose: Vec<_> = windows.iter().flat_map(crate::icons::loose).collect();
        assert!(loose.is_empty(), "not held, see icons.rs: {loose:?}");
        if std::env::var_os("MSGR_SHOTS").is_some() {
            self.pause(500);
            picture(name);
        }
    }
}

type Shown = Rc<RefCell<Vec<(String, String)>>>;

/// A desktop that shows notifications: it collects titles and texts.
fn desktop() -> (gio::DBusConnection, Shown) {
    const XML: &str = "<node><interface name='org.freedesktop.Notifications'>
        <method name='Notify'><arg type='s'/><arg type='u'/><arg type='s'/><arg type='s'/>
        <arg type='s'/><arg type='as'/><arg type='a{sv}'/><arg type='i'/>
        <arg type='u' direction='out'/></method>
        <method name='CloseNotification'><arg type='u'/></method>
        </interface></node>";
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
    let shown = Rc::new(RefCell::new(Vec::new()));
    let info = gio::DBusNodeInfo::for_xml(XML).unwrap();
    let info = info.lookup_interface("org.freedesktop.Notifications").unwrap();
    let log = shown.clone();
    bus.register_object("/org/freedesktop/Notifications", &info)
        .method_call(move |_, _, _, _, method, args, call| {
            if method == "Notify" {
                let text = |i| args.child_value(i).str().unwrap().to_owned();
                log.borrow_mut().push((text(3), text(4)));
                return call.return_value(Some(&(7u32,).to_variant()));
            }
            log.borrow_mut().clear();
            call.return_value(None);
        })
        .build()
        .unwrap();
    own_name(&bus, "org.freedesktop.Notifications");
    (bus, shown)
}

/// `fprintd` with one reader. What is asked of it is written down.
fn fingerprint_reader() -> (impl Fn(&str), Rc<RefCell<Vec<String>>>, Slow) {
    const XML: &str = "<node><interface name='net.reactivated.Fprint.Manager'>
        <method name='GetDefaultDevice'><arg type='o' direction='out'/></method></interface>
        <interface name='net.reactivated.Fprint.Device'>
        <method name='ListEnrolledFingers'><arg type='s'/><arg type='as' direction='out'/></method>
        <method name='Claim'><arg type='s'/></method><method name='Release'/>
        <method name='VerifyStart'><arg type='s'/></method><method name='VerifyStop'/>
        <signal name='VerifyStatus'><arg type='s'/><arg type='b'/></signal></interface></node>";
    const DEVICE: &str = "/net/reactivated/Fprint/Device/0";
    let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).unwrap();
    let node = gio::DBusNodeInfo::for_xml(XML).unwrap();
    let (asked, slow) = (Rc::new(RefCell::new(Vec::new())), Slow::default());
    for (path, name) in [("/net/reactivated/Fprint/Manager", "Manager"), (DEVICE, "Device")] {
        let info = node.lookup_interface(&format!("net.reactivated.Fprint.{name}")).unwrap();
        let (log, slow) = (asked.clone(), slow.clone());
        bus.register_object(path, &info)
            .method_call(move |_, _, _, _, method, _, call| {
                log.borrow_mut().push(method.to_owned());
                if let Some(slow) = slow.borrow_mut().as_mut().filter(|_| method == "Claim") {
                    return slow.push(call);
                }
                let device = || glib::variant::ObjectPath::try_from(DEVICE.to_owned()).unwrap();
                call.return_value(
                    match method {
                        "GetDefaultDevice" => Some((device(),).to_variant()),
                        "ListEnrolledFingers" => Some((vec!["right-index-finger"],).to_variant()),
                        _ => None,
                    }
                    .as_ref(),
                );
            })
            .build()
            .unwrap();
    }
    own_name(&bus, "net.reactivated.Fprint");
    let says = move |result: &str| {
        let with = (result, true).to_variant();
        let name = "net.reactivated.Fprint.Device";
        bus.emit_signal(None, DEVICE, name, "VerifyStatus", Some(&with)).unwrap();
    };
    (says, asked, slow)
}

/// Requests for the reader that it has not answered yet, if it is slow.
type Slow = Rc<RefCell<Option<Vec<gio::DBusMethodInvocation>>>>;

fn own_name(bus: &gio::DBusConnection, name: &str) {
    let got = Rc::new(Cell::new(false));
    let set = got.clone();
    let flags = gio::BusNameOwnerFlags::NONE;
    gio::bus_own_name_on_connection(bus, name, flags, move |_, _| set.set(true), |_, _| ());
    until(name, || got.get().then_some(()));
}

/// A closed window must leave memory together with every dialog it ever showed.
fn forgotten(app: Rc<App>, what: &str) {
    let old = Rc::downgrade(&app);
    drop(app);
    until(&format!("{what}: the window left memory"), || (old.strong_count() == 0).then_some(()));
}

/// A screen whose state we only ask for.
static LOCKED: AtomicBool = AtomicBool::new(false);
static CONCEALED: AtomicBool = AtomicBool::new(false);

/// The folder, the network and the window of one scenario.
struct Lab {
    dir: PathBuf,
    /// "The internet is cut" is a file with that name.
    cut: PathBuf,
    options: Options,
    runtime: tokio::runtime::Runtime,
}

impl Lab {
    fn new() -> Self {
        let dir = PathBuf::from(std::env::var_os("MSGR_TEST_DIR").unwrap());
        let lan_port = std::env::var("MSGR_TEST_PORT").unwrap().parse().unwrap();
        let net = dir.join("net");
        std::fs::create_dir_all(&net).unwrap();
        let cut = net.join("cut");
        let pause = Duration::from_millis(100);
        let options = Options {
            net: Some(Net::Local(Local::new(net))),
            pause,
            lan_port,
            nameless: msgr_words::nameless,
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        Self { dir, cut, options, runtime }
    }

    fn config(&self, db: &str) -> Config {
        Config {
            db: self.dir.join("home").join(db),
            settings: self.dir.join("home/settings.ini"),
            single: false,
            options: self.options.clone(),
            runtime: self.runtime.handle().clone(),
            locked: || LOCKED.load(Ordering::Relaxed),
            conceal: Some(|on| CONCEALED.store(on, Ordering::Relaxed)),
            finger: Some(finger::FPRINTD),
        }
    }

    fn person(&self, name: &str) -> Arc<Client> {
        let seed = Seed::generate().unwrap();
        Arc::new(Client::create(&self.dir.join(name), "x", &seed, self.options.clone()).unwrap())
    }

    fn run(&self, c: &Arc<Client>) -> JoinHandle<()> {
        let c = c.clone();
        self.runtime.spawn(async move { c.run().await })
    }
}

impl App {
    /// Makes up a password and closes the words of the new identity.
    fn begin(&self) {
        for button in ["hello-next", "truth-accept", "me-next"] {
            self.click(button);
        }
        self.fill("password", "верный пароль");
        self.fill("again", "верный пароль");
        self.click("submit");
        self.click("words-done");
        self.gone("words-done");
    }

    fn letters(&self) -> Vec<gtk::Widget> {
        let mut all = Vec::new();
        walk(self.chat.list.upcast_ref(), &mut |w| {
            if w.widget_name().starts_with("letter-") {
                all.push(w.clone());
            }
            false
        });
        all
    }

    fn found(&self, count: usize) {
        until("search results", || {
            let list: gtk::ListBox = self.find("found")?;
            let rows = std::iter::successors(list.first_child(), WidgetExt::next_sibling);
            (rows.filter(WidgetExt::is_mapped).count() == count).then_some(())
        });
    }
}

/// What does not fit into the window: it is wider or higher, or something in it is beyond its edge.
fn misfits(app: &App, (width, height): (i32, i32), what: &str) -> Vec<String> {
    let mut bad = Vec::new();
    let now = (app.window.width(), app.window.height());
    // Without a compositor X11 draws a frame of five points inside of it.
    if now.0 > width || now.1 > height {
        bad.push(format!("{what}: the window is {now:?}, not {:?}", (width, height)));
    }
    walk(app.window.upcast_ref(), &mut |w| {
        let part = w.is::<gtk::Button>() || w.is::<gtk::Entry>() || w.is::<gtk::Label>();
        if !part || !w.is_mapped() || w.root().as_ref() != Some(app.window.upcast_ref()) {
            return false;
        }
        let Some(at) = w.compute_bounds(&app.window).filter(|at| at.width() > 0.0) else {
            return false;
        };
        let scrolled = |up: bool| {
            let over = std::iter::successors(w.parent(), WidgetExt::parent);
            { over }.filter_map(|w| w.downcast::<gtk::ScrolledWindow>().ok()).any(|scroll| {
                let end = if up { scroll.vadjustment() } else { scroll.hadjustment() };
                end.upper() > end.page_size() + 1.0
            })
        };
        let side = at.x() < -1.0 || at.x() + at.width() > width as f32 + 1.0;
        let end = at.y() < -1.0 || at.y() + at.height() > height as f32 + 1.0;
        if side && !scrolled(false) || end && !scrolled(true) {
            let words =
                w.downcast_ref::<gtk::Label>().map(|l| l.label().chars().take(30).collect());
            let words: String = words.unwrap_or_else(|| w.widget_name().into());
            let at = [at.x(), at.y(), at.width(), at.height()];
            bad.push(format!("{what}: {} «{words}» at {at:?}", w.type_().name()));
        }
        false
    });
    bad
}

/// All that there is, on the screen of a phone: whole, over a keyboard, and on its side.
#[test]
#[ignore = "run by phone_upright_in_russian and phone_on_its_side_in_english"]
fn phone() {
    let lab = Lab::new();
    crate::take_emoji();
    gtk::init().unwrap();
    adw::init().unwrap();
    let (_bus, _shown) = desktop();
    let program = application(Config { single: true, ..lab.config("none.db") });
    program.register(gio::Cancellable::NONE).unwrap();
    let app = App::open(&program, lab.config("a.db"));
    let screen = gdk::Display::default().unwrap().monitors().item(0).unwrap();
    let screen = screen.downcast::<gdk::Monitor>().unwrap().geometry();
    let upright = screen.width() < screen.height();
    let (whole, typing) = if upright { ((360, 720), (360, 400)) } else { ((720, 360), (720, 294)) };
    let letter = if upright { "p" } else { "q" };
    let mut bad = Vec::new();
    let mut look = |size: (i32, i32), what: &str| {
        app.window.set_default_size(size.0, size.1);
        app.pause(700);
        bad.extend(misfits(&app, size, &format!("{what} {}×{}", size.0, size.1)));
        app.shot(&format!("{letter}-{what}-{}", size.1));
    };
    for (page, next) in [("hello", "hello-next"), ("truth", "truth-accept"), ("me", "me-next")] {
        app.get::<gtk::Button>(next);
        look(whole, page);
        look(typing, page);
        app.click(next);
    }
    app.fill("password", "верный пароль");
    app.fill("again", "верный пароль");
    look(whole, "password");
    look(typing, "password");
    app.click("submit");
    app.get::<gtk::Button>("words-done");
    look(whole, "words");
    app.click("words-done");
    app.gone("words-done");
    look(whole, "nobody");

    let client = app.client().unwrap();
    let friend = lab.person("b.db");
    let _running = lab.run(&friend);
    let (id, link) = client.invite("Борис Владимирович Длиннофамильный-Задунайский").unwrap();
    let at_b = friend.join(&link, "Анна").unwrap();
    until("the first letter", || friend.send_text(at_b, "Привет! Как добрались?").ok());
    let picture =
        image::RgbImage::from_fn(900, 600, |x, y| image::Rgb([(x / 4) as u8, (y / 3) as u8, 120]));
    let path = lab.dir.join("photo.png");
    picture.save(&path).unwrap();
    let long = "Всё хорошо, поезд пришёл вовремя, а вечером мы ещё успели пройтись по набережной.";
    until("ours", || client.send_text(id, long).ok());
    let list = msgr_core::model::Checklist {
        title: "Купить".into(),
        points: ["молоко", "хлеб"].map(Into::into).into(),
    };
    friend.send_list(at_b, None, &list).unwrap();
    friend
        .send_sticker(
            at_b,
            None,
            msgr_core::model::Sticker { set: 1, number: 3, emoji: "👌".into() },
        )
        .unwrap();
    until("all has come", || (client.messages(id, 9).unwrap().len() == 4).then_some(()));
    // The list is what is seen first, and a chat takes the whole window.
    if upright {
        assert!(app.split.is_collapsed() && !app.split.shows_content());
    }
    look(whole, "chats");
    app.get::<gtk::ListBoxRow>(&format!("contact-{id}")).emit_activate();
    app.get::<gtk::Entry>("entry");
    look(whole, "chat");
    app.see_end();
    look(typing, "chat");
    app.fill("entry", "Уже ");
    look(typing, "typed");
    app.fill("entry", "");
    for (button, what) in [("smiles", "smiles"), ("attach", "attach")] {
        for size in [whole, typing] {
            app.window.set_default_size(size.0, size.1);
            app.pause(500);
            let button: gtk::MenuButton = app.get(button);
            button.popup();
            until("the menu is open", || button.popover().filter(WidgetExt::is_mapped));
            look(size, what);
            assert!(button.popover().unwrap().is_mapped(), "there was no room for it");
            button.popdown();
            app.pause(400);
        }
    }
    let last = app.letters().pop().unwrap();
    app.letter_menu(&last, Some((20.0, 20.0)), true);
    look(whole, "letter");
    app.chat.menu.popdown();
    app.pause(400);
    app.send_photo(&gio::File::for_path(&path), id, None);
    app.get::<gtk::Button>("photo-send");
    look(whole, "photo");
    look(typing, "photo");
    app.close();
    app.no_dialog();
    app.hold(vec![path.clone()]);
    app.get::<gtk::Button>("cancel");
    look(whole, "held");
    app.click("cancel");
    for shade in [40, 120, 200] {
        image::RgbImage::from_pixel(300, 200, image::Rgb([shade, 90, 30])).save(&path).unwrap();
        let (photo, kind) = prepare_photo(&std::fs::read(&path).unwrap()).unwrap();
        client.send_media(id, photo, kind).unwrap();
    }
    app.action("win.about");
    let photos = app.get::<gtk::Button>("media-photos");
    until("the photos are counted", || photos.is_sensitive().then_some(()));
    photos.emit_clicked();
    until("the page", || app.holds("gallery").then_some(()));
    look(whole, "gallery");
    app.close();
    app.close();
    app.no_dialog();
    for action in [
        "about",
        "code",
        "timer",
        "rename",
        "find-here",
        "list",
        "find",
        "settings",
        "network",
        "connection",
        "offline",
        "stories",
        "profile",
        "tongues",
        "invite",
        "join",
        "group",
        "channel",
        "backup",
        "words",
        "password",
        "duress",
        "pin",
        "erase",
    ] {
        app.action(&format!("win.{action}"));
        until("a dialog", || app.window.visible_dialog());
        look(whole, action);
        look(typing, action);
        app.close();
        app.no_dialog();
    }
    app.window.set_default_size(whole.0, whole.1);
    app.pause(300);
    // Back is where it always is.
    if upright {
        let back = walk(app.chat.page.upcast_ref(), &mut |w| w.type_().name() == "AdwBackButton");
        let back = walk(&back.unwrap(), &mut |w| w.is::<gtk::Button>()).unwrap();
        app.mouse(&back, (12.0, 12.0), "click 1");
        until("the list", || (!app.split.shows_content()).then_some(()));
    }
    app.action("win.lock");
    app.see(tr("Locked"));
    look(whole, "locked");
    look(typing, "locked");
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

/// Replies, search, hidden and pinned chats, attachments, verification at a meeting, the backup.
#[test]
#[ignore = "run by closed_windows_leave_memory"]
fn leaks() {
    let lab = Lab::new();
    crate::take_emoji();
    gtk::init().unwrap();
    adw::init().unwrap();
    let program = application(Config { single: true, ..lab.config("none.db") });
    program.register(gio::Cancellable::NONE).unwrap();
    // Keeps the program alive between windows.
    let _hold = program.hold();
    let empty = App::open(&program, lab.config("0.db"));
    let icons = crate::icons::held();
    empty.window.close();
    forgotten(empty, "login");
    // A language that is written the other way.
    let other = gtk::Window::new();
    other.set_direction(gtk::TextDirection::Rtl);
    crate::icons::hold(&other);
    other.destroy();
    let gone = icons.iter().filter(|icon| icon.upgrade().is_none()).count();
    assert!(!icons.is_empty() && gone == 0, "the next window would load {gone} icons anew");
    let pages = "invite find find-here backup join connection network offline words password duress \
                 settings group channel code timer rename stories profile about fold drop-hidden";
    let app = App::open(&program, lab.config("a.db"));
    app.begin();
    app.client().unwrap().invite("Борис").unwrap();
    app.get::<gtk::ListBoxRow>("contact-1").emit_activate();
    let mut held = Vec::new();
    for name in pages.split_whitespace() {
        let before = Rc::strong_count(&app);
        app.action(&format!("win.{name}"));
        app.pause(50);
        app.close_dialogs();
        app.pause(400);
        if Rc::strong_count(&app) != before {
            held.push((name, Rc::strong_count(&app) - before));
        }
    }
    assert!(held.is_empty(), "{held:?}");
    app.window.close();
    forgotten(app, "chat");
}

/// The screen is locked while a mistake is being looked at: whoever comes back does not hear of it and loses nothing typed.
fn mistake_of_another(app: &Rc<App>, wrong: &str) {
    app.fill("password", wrong);
    let submit: gtk::Button = app.get("submit");
    submit.emit_clicked();
    app.leave_start();
    app.start.password.set_text("но");
    until("the answer", || submit.is_sensitive().then_some(()));
    let notice = app.start.place().unwrap().label();
    assert_eq!((notice.as_str(), app.start.password.text().as_str()), ("", "но"));
}

/// The lock that goes on receiving, the PIN and the finger, several accounts and their end.
#[test]
#[ignore = "run by accounts_on_x11_in_russian"]
fn accounts() {
    const PASSWORD: &str = "верный пароль";
    let lab = Lab::new();
    let (_bus, shown) = desktop();
    let (says, asked, slow) = fingerprint_reader();
    crate::take_emoji();
    gtk::init().unwrap();
    adw::init().unwrap();
    let program = application(Config { single: true, ..lab.config("none.db") });
    program.register(gio::Cancellable::NONE).unwrap();
    // Keeps the program alive between windows.
    let hold = program.hold();
    let app = App::open(&program, Config { single: true, ..lab.config("a.db") });
    assert!(!app.start.profiles.is_visible(), "there is nothing to choose from yet");
    // Two windows make the same database: the later one is asked for the password of the other.
    let late = App::open(&program, Config { single: true, ..lab.config("a.db") });
    app.begin();
    for button in ["hello-next", "truth-accept", "me-next"] {
        late.click(button);
    }
    late.fill("password", "другой пароль");
    late.fill("again", "другой пароль");
    late.click("submit");
    late.gone("again");
    assert_eq!(late.start.notice.label(), "База уже существует");
    late.window.close();
    // And one that is deleted in another window asks for no password any more.
    let gone = lab.config("gone.db");
    std::fs::write(&gone.db, "").unwrap();
    let late = App::open(&program, Config { single: true, ..gone.clone() });
    std::fs::remove_file(&gone.db).unwrap();
    late.fill("password", PASSWORD);
    late.click("submit");
    late.see(slogan());
    late.window.close();
    let client = app.client().unwrap();
    let friend = lab.person("b.db");
    let _running = lab.run(&friend);
    let (id, link) = client.invite("Борис").unwrap();
    let at = friend.join(&link, "Анна").unwrap();
    until("the first letter", || friend.send_text(at, "раз").ok());
    app.see("раз");
    app.shot("50-profiles");

    // A PIN, and what it is not.
    let pin = |app: &Rc<App>, name: &str, password: &str, pin: &str| {
        // One that is still closing would take the text.
        app.gone("pin-save");
        app.action(&format!("win.{name}"));
        for (field, text) in [("password", password), ("new", pin), ("again", pin)] {
            app.fill(&format!("pin-{field}"), text);
        }
        app.click("pin-save");
    };
    app.action("win.duress-pin");
    app.see(tr("Set a PIN first: the duress PIN is given instead of it"));
    pin(&app, "pin", PASSWORD, "12a4");
    app.see(tr("A PIN is 4 to 7 digits"));
    app.shot("51-pin");
    app.close();
    pin(&app, "pin", "не тот пароль", "4821");
    app.see(tr("Wrong password"));
    app.close();
    pin(&app, "pin", PASSWORD, "4821");
    app.gone("pin-save");
    assert!(client.takes_pin().unwrap());

    // Behind the lock letters go on arriving, and the desktop learns only that.
    app.change_settings(|s| s.notify = 3);
    app.action("win.lock");
    app.see(tr("Locked"));
    assert!(app.client().is_none() && app.resident().is_some());
    assert!(app.start.profiles.is_visible());
    (0..5).for_each(|_| app.click("submit"));
    assert!(client.takes_pin().unwrap(), "an empty field counts as a mistake");
    shown.borrow_mut().clear();
    friend.send_text(at, "пока закрыто").unwrap();
    until("a letter behind the lock", || {
        let last = client.newest(id).unwrap()?;
        (last.body == Body::Text("пока закрыто".into())).then_some(())
    });
    let note = until("a notification", || shown.borrow().last().cloned());
    assert_eq!(note, ("Pwnger".into(), tr("New message").into()));
    let told = walk(app.window.upcast_ref(), &mut |w| {
        let label = w.downcast_ref::<gtk::Label>().map(|l| l.label());
        label.is_some_and(|l| l.contains("Борис") || l.contains("закрыто"))
    });
    assert!(told.is_none(), "the locked window tells something");
    app.shot("52-locked");
    // What the disk refused before the lock is not lost.
    app.unsaved.borrow_mut().insert(id, "не записалось".into());
    let typed = |app: &Rc<App>, text: &str| {
        app.fill("password", text);
        app.click("submit");
        until("the answer", || app.get::<gtk::Button>("submit").is_sensitive().then_some(()));
    };
    typed(&app, "0000");
    app.see(tr("Wrong PIN or password"));
    mistake_of_another(&app, "0000");
    typed(&app, "4821");
    assert!(app.client().is_some());
    assert_eq!(client.draft(id).unwrap().text.plain(), "не записалось");
    client.set_draft(id, "").unwrap();
    app.see("пока закрыто");
    app.action("win.lock");
    (0..5).for_each(|_| typed(&app, "0000"));
    app.see(tr("Too many mistakes. Only the password opens it now"));
    assert!(app.start.profiles.is_visible());
    typed(&app, "4821");
    assert!(app.client().is_none(), "the PIN works for ever");
    typed(&app, PASSWORD);
    assert!(app.client().is_some());

    // The finger: only if the person lets it, and the reader is not kept.
    let count = |what: &str| asked.borrow().iter().filter(|name| *name == what).count();
    app.change_settings(|s| s.switching = false);
    app.action("win.lock");
    app.pause(300);
    assert!(!app.start.finger.is_visible() && !app.start.profiles.is_visible());
    typed(&app, "4821");
    app.action("win.settings");
    let window = app.window.visible_dialog().and_downcast::<adw::PreferencesDialog>().unwrap();
    window.set_visible_page_name("security");
    drop(window);
    until("the switch", || {
        app.find::<adw::SwitchRow>("settings-finger").filter(WidgetExt::is_visible)
    })
    .set_active(true);
    app.fill("let-finger-password", PASSWORD);
    app.click("let-finger-ok");
    app.gone("let-finger-ok");
    until("it is on", || app.get::<adw::SwitchRow>("settings-finger").is_active().then_some(()));
    app.shot("53-security");
    app.close();
    app.action("win.lock");
    // The computer goes to sleep and is locked: that is told twice.
    app.leave_start();
    app.get::<gtk::Button>("finger");
    // The question comes by itself, but once.
    app.unask_finger();
    app.asked.set(false);
    app.welcome_back();
    until("the reader is asked", || (count("VerifyStart") == 1).then_some(()));
    let asking = app.asking.take();
    app.welcome_back();
    assert!(app.asking.borrow().is_none(), "it is asked again and again");
    app.asking.replace(asking);
    app.shot("54-finger");
    says("verify-swipe-too-short");
    says("verify-no-match");
    until("it is asked again", || (count("VerifyStart") == 2).then_some(()));
    assert!(app.client().is_none());
    says("verify-match");
    until("the finger opens it", || app.client());
    until("the reader is free", || (count("Release") == 1).then_some(()));
    app.action("win.lock");
    app.click("finger");
    until("the reader is asked", || (count("VerifyStart") == 3).then_some(()));
    // The lock screen of the computer needs the reader now.
    app.leave_start();
    until("the reader is free", || (count("Release") == 2).then_some(()));
    says("verify-match");
    app.pause(200);
    assert!(app.client().is_none(), "a finger meant for the computer has opened the window");
    // It was still opening when the person left.
    slow.replace(Some(Vec::new()));
    app.click("finger");
    until("the reader is wanted", || slow.borrow().as_ref()?.first().map(|_| ()));
    app.leave_start();
    app.pause(200);
    slow.take().into_iter().flatten().for_each(|call| call.return_value(None));
    until("the reader is free", || (count("Release") == 3).then_some(()));
    // Its service stops in the middle of a question: the button does not wait for ever.
    app.click("finger");
    until("the reader is asked", || (count("VerifyStart") == 4).then_some(()));
    let system = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).unwrap();
    let (bus, name) = ("org.freedesktop.DBus", ("net.reactivated.Fprint",).to_variant());
    let (flags, never) = (gio::DBusCallFlags::NONE, gio::Cancellable::NONE);
    let path = "/org/freedesktop/DBus";
    system
        .call_sync(Some(bus), path, bus, "ReleaseName", Some(&name), None, flags, -1, never)
        .unwrap();
    until("the button is back", || app.start.finger.is_sensitive().then_some(()));
    own_name(&system, "net.reactivated.Fprint");
    // Taken back while it is being asked: a password under duress does that, and its answer may be late.
    app.click("finger");
    until("the reader is asked", || (count("VerifyStart") == 5).then_some(()));
    app.resident().unwrap().set_finger(None).unwrap();
    says("verify-match");
    until("the button is gone", || (!app.start.finger.is_visible()).then_some(()));
    assert!(app.client().is_none(), "a finger that is not let in any more");
    app.away_from_finger();
    let notice = app.start.place().unwrap().label();
    assert_eq!(notice, tr("Not recognised. The PIN or the password opens it too"));
    app.resident().unwrap().set_finger(Some(PASSWORD)).unwrap();
    app.start.finger.set_visible(true);
    (0..5).for_each(|_| typed(&app, "0000"));
    assert!(!app.start.finger.is_visible(), "a finger goes on where a PIN does not");
    typed(&app, PASSWORD);

    // Closed, the window goes on receiving.
    app.change_settings(|s| s.background = true);
    app.select(Some(id));
    app.window.close();
    until("out of sight", || (!app.window.is_visible()).then_some(()));
    assert_eq!(app.active.get(), None, "its channel would be asked as often as on the screen");
    friend.send_text(at, "за закрытым окном").unwrap();
    until("a letter behind a closed window", || {
        let last = app.client()?.newest(id).unwrap()?;
        (last.body == Body::Text("за закрытым окном".into())).then_some(())
    });
    // What another start of the program does.
    program.active_window().expect("nobody finds the window").present();
    app.see("за закрытым окном");
    until("the chat is before the eyes", || (app.active.get() == Some(id)).then_some(()));
    // Closed while the password is being looked at, the window stays locked.
    app.action("win.lock");
    app.start.password.set_text(PASSWORD);
    app.submit();
    assert!(app.start.is_busy());
    app.window.close();
    until("it has been looked at", || (!app.start.is_busy()).then_some(()));
    program.active_window().unwrap().present();
    assert!(app.covered.get() && app.client().is_none());
    typed(&app, PASSWORD);

    // Another account. The keys of this one go.
    app.action("win.settings");
    let other = app.get::<gtk::MenuButton>("profiles");
    other.popup();
    // The edge of the menu lies over the row, and a press there is not one on the row.
    let edge = app.get::<gtk::Button>("profile.1");
    app.mouse(&edge, (20.0, -5.0), "click 1");
    app.pause(300);
    assert!(app.find::<adw::EntryRow>("profile-about").is_none(), "one's own profile has opened");
    other.popup();
    drop((other, edge));
    app.see(tr("New profile"));
    app.shot("55-choice");
    let old = Arc::downgrade(&client);
    let former = old.clone();
    drop(client);
    // As if it had been locked before the words of a new identity were shown.
    app.start.untold.set(true);
    app.news.borrow().borrow_mut().push("news");
    let late = app.later("late");
    let second = app.switch_profile(2).unwrap();
    assert!(
        !second.start.untold.get() && second.news.borrow().borrow().is_empty(),
        "that is for the first one"
    );
    forgotten(app, "the first profile");
    until("its keys are erased", || (old.strong_count() == 0).then_some(()));
    assert_eq!(second.db.file_name().unwrap(), "a2.db");
    assert!(second.start.profiles.is_visible());
    second.begin();
    assert_eq!(settings::Settings::load(&second.config.settings).profile, 2);
    assert!(second.client().unwrap().contacts().unwrap().is_empty());
    let words = second.client().unwrap().words(PASSWORD).unwrap();

    // The PIN under duress.
    pin(&second, "pin", PASSWORD, "4821");
    second.gone("pin-save");
    pin(&second, "duress-pin", PASSWORD, "4821");
    second.see(tr("The PIN and the duress PIN must differ"));
    second.close();
    second.client().unwrap().set_finger(Some(PASSWORD)).unwrap();
    second.action("win.settings");
    let window = second.window.visible_dialog().and_downcast::<adw::PreferencesDialog>().unwrap();
    window.set_visible_page_name("security");
    drop(window);
    let on =
        || until("the switch", || second.find::<adw::SwitchRow>("settings-finger")).is_active();
    assert!(on());
    pin(&second, "duress-pin", PASSWORD, "1111");
    second.gone("pin-save");
    until("the switch tells the truth", || (!on()).then_some(()));
    second.close();
    second.action("win.lock");
    second.start.password.set_text("1111");
    second.start.password.set_position(-1);
    // As after a press with the mouse. Neither the caret nor the focus may move while the new identity opens.
    gtk::prelude::GtkWindowExt::set_focus(&second.window, None::<&gtk::Widget>);
    second.click("submit");
    until("the old identity is gone", || second.resident().is_none().then_some(()));
    assert_eq!(second.start.password.position(), 4);
    assert!(gtk::prelude::GtkWindowExt::focus(&second.window).is_none());
    until("a new identity", || second.client());
    // Whoever demanded the PIN must not see a page that differs from that of an ordinary one.
    assert!(!second.start.profiles.is_visible());
    assert_ne!(*second.client().unwrap().words("1111").unwrap(), *words);
    second.action("win.lock");
    typed(&second, "1111");
    assert!(second.client().is_some());
    // The same, but the screen is locked while it is being looked at: the page stays locked, as after an ordinary PIN.
    pin(&second, "pin", "1111", "4821");
    second.gone("pin-save");
    pin(&second, "duress-pin", "1111", "2222");
    second.gone("pin-save");
    let old = second.client().map(|c| c.words("1111").unwrap()).unwrap();
    second.action("win.lock");
    second.start.password.set_text("2222");
    second.click("submit");
    second.leave_start();
    let new = until("a new identity behind the lock", || {
        second.resident().filter(|c| c.words("2222").is_ok())
    });
    assert_ne!(*new.words("2222").unwrap(), *old);
    drop(new);
    assert!(second.client().is_none() && !second.start.profiles.is_visible());
    assert_eq!(second.start.password.title(), tr("PIN or password"));
    second.see(tr("Locked"));
    typed(&second, "2222");
    assert!(second.client().is_some());

    // The account is deleted with its password, and nothing is left of it.
    second.action("win.erase");
    second.fill("erase-password", "не тот пароль");
    second.click("erase-ok");
    second.see(tr("Wrong password"));
    second.shot("56-erase");
    // Closed by the person, the question is taken back, whatever the password was.
    second.fill("erase-password", "2222");
    second.get::<gtk::Button>("erase-ok").emit_clicked();
    second.top_dialog().unwrap().close();
    second.action("win.lock");
    typed(&second, "2222");
    assert!(second.client().is_some() && second.db.exists());
    // Locked by itself before the password has been checked, it is done all the same.
    second.action("win.erase");
    second.fill("erase-password", "2222");
    second.get::<gtk::Button>("erase-ok").emit_clicked();
    second.clear_away();
    until("the database is gone", || (!second.db.exists()).then_some(()));
    second.see(slogan());
    assert_eq!(profiles::all(&second.config.db), [1]);

    // What was still being sent fails in the window that is no more.
    late(&second);
    assert!(second.news.borrow().borrow().is_empty());
    // The password of the first one is forgotten, and its database is not needed any more.
    let first = second.switch_profile(1).unwrap();
    assert!(first.start.untold.take() && first.news.take().take() == ["news", "late"]);
    assert!(
        first.closing().ptr_eq(&former),
        "whoever comes back waits until the former one is closed"
    );
    forgotten(second, "the second profile");
    std::fs::write(lab.dir.join("home/a.db.old1"), "earlier").unwrap();
    first.click("switch");
    let button = until("the choice", || {
        walk(first.window.upcast_ref(), &mut |w| {
            let button = w.downcast_ref::<gtk::Button>();
            button.and_then(|b| b.label()).as_deref() == Some(tr("Delete for good"))
        })
    });
    first.shot("57-forgotten");
    button.downcast::<gtk::Button>().unwrap().emit_clicked();
    first.see(tr("Delete everything for good?"));
    first.agree();
    until("the database is gone", || (!first.db.exists()).then_some(()));
    assert!(!lab.dir.join("home/a.db.old1").exists(), "an earlier database remained");
    first.see(slogan());
    first.begin();
    first.action("win.erase");
    first.fill("erase-password", "верный пароль");
    first.click("erase-ok");
    until("the database is gone once more", || (!first.db.exists()).then_some(()));
    first.see(slogan());

    // Leaving from the lock erases the keys and ends the program, though closing the window would not.
    first.begin();
    let old = Arc::downgrade(&first.client().unwrap());
    first.action("win.lock");
    first.click("switch");
    until("the window is closed", || program.windows().is_empty().then_some(()));
    forgotten(first, "after leaving");
    until("the keys are erased", || (old.strong_count() == 0).then_some(()));
    // So does quitting, whatever is open.
    let last = App::open(&program, Config { single: true, ..lab.config("a.db") });
    last.fill("password", PASSWORD);
    last.click("submit");
    until("the chats", || last.client());
    last.action("win.settings");
    program.activate_action("quit", None);
    until("the window is closed", || program.windows().is_empty().then_some(()));
    forgotten(last, "after quitting");
    drop(hold);
}

/// An evening in a few letters.
#[test]
#[ignore = "run by pictures_for_the_readme"]
fn poster() {
    let lab = Lab::new();
    crate::take_emoji();
    gtk::init().unwrap();
    adw::init().unwrap();
    let program = application(Config { single: true, ..lab.config("none.db") });
    program.register(gio::Cancellable::NONE).unwrap();
    let app = App::open(&program, lab.config("a.db"));
    app.begin();
    let client = app.client().unwrap();
    let language = std::env::var("LANGUAGE").unwrap();
    // Otherwise a language that is not here would pass for English.
    assert_eq!(crate::tr::system(), language);
    let words = match language.as_str() {
        "en" => [
            "Anna",
            "Boris",
            "Vera",
            "Hiking",
            "Mountain weather",
            "Are you there yet?",
            "Almost! Look at this sunset",
            "Beautiful! I am in tomorrow",
            "I have the tickets, see you at six",
            "The tent is on me",
            "Down to -2 at night, clear by day",
        ],
        "es" => [
            "Ana",
            "Bruno",
            "Vera",
            "Excursión",
            "El tiempo en la montaña",
            "¿Ya llegaron?",
            "¡Casi! Mira qué atardecer",
            "¡Precioso! Mañana voy con ustedes",
            "Tengo los boletos, nos vemos a las seis",
            "La tienda la llevo yo",
            "Hasta -2 de noche, despejado de día",
        ],
        "hi" => [
            "अनन्या",
            "विक्रम",
            "मीरा",
            "ट्रेकिंग",
            "पहाड़ों का मौसम",
            "पहुँच गए क्या?",
            "बस पहुँचने वाले हैं! यह सूर्यास्त देखो",
            "बहुत सुंदर! कल मैं भी आ रही हूँ",
            "टिकट मेरे पास हैं, छह बजे मिलते हैं",
            "टेंट मैं लाऊँगा",
            "रात में -2 तक, दिन में आसमान साफ़",
        ],
        "ar" => [
            "ليلى",
            "سامي",
            "نور",
            "رحلة جبلية",
            "طقس الجبال",
            "هل وصلتم؟",
            "تقريبًا! انظري إلى هذا الغروب",
            "ما أجمله! سأنضم إليكم غدًا",
            "التذاكر معي، نلتقي في السادسة",
            "الخيمة عليّ",
            "حتى -2 ليلًا، وصحو نهارًا",
        ],
        "zh" => [
            "安娜",
            "李伟",
            "王芳",
            "徒步",
            "山区天气",
            "你们到了吗？",
            "快到了！看这日落",
            "太美了！明天我也去",
            "票在我这里，六点见",
            "帐篷我来带",
            "夜间最低 -2 度，白天晴",
        ],
        _ => [
            "Анна",
            "Борис",
            "Вера",
            "Поход",
            "Погода в горах",
            "Доехали?",
            "Почти! Смотри, какой закат",
            "Красота! Завтра с вами",
            "Билеты у меня, встречаемся в шесть",
            "Палатку беру я",
            "Ночью до минус двух, днём ясно",
        ],
    };
    let [name, boris, vera, hiking, weather, there, sunset, tomorrow, six, tent, clear] = words;
    let last = |c: &Client, chat| c.messages(chat, 1).unwrap().pop();
    let mut running = Vec::new();
    let mut meet = |who: &str| {
        let friend = lab.person(who);
        running.push(lab.run(&friend));
        let (id, link) = client.invite(who).unwrap();
        let at = friend.join(&link, name).unwrap();
        until("contact added", || {
            client.contacts().unwrap().iter().any(|c| c.id == id && c.confirmed).then_some(())
        });
        (friend, id, at)
    };
    let (friend, chat, me) = meet(boris);
    let (other, _, me_too) = meet(vera);
    let read = |chat: u32, text: &str| {
        until(text, || last(&client, chat).filter(|m| m.body == Body::Text(text.into())));
    };

    let feed = other.create_channel(weather).unwrap();
    other.send_text(feed, clear).unwrap();
    let news = client.follow_channel(&other.channels().unwrap()[0].link).unwrap();
    read(news, clear);
    let group = client.create_group(hiking, name).unwrap();
    client.invite_to_group(group, chat).unwrap();
    let called = |g: &msgr_core::groups::GroupView| g.standing == Standing::Invited;
    let theirs = until("the call", || friend.groups().unwrap().pop().filter(called)).id;
    friend.join_group(theirs, boris).unwrap();
    let joined = |g: &msgr_core::groups::GroupView| g.standing == Standing::Member;
    until("two in the group", || friend.groups().unwrap().pop().filter(joined));
    friend.send_text(theirs, tent).unwrap();
    read(group, tent);
    other.send_text(me_too, six).unwrap();

    let picture = |name: &str| match language.as_str() {
        "en" => name.to_owned(),
        language => format!("{name}.{language}"),
    };
    if let "en" | "ru" = language.as_str() {
        app.window.set_default_size(1100, 900);
        client.set_verified(chat, true).unwrap();
        app.select(Some(chat));
        sea(&app, &friend, (chat, me), language == "en", &picture);
        app.window.close();
        return running.iter().for_each(JoinHandle::abort);
    }
    app.window.set_default_size(920, 700);
    app.select(Some(chat));
    client.send_text(chat, there).unwrap();
    until("read", || last(&friend, me).filter(|m| m.body == Body::Text(there.into())));
    friend.send_text(me, sunset).unwrap();
    read(chat, sunset);
    let (jpeg, kind) = msgr_core::media::prepare_photo(&evening()).unwrap();
    friend.send_media(me, jpeg, kind).unwrap();
    until("photo", || {
        last(&client, chat).filter(|m| matches!(m.body, Body::Media { ready: true, .. }))
    });
    let sway = |i: usize| ((i as f32 * 0.06).sin() * ((i / 1600 * 7) % 11) as f32 * 1400.0) as i16;
    let (voice, kind) = encode_voice(&(0..112_000).map(sway).collect::<Vec<_>>()).unwrap();
    friend.send_media(me, voice, kind).unwrap();
    let voice =
        |m: Message| matches!(m.body, Body::Media { ready: true, kind: Kind::Voice { .. }, .. });
    until("voice", || last(&client, chat).filter(|m| voice(m.clone())));
    client.send_text(chat, tomorrow).unwrap();
    until("read", || last(&friend, me).filter(|m| m.body == Body::Text(tomorrow.into())));
    app.sign(tr("delivered"));
    app.shot(&picture("window"));
    app.action("win.settings");
    app.pause(600);
    app.shot(&picture("settings"));
    app.window.close();
    running.iter().for_each(JoinHandle::abort);
}

/// What the public README shows: a conversation in two parts, what "+" offers, the settings.
fn sea(
    app: &Rc<App>,
    friend: &Client,
    (chat, me): (u32, u32),
    english: bool,
    picture: &dyn Fn(&str) -> String,
) {
    let [hi, hello, how, you, go, but, money, mood] = if english {
        [
            "Hi!",
            "Hi",
            "How are you?",
            "And you?",
            "Great! Shall we go to the sea?",
            "Okay! But here is the list first:",
            "Money",
            "A good mood",
        ]
    } else {
        [
            "Привет!",
            "Привет",
            "Как дела?",
            "У тебя как?",
            "Супер! Поедем на море?",
            "Окей! Но вот список сразу:",
            "Деньги",
            "Хорошее настроение",
        ]
    };
    let client = app.client().unwrap();
    // The other side has the newest letter of this one. All of them are short, so the numbers tell them apart.
    let came = |to: &Client, at: u32, what: &dyn Fn(&Body) -> bool| {
        until("the letter", || {
            to.messages(at, 1).unwrap().pop().filter(|m| !m.outgoing && what(&m.body))
        })
        .seq
    };
    let is = |text: &'static str| move |b: &Body| *b == Body::Text(text.into());
    let theirs = |text: &'static str| {
        friend.send_text(me, text).unwrap();
        came(&client, chat, &is(text));
    };
    let ours = |text: &'static str| {
        client.send_text(chat, text).unwrap();
        came(friend, me, &is(text));
    };
    let media = |b: &Body| matches!(b, Body::Media { ready: true, .. });

    theirs(hi);
    ours(hello);
    theirs(how);
    let fine = msgr_core::model::Sticker { set: 0, number: 2, emoji: "👌".into() };
    client.send_sticker(chat, None, fine).unwrap();
    let seq = came(friend, me, &|b| matches!(b, Body::Sticker(_)));
    friend.react(me, seq, "❤️").unwrap();
    ours(you);
    theirs(go);
    // The beach of Lloret de Mar, by PaddyBriggs, in the public domain.
    let beach = msgr_core::media::prepare_photo(include_bytes!("lloret.jpg")).unwrap();
    friend.send_media(me, beach.0.clone(), beach.1).unwrap();
    came(&client, chat, &media);
    let spot = msgr_core::model::Spot { lat: 416_994_000, lon: 28_480_000, accuracy: 8 };
    friend.send_spot(me, None, spot, false).unwrap();
    came(&client, chat, &|b| matches!(b, Body::Spot(_)));
    app.pause(1500);
    app.shot(&picture("chat"));

    ours(but);
    let points = [money, mood].map(Into::into).into();
    let list = msgr_core::model::Checklist { title: String::new(), points };
    client.send_list(chat, None, &list).unwrap();
    let seq = came(friend, me, &|b| matches!(b, Body::List(_)));
    friend.tick(me, seq, 1, true).unwrap();
    // Words and pauses, as in speech.
    let loud =
        [2, 9, 6, 12, 4, 8, 1, 7, 13, 10, 5, 9, 3, 1, 6, 11, 8, 14, 9, 4, 7, 2, 10, 12, 6, 8, 3];
    let sound = |i: usize| {
        let part = loud.get(i / 17_000 % loud.len()).unwrap();
        ((i as f32 * 0.2).sin() * *part as f32 * 640.0) as i16
    };
    let voice = encode_voice(&(0..37 * 16_000).map(sound).collect::<Vec<_>>()).unwrap();
    friend.send_media(me, voice.0, voice.1).unwrap();
    client.react(chat, came(&client, chat, &media), "🔥").unwrap();
    client.answer_media(chat, None, beach.0, beach.1, true).unwrap();
    came(friend, me, &|b| matches!(b, Body::Media { .. }));
    app.pause(1500);
    app.shot(&picture("window"));
    app.get::<gtk::MenuButton>("add").popup();
    app.pause(600);
    app.shot(&picture("plus"));
    app.get::<gtk::MenuButton>("add").popdown();
    app.action("win.settings");
    app.pause(600);
    app.shot(&picture("settings"));
}

/// A sun over the sea, as a file.
fn evening() -> Vec<u8> {
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| {
        image::Rgb([0, 1, 2].map(|i| (a[i] + (b[i] - a[i]) * t) as u8))
    };
    let (dark, warm, light) = ([59.0, 42.0, 94.0], [240.0, 138.0, 75.0], [255.0, 208.0, 138.0]);
    let picture = image::RgbImage::from_fn(1200, 520, |x, y| {
        let (x, y) = (x as f32 / 1200.0, y as f32 / 520.0);
        let hill = 0.62 - 0.16 * (1.0 - ((x - 0.16) / 0.24).powi(2));
        if y > 0.62 {
            mix([196.0, 97.0, 63.0], [29.0, 27.0, 58.0], (y - 0.62) / 0.38)
        } else if y > hill {
            image::Rgb([38, 28, 58])
        } else if (2.3 * (x - 0.64)).hypot(y - 0.53) < 0.085 {
            image::Rgb([255, 241, 201])
        } else if y < 0.42 {
            mix(dark, warm, y / 0.42)
        } else {
            mix(warm, light, (y - 0.42) / 0.2)
        }
    });
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Stories both ways, who is shown them, what people say about themselves, and not a word of a hidden chat.
#[test]
#[ignore = "run by stories_on_x11_in_russian"]
fn tales() {
    let lab = Lab::new();
    crate::take_emoji();
    gtk::init().unwrap();
    adw::init().unwrap();
    let program = application(Config { single: true, ..lab.config("none.db") });
    program.register(gio::Cancellable::NONE).unwrap();
    let app = App::open(&program, lab.config("a.db"));
    app.begin();
    let client = app.client().unwrap();
    let picture =
        image::RgbImage::from_fn(600, 800, |x, y| image::Rgb([(x / 3) as u8, (y / 4) as u8, 120]));
    let path = lab.dir.join("photo.png");
    picture.save(&path).unwrap();
    let photo = gio::File::for_path(&path);
    // Nobody is there to be shown anything.
    app.publish_photo(&photo);
    app.see(tr::error(ClientError::NoReaders));

    let friend = lab.person("b.db");
    let running = lab.run(&friend);
    let (_, link) = client.invite("Борис").unwrap();
    let at_b = friend.join(&link, "Анна").unwrap();
    until("contacts added", || client.contacts().unwrap()[0].confirmed.then_some(()));
    assert!(app.find::<gtk::Button>("ring-1").is_none());

    // Ours: who has seen it and when, and what they say about it, with a picture from our own copy.
    app.action("win.stories");
    app.see("Увидят контактов: 1.");
    app.publish_photo(&photo);
    app.see("Контакты будут видеть её 24 часа");
    let id = until("the friend has the history", || friend.stories().unwrap().pop()).id;
    app.see("Посмотрели 0 из 1");
    friend.open_story(at_b, &id).unwrap();
    let blob = until("history loaded", || match friend.stories().unwrap()[0].state {
        msgr_core::stories::Loaded::Ready(blob) => Some(blob),
        _ => None,
    });
    assert_eq!(friend.media(blob).unwrap().unwrap()[..2], [0xff, 0xd8]);
    friend.watch_story(at_b, &id).unwrap();
    app.see("Посмотрели 1 из 1");
    app.shot("40-stories");
    // All who have seen it stand on a page of their own, with a search. The one chosen is written to.
    app.select(None);
    let mine = client.my_stories().unwrap()[0].seq;
    app.get::<gtk::Widget>(&format!("my-story-{mine}")).activate();
    app.fill("viewers-find", "вера");
    app.see("Ничего не нашлось");
    app.gone("viewer-1");
    app.fill("viewers-find", " бор");
    let row = app.get::<gtk::Widget>("viewer-1");
    app.shot("40-viewers");
    row.activate();
    until("chat", || (app.current.get() == Some(1)).then_some(()));
    app.no_dialog();
    friend.answer_story(at_b, &id, "🔥", true).unwrap();
    app.see("Реакция на вашу историю");
    let seq = client.messages(1, 1).unwrap()[0].seq;
    let preview = || {
        let line: gtk::Box = app.find(&format!("about-story-{seq}"))?;
        let clamp = line.first_child().and_downcast::<adw::Clamp>()?;
        clamp.child().and_downcast::<gtk::Picture>()?.paintable()
    };
    assert!(until("preview", preview).is::<gdk::Texture>());
    // Whoever has photos blurred does not see this one clearly either.
    let blur = |on| {
        app.change_settings(|s| s.blur = on);
        app.show_messages();
    };
    blur(true);
    assert!(!preview().unwrap().is::<gdk::Texture>(), "the picture over a reaction is not blurred");
    app.shot("41-blurred");
    blur(false);
    friend.answer_story(at_b, &id, "Где это?", false).unwrap();
    app.see("Ответ на вашу историю");
    app.shot("41-answers");

    // Theirs: a ring at the name, loaded only when opened, an answer goes to the chat.
    let publish = |data: &[u8], kind| {
        let blob = friend.new_file().unwrap();
        friend.write_file(blob, 0, data).unwrap();
        friend.publish_story(&Attached { kind, blob, name: String::new(), once: false }).unwrap();
        friend.my_stories().unwrap().last().unwrap().seq
    };
    let (jpeg, kind) = msgr_core::media::prepare_photo(&std::fs::read(&path).unwrap()).unwrap();
    let first = publish(&jpeg, kind);
    assert!(app.get::<gtk::Button>("ring-1").has_css_class("new"));
    app.pause(300);
    assert_eq!(client.stories().unwrap()[0].state, msgr_core::stories::Loaded::No);
    app.click("ring-1");
    app.get::<gtk::Picture>("story-photo");
    app.shot("42-story");
    if app.window.is_active() {
        until("the friend knows", || friend.my_stories().unwrap()[0].seen.first().copied());
    } else {
        // Nobody is in front of the screen.
        assert!(!client.stories().unwrap()[0].seen);
        client.watch_story(1, &client.stories().unwrap()[0].id).unwrap();
    }
    app.click("smile-👍");
    app.fill("story-text", "Красиво");
    app.click("story-send");
    let told = |text: &str| {
        until(text, || {
            let all = friend.messages(at_b, 9).unwrap().into_iter();
            let mut told = all.filter(|m| m.story.is_some() && !m.outgoing);
            told.find(|m| m.body == Body::Text(text.into()))
        })
    };
    assert!(told("👍").story.unwrap().reaction && !told("Красиво").story.unwrap().reaction);
    assert_eq!(app.get::<gtk::Entry>("story-text").text(), "");
    assert!(!app.get::<gtk::Button>("story-next").is_sensitive());
    // There is no player here: a video is saved, and that is the viewing.
    let video = publish(&[7; 300_000], Kind::Video { width: 480, height: 640, ms: 5000 });
    until("second one", || app.get::<gtk::Button>("story-next").is_sensitive().then_some(()));
    // What is being written belongs to its story.
    app.fill("story-text", "О первой");
    app.click("story-next");
    assert_eq!(app.get::<gtk::Entry>("story-text").text(), "");
    app.click("story-back");
    assert_eq!(app.get::<gtk::Entry>("story-text").text(), "О первой");
    app.click("story-next");
    // Nor does a press beside the story lose it.
    app.mouse(&app.window, (6.0, 6.0), "click 1");
    app.pause(500);
    app.see("Видео: эта программа не умеет его показать");
    app.get::<gtk::Button>("story-save");
    let theirs = client.stories().unwrap().remove(1);
    let msgr_core::stories::Loaded::Ready(blob) = theirs.state else { panic!("not loaded") };
    let saved = lab.dir.join("saved");
    app.save_story(&gio::File::for_path(&saved), blob, (1, theirs.id));
    app.see("Сохранено. Этот файл уже не зашифрован");
    assert_eq!(std::fs::read(&saved).unwrap(), [7; 300_000]);
    assert!(client.stories().unwrap()[1].seen);
    // The author takes back the one on the screen: what is being written was not about another one.
    friend.drop_story(video).unwrap();
    app.gone("story-text");
    app.see("Этой истории больше нет");
    until("everything viewed", || {
        (!app.find::<gtk::Button>("ring-1")?.has_css_class("new")).then_some(())
    });

    // Who is shown: everybody but, only those, and by lists.
    let (waits, _) = client.invite("Ещё не ответил").unwrap();
    client.set_audience(true, &[waits], &[]).unwrap();
    app.action("win.stories");
    app.click("story-audience");
    app.get::<adw::SwitchRow>("audience-1").set_active(true);
    app.see("опубликованную сейчас, увидят: 0");
    // Marked in the console, they stay so whatever else is changed here.
    assert_eq!(client.audience().unwrap().people, [1, waits]);
    client.remove_contact(waits).unwrap();
    app.click("list-new");
    app.click("list-save");
    app.see("Введите имя");
    app.fill("list-name", "Свои <b>");
    app.get::<adw::SwitchRow>("member-1").set_active(true);
    app.click("list-save");
    let list = until("list", || client.lists().unwrap().pop());
    assert_eq!((list.name.as_str(), &list.people[..]), ("Свои <b>", &[1][..]));
    let titled = |name: &str| {
        until("name in the viewer list", || {
            (app.get::<adw::SwitchRow>("audience-1").title() == name).then_some(())
        });
    };
    client.rename(1, "Борис Борисович").unwrap();
    titled("Борис Борисович");
    client.rename(1, "Борис").unwrap();
    titled("Борис");
    // Marked elsewhere, as when their other contact is deleted: the switch follows and saves nothing.
    let before = client.audience().unwrap();
    client.set_audience(before.all, &[], &before.lists).unwrap();
    client.rename(1, "Борис").unwrap();
    until("mark removed", || (!app.get::<adw::SwitchRow>("audience-1").is_active()).then_some(()));
    assert!(client.audience().unwrap().people.is_empty());
    client.set_audience(before.all, &[1], &before.lists).unwrap();
    client.rename(1, "Борис").unwrap();
    until("mark in place", || app.get::<adw::SwitchRow>("audience-1").is_active().then_some(()));
    app.get::<adw::ComboRow>("audience-kind").set_selected(1);
    app.see("опубликованную сейчас, увидят: 1");
    app.get::<adw::SwitchRow>("audience-1").set_active(false);
    app.see("опубликованную сейчас, увидят: 0");
    app.get::<adw::SwitchRow>(&format!("audience-list-{}", list.id)).set_active(true);
    app.see("опубликованную сейчас, увидят: 1");
    app.shot("43-audience");
    let now = client.audience().unwrap();
    assert!(!now.all && now.people.is_empty() && now.lists == [list.id]);
    app.click(&format!("list-{}", list.id));
    app.click("list-drop");
    app.see("опубликованную сейчас, увидят: 0");
    // The one drawn with the former lists would save them again.
    until("only the new choice", || {
        let open = app.window.dialogs();
        let count = open.iter::<adw::Dialog>().flatten().filter(|d| d.widget_name() == "audience");
        (count.count() == 1).then_some(())
    });
    assert!(client.lists().unwrap().is_empty());
    client.set_audience(true, &[], &[]).unwrap();
    app.see("опубликованную сейчас, увидят: 1");
    app.close_dialogs();

    // What we say about ourselves and what they say.
    app.action("win.profile");
    app.see("Фото нет");
    app.set_face(Some(&photo));
    app.see("Фото поставлено ");
    app.fill("profile-about", "  Рисую\tмосты ");
    app.see("Строка о себе: ");
    app.get::<adw::EntryRow>("profile-about").emit_by_name::<()>("apply", &[]);
    assert_eq!(app.get::<adw::EntryRow>("profile-about").text(), "Рисую мосты");
    app.fill("profile-name", "Анна\tКонстантиновна");
    app.see("Ваше имя: 16 из 16");
    app.get::<adw::EntryRow>("profile-name").emit_by_name::<()>("apply", &[]);
    assert_eq!(app.get::<adw::EntryRow>("profile-name").text(), "Анна Константино");
    app.shot("44-profile");
    until("the friend has the profile", || {
        let of = friend.contacts().unwrap().remove(0);
        let calls = of.calls.as_deref() == Some("Анна Константино");
        (of.photo.is_some() && of.about == "Рисую мосты" && calls).then_some(())
    });
    app.click("profile-remove");
    app.see("Фото нет");
    until("photo removed", || friend.contacts().unwrap()[0].photo.is_none().then_some(()));
    app.close();
    friend.set_about("На связи <b>").unwrap();
    friend.set_photo(Some(&std::fs::read(&path).unwrap())).unwrap();
    app.action("win.about");
    app.see("На связи <b>");
    app.see("Фото поставлено ");
    // A name of theirs is only told.
    friend.set_name("Боб <i>").unwrap();
    app.see("Называет себя «Боб <i>»");
    app.see("Борис теперь называет себя «Боб <i>»");
    app.shot("45-person");
    client.rename(1, "Боб <i>").unwrap();
    app.gone("person-calls");
    client.rename(1, "Борис").unwrap();
    app.close();
    app.action("win.find");
    app.fill("find-words", "борис");
    until("their photo among the results", || {
        let seen = &mut |w: &gtk::Widget| {
            w.downcast_ref::<adw::Avatar>().is_some_and(|a| a.custom_image().is_some())
        };
        walk(app.get::<gtk::ListBox>("found").upcast_ref(), seen)
    });
    app.shot("45-found");
    app.close();
    app.gone("find-words");
    app.action("win.about");
    app.enter("person-stories");
    app.get::<gtk::Picture>("story-photo");

    // Hidden: neither the ring nor who has seen ours, until the password is named.
    client.hide(1, "тихий омут").unwrap();
    until("viewing closed", || app.find::<gtk::Entry>("story-text").is_none().then_some(()));
    // The profile below it says no less about them.
    app.no_dialog();
    app.select(None);
    app.gone("ring-1");
    app.action("win.stories");
    app.see("Посмотрели 0 из 0");
    app.see("Увидят контактов: 0.");
    assert!(app.find::<gtk::Widget>("stories-of-1").is_none());
    until("pictures of the hidden one erased", || (app.faces.borrow().len() == 1).then_some(()));
    assert!(client.reveal("тихий омут").unwrap());
    app.see("Посмотрели 1 из 1");
    app.get::<gtk::Widget>("stories-of-1").activate();
    app.get::<gtk::Picture>("story-photo");
    app.veil();
    app.gone("ring-1");
    app.no_dialog();

    // Taken back: gone on both sides.
    client.reveal("тихий омут").unwrap();
    client.unhide(1).unwrap();
    let seq = client.my_stories().unwrap()[0].seq;
    app.action("win.stories");
    app.click(&format!("unstory-{seq}"));
    app.agree();
    app.see("Пока ничего");
    until("the friend does not have it either", || {
        friend.stories().unwrap().is_empty().then_some(())
    });
    friend.drop_story(first).unwrap();
    app.gone("ring-1");
    app.close();
    app.window.close();
    forgotten(app, "stories");
    running.abort();
}

/// From the greeting to the password: the terms are read on the way, and a way back loses nothing.
fn first_start(app: &Rc<App>, dir: &Path) {
    let part = |to: f64| {
        let bar = app.get::<gtk::ProgressBar>("steps");
        until("the way so far", || ((bar.fraction() - to).abs() < 0.01).then_some(()));
    };
    app.see(slogan());
    part(0.2);
    app.see("Beta");
    app.pause(1200);
    app.shot("1-hello");
    assert!(app.find::<gtk::Button>("back").is_none());
    app.click("hello-next");
    part(0.4);
    // They go by on their own until one of them is pressed.
    let fact = |i: usize| app.get::<gtk::ToggleButton>(&format!("fact-{i}"));
    for (i, (_, title, about)) in facts().into_iter().enumerate() {
        app.see(title);
        if i == 2 {
            app.shot("1-truth-alone");
            app.click("fact-0");
            app.click("fact-2");
        }
        if i > 2 {
            app.click(&format!("fact-{i}"));
        }
        until("the next one", || fact(i).is_active().then_some(()));
        app.see(about);
        assert_eq!((0..9).filter(|i| fact(*i).is_active()).count(), 1);
    }
    app.see(consent());
    app.click("fact-4");
    app.pause(4500);
    assert!(fact(4).is_active(), "it went on although it was touched");
    app.shot("1-truth");
    let (width, height) = app.window.default_size();
    app.window.set_default_size(360, 640);
    app.pause(300);
    app.shot("1-truth-narrow");
    assert!(fact(4).is_active(), "it began again");
    app.window.set_default_size(width, height);
    app.action("win.terms");
    app.see(msgr_words::first::Paper::Terms.title());
    app.shot("1-terms");
    app.close();
    app.click("truth-accept");
    part(0.6);
    app.fill("me-name", "Анна-Мария-Луиза-Шарлотта");
    assert_eq!(app.get::<adw::EntryRow>("me-name").text(), "Анна-Мария-Луиза");
    app.fill("me-name", "Анна");
    app.fill("me-about", "Люблю тишину");
    let file = dir.join("me.png");
    std::fs::write(&file, b"not a picture").unwrap();
    app.new_face(&gio::File::for_path(&file));
    app.see(tr("Not recognized"));
    assert!(app.find::<gtk::Button>("me-remove").is_none());
    std::fs::write(&file, evening()).unwrap();
    // Found first: on a slow machine the photo would be ready before the row is.
    let about: adw::EntryRow = app.get("me-about");
    app.new_face(&gio::File::for_path(&file));
    about.emit_by_name::<()>("entry-activated", &[]);
    assert_eq!(app.start.welcome.step(), welcome::PROFILE, "gone without the photo");
    app.get::<gtk::Button>("me-remove");
    app.window.set_default_size(360, 640);
    app.pause(800);
    app.shot("1-me-narrow");
    app.window.set_default_size(width, height);
    app.pause(300);
    app.shot("1-me");
    app.click("me-next");
    part(0.8);
    app.click("back");
    part(0.6);
    assert_eq!(app.get::<adw::EntryRow>("me-name").text(), "Анна");
    app.click("me-next");
    app.pause(500);
    // The screen is locked on the way: what was typed goes, and the way begins again.
    app.leave_start();
    app.see(slogan());
    assert!(app.start.language.is_visible());
    app.click("hello-next");
    app.click("truth-accept");
    assert!(
        app.get::<adw::EntryRow>("me-name").text().is_empty() && !app.start.language.is_visible()
    );
    // The same while the database is being made, and then that fails.
    app.click("me-next");
    app.fill("password", "верный пароль");
    app.fill("again", "верный пароль");
    let home = app.config.db.parent().unwrap();
    let away = home.with_extension("away");
    let moved = std::fs::rename(home, &away);
    std::fs::write(home, "taken").unwrap();
    // Without a turn of the loop between them: it may fail at once.
    let submit: gtk::Button = app.get("submit");
    submit.emit_clicked();
    assert!(!submit.is_sensitive() && !app.start.welcome.back.is_sensitive());
    app.leave_start();
    app.see(slogan());
    let said = app.said.borrow().as_ref().map(adw::Toast::timeout);
    assert!(app.start.welcome.back.is_sensitive() && said == Some(0), "it says why");
    std::fs::remove_file(home).unwrap();
    moved.and_then(|()| std::fs::rename(away, home)).ok();
    app.click("hello-next");
    app.click("truth-accept");
    app.fill("me-name", "Анна");
    app.fill("me-about", "Люблю тишину");
    app.new_face(&gio::File::for_path(&file));
    app.get::<gtk::Button>("me-remove");
    app.click("me-next");
    app.pause(500);
}

fn emphasis_and_links(app: &Rc<App>, friend: &Client, at_b: u32) {
    let client = app.client().unwrap();
    let entry: gtk::Entry = app.get("entry");
    let style = |name: &str, from, to| {
        entry.select_region(from, to);
        entry.activate_action(&format!("style.{name}"), None).unwrap();
    };
    let bold = |start, end| Run { start, end, style: BOLD };
    let written = || app.chat.emphasis.read(&entry).runs();
    entry.set_text("Завтра в семь");
    style("bold", 0, 6);
    assert_eq!(written(), [bold(0, 12)]);
    // Letters typed inside belong to the word, those at its edges do not, and what is deleted takes its style along.
    let type_in = |text: &str, mut at: i32| entry.insert_text(text, &mut at);
    type_in("и", 3);
    type_in("!", 7);
    type_in("Да, ", 0);
    // What is drawn has to be what is sent.
    let drawn = || {
        let all = entry.attributes().unwrap().attributes();
        all.iter().map(|a| (a.start_index(), a.end_index())).collect::<Vec<_>>()
    };
    assert_eq!((entry.text().as_str(), written()), ("Да, Завитра! в семь", vec![bold(6, 20)]));
    assert_eq!(drawn(), [(6, 20)]);
    entry.delete_text(7, 8);
    assert_eq!((written(), drawn()), (vec![bold(6, 18)], vec![(6, 18)]));
    entry.delete_text(0, 1);
    assert_eq!(drawn(), [(4, 16)]);
    type_in("Д", 0);
    // All of it has the style already only the second time.
    style("strike", 4, 13);
    style("bold", 0, 6);
    style("bold", 0, 6);
    let kept = app.chat.emphasis.read(&entry);
    let struck = Run { start: 6, end: 10, style: STRIKE };
    let both = Run { start: 10, end: 18, style: BOLD | STRIKE };
    let tail = Run { start: 18, end: 22, style: STRIKE };
    assert_eq!(kept.runs(), [struck, both, tail]);
    app.shot("24-emphasis");
    // Another chat has its own draft, and this one comes back as it was.
    app.select(None);
    assert!(written().is_empty());
    app.select(Some(1));
    assert_eq!(app.chat.emphasis.read(&entry), kept);
    app.click("send");
    let text = |m: Message| if let Body::Text(t) = m.body { Some(t) } else { None };
    let got = until("the words with their styles", || {
        text(friend.messages(at_b, 1).unwrap().pop()?).filter(|t| *t == kept)
    });
    assert_eq!(got.runs(), kept.runs());
    assert!(entry.text().is_empty() && client.draft(1).unwrap().text.is_empty());

    smiles(app);
    stickers(app, friend, at_b);
    hidden_words(app, friend, at_b);
    long_letters(app, friend, at_b);

    // A link only asks, and what it asks about is the address, not what is written.
    let channel = client.create_channel("Свой").unwrap();
    let own = client.channels().unwrap().remove(0).link.to_string();
    client.remove_channel(channel).unwrap();
    friend.send_text(at_b, format!("<b>тут</b> https://пример.рф/ и {own}")).unwrap();
    app.see("<b>тут</b> https://пример.рф/ и");
    let seq = client.messages(1, 1).unwrap()[0].seq;
    let press = |address: &str| {
        let label: gtk::Label = app.get(&format!("text-{seq}"));
        assert!(label.emit_by_name::<bool>("activate-link", &[&address]));
    };
    press("https://xn--e1afmkfd.xn--p1ai/");
    app.see("Название сайта: пример.рф\n\nhttps://xn--e1afmkfd.xn--p1ai/");
    app.shot("25-link");
    let dialog = app.window.visible_dialog().unwrap().downcast::<adw::AlertDialog>().unwrap();
    dialog.emit_by_name::<()>("response", &[&"copy"]);
    put_away(dialog.upcast_ref());
    press(&own);
    until("our own link", || (app.find::<gtk::Editable>("join-link")?.text() == own).then_some(()));
    app.close();
    // The question about a link goes with its letter.
    press("https://xn--e1afmkfd.xn--p1ai/");
    app.see("Название сайта: пример.рф");
    client.remove_message(1, seq).unwrap();
    app.no_dialog();
}

/// Words under sand: a press uncovers them until the chat is left. Shortcuts of a Mac with a Russian layout.
fn hidden_words(app: &Rc<App>, friend: &Client, at_b: u32) {
    let client = app.client().unwrap();
    let hidden = |start, end| Run { start, end, style: HIDDEN };
    let text = |m: Message| if let Body::Text(t) = m.body { Some(t) } else { None };
    app.fill("entry", "Не хотел бы, чтобы **https://a.com видно** было");
    app.click("send");
    let got = until("the hidden words", || {
        text(friend.messages(at_b, 1).unwrap().pop()?).filter(|t| t.plain().ends_with("видно было"))
    });
    assert_eq!(got.runs(), [hidden(33, 57)]);
    app.see("Не хотел бы, чтобы ▒▒▒");
    let seq = client.messages(1, 1).unwrap()[0].seq;
    let (veil, label) = (format!("veil-{seq}"), format!("text-{seq}"));
    let words = || app.get::<gtk::Label>(&label);
    app.jump(seq);
    app.pause(2500);
    app.shot("26-hidden");
    assert!(!words().is_selectable() && !words().uses_markup());
    // Beside the sand a press does nothing.
    app.mouse(&words(), (10.0, 8.0), "click 1");
    app.pause(500);
    assert!(app.find::<gtk::Widget>(&veil).is_some());
    let index = words().text().find("видно").unwrap();
    let place = words().layout().index_to_pos(i32::try_from(index).unwrap());
    let place = (place.x() / gtk::pango::SCALE + 8, place.y() / gtk::pango::SCALE + 8);
    app.mouse(&words(), (place.0 as f32, place.1 as f32), "click 1");
    app.gone(&veil);
    assert!(words().is_selectable() && words().uses_markup());
    // Until the chat is left, and then only from the menu for whoever has no mouse.
    app.select(None);
    app.select(Some(1));
    app.get::<gtk::Widget>(&veil);
    // The letter is drawn anew while the sand is still going away.
    app.reveal(seq);
    app.pause(100);
    app.renew_letters(|m| m.seq == seq);
    app.gone(&veil);
    assert!(words().is_selectable());
    app.select(None);
    app.select(Some(1));
    app.get::<gtk::Widget>(&veil);
    // Copied from under the sand, the words stay hidden.
    let copied = || {
        app.letter(seq, "copy");
        let copy = app.window.clipboard().content().unwrap().value(glib::Type::STRING).unwrap();
        copy.get::<String>().unwrap()
    };
    assert!(copied().starts_with("Не хотел бы, чтобы ▒"), "{}", copied());
    app.letter(seq, "uncover");
    app.gone(&veil);
    assert!(copied().ends_with("видно было"));

    // The keys of a Mac come with letters GTK does not look for.
    let entry: gtk::Entry = app.get("entry");
    entry.set_text("слово");
    entry.grab_focus_without_selecting();
    let press = |code, shift| assert!(crate::keys::press(&app.window, code, shift), "{code}");
    press(0, false);
    press(11, false);
    press(34, false);
    press(7, true);
    press(35, true);
    let all = BOLD | ITALIC | STRIKE | HIDDEN;
    assert_eq!(app.chat.emphasis.read(&entry).runs(), [Run { start: 0, end: 10, style: all }]);
    app.shot("26-hidden-field");
    press(7, false);
    assert!(entry.text().is_empty());
    press(9, false);
    until("pasted", || (entry.text() == "слово").then_some(()));
    assert!(!crate::keys::press(&app.window, 99, false));
    entry.set_text("");
}

/// Only the beginning of a long letter is shown until somebody asks for the rest.
fn long_letters(app: &Rc<App>, friend: &Client, at_b: u32) {
    let client = app.client().unwrap();
    let text = format!("Начало\n{}самый конец https://a.com", "слово за словом ".repeat(120));
    friend.send_text(at_b, text.as_str()).unwrap();
    app.see("Нажмите, чтобы увидеть полностью");
    let seq = client.messages(1, 1).unwrap()[0].seq;
    let shown = || app.get::<gtk::Label>(&format!("text-{seq}")).text();
    assert!(shown().starts_with("Начало") && shown().chars().count() < 900);
    app.shot("26-long");
    app.click(&format!("whole-{seq}"));
    until("all of it", || shown().ends_with("https://a.com").then_some(()));
    app.gone(&format!("whole-{seq}"));
    app.shot("26-long-whole");
    app.select(None);
    app.select(Some(1));
    app.get::<gtk::Button>(&format!("whole-{seq}"));
    // Whoever has found it by its end wants to see that.
    app.jump(seq);
    app.gone(&format!("whole-{seq}"));
}

/// The panel of emoji: opened by a press, searched in two languages, and closed by the second press.
fn smiles(app: &Rc<App>) {
    let entry: gtk::Entry = app.get("entry");
    entry.set_text("Да!");
    entry.set_position(2);
    let button: gtk::Widget = app.get("smiles");
    let open = || button.downcast_ref::<gtk::MenuButton>().unwrap().is_active();
    app.mouse(&button, (14.0, 14.0), "click 1");
    app.see("Часто используемые");
    app.pause(400);
    app.shot("27-smiles");
    app.click("emoji-🔥");
    assert_eq!(entry.text(), "Да🔥!");
    // A group is opened at its beginning.
    let last = walk(app.window.upcast_ref(), &mut |w| {
        w.is_mapped() && w.tooltip_text().is_some_and(|t| t == "Еда и напитки")
    });
    last.unwrap().downcast::<gtk::Button>().unwrap().emit_clicked();
    app.get::<gtk::Button>("emoji-🍎");
    app.pause(300);
    app.shot("27-smiles-food");
    app.get::<gtk::SearchEntry>("seek-emoji").set_text("машет");
    app.gone("emoji-🍎");
    app.pause(300);
    // The same with other colours of the skin.
    let wave = app.get::<gtk::Button>("emoji-👋");
    app.mouse(&wave, (10.0, 10.0), "click 3");
    app.get::<gtk::Button>("emoji-👋🏿");
    app.pause(300);
    app.shot("27-smiles-others");
    app.click("emoji-👋🏿");
    assert_eq!(entry.text(), "Да🔥👋🏿!");
    // From the keyboard too: it goes to the colours and comes back.
    let focus = || gtk::prelude::GtkWindowExt::focus(&app.window).unwrap();
    until("back at the emoji", || (focus() == wave).then_some(()));
    app.mouse(&wave, (10.0, 10.0), "key shift+F10");
    until("at the colours", || {
        focus().ancestor(gtk::Revealer::static_type()).filter(|w| w.widget_name() == "others")
    });
    app.mouse(&wave, (10.0, 10.0), "key Tab key Return");
    until("another colour", || (entry.text() == "Да🔥👋🏿👋🏻!").then_some(()));
    assert!(focus() == wave);
    app.get::<gtk::SearchEntry>("seek-emoji").set_text("нетттакого");
    app.see("Ничего не нашлось");
    assert!(open());
    app.mouse(&button, (14.0, 14.0), "click 1");
    until("the panel is closed", || (!open()).then_some(()));
    until("the keyboard is at the words", || entry.focus_child().is_some().then_some(()));
    entry.set_text("");
}

/// Ours out of the panel, one that a newer program has, and one made from a picture.
fn stickers(app: &Rc<App>, friend: &Client, at_b: u32) {
    let client = app.client().unwrap();
    let last = |c: &Client, chat| c.messages(chat, 1).unwrap().pop().unwrap();
    let button: gtk::Widget = app.get("smiles");
    // Found anew each time: a letter that has just come is drawn once more when it is read.
    let drawn = |name: &str| {
        until(&format!("{name} is drawn"), || app.find::<gtk::Picture>(name)?.paintable())
    };
    // Holding opens them, and the emoji are one press away.
    app.mouse(&button, (14.0, 14.0), "mousedown 1 sleep 1 mouseup 1");
    let page: gtk::ToggleButton = app.get("page-stickers");
    assert!(page.is_active());
    let one = app.get::<gtk::Button>("sticker-0-0");
    let picture = app.get::<gtk::Picture>("look-sticker-0-0");
    let still = drawn("look-sticker-0-19");
    assert!(still.intrinsic_width() >= 64);
    app.pause(400);
    app.shot("31-stickers");
    // It moves under the pointer and stands without it.
    let still = picture.paintable();
    app.mouse(&one, (30.0, 30.0), "sleep 0.1");
    until("it moves", || (picture.paintable() != still).then_some(()));
    app.mouse(&one, (30.0, 30.0), "click 1");
    until("the panel is closed", || {
        (!button.downcast_ref::<gtk::MenuButton>().unwrap().is_active()).then_some(())
    });
    let ours = last(&client, 1);
    assert!(matches!(&ours.body, Body::Sticker(s) if (s.set, s.number) == (0, 0)));
    let name = format!("sticker-{}", ours.seq);
    let first = drawn(&name);
    until("it moves in the chat", || {
        (app.get::<gtk::Picture>(&name).paintable().as_ref() != Some(&first)).then_some(())
    });
    app.see("Вы: 👍 Стикер");
    until("the friend has it", || {
        matches!(last(friend, at_b).body, Body::Sticker(_)).then_some(())
    });
    app.shot("32-sticker");

    // An emoji alone in the field brings up what goes with it; with words beside it, nothing.
    app.fill("entry", "❤");
    app.get::<gtk::Button>("hint-0-17");
    drawn("look-hint-0-6");
    app.pause(400);
    app.shot("35-sticker-hints");
    // So it is when it comes back as a draft.
    app.select(None);
    app.gone("hint-0-17");
    app.select(Some(1));
    app.get::<gtk::Button>("hint-0-17");
    // Neither over a file that waits nor in the memory of a locked window.
    app.chat.show_taking(crate::chat::Taking::File { sounds: false });
    app.gone("hint-0-17");
    app.chat.show_taking(crate::chat::Taking::No);
    app.get::<gtk::Button>("hint-0-17");
    app.chat.renew_panel();
    assert!(app.chat.hints.child().is_none());
    app.fill("entry", "❤ да");
    app.gone("hint-0-17");
    app.fill("entry", "🥺");
    app.click("hint-0-19");
    app.gone("hint-0-19");
    assert!(app.get::<gtk::Entry>("entry").text().is_empty());
    assert!(matches!(&last(&client, 1).body, Body::Sticker(s) if (s.set, s.number) == (0, 19)));
    let newer = Sticker { set: 200, number: 7, emoji: "🔥".into() };
    friend.send_sticker(at_b, None, newer).unwrap();
    app.see("🔥");
    app.see("🔥 Стикер");

    // Theirs waits under the fog where photos do, and then a press uncovers it.
    let mut png = std::io::Cursor::new(Vec::new());
    let red = image::RgbaImage::from_fn(300, 200, |x, _| image::Rgba([200, x as u8, 9, 255]));
    red.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let (file, shape) = msgr_pack::prepare(png.get_ref()).unwrap();
    app.change_settings(|all| all.blur = true);
    friend.answer_media(at_b, None, file, shape.into(), false).unwrap();
    let seq = until("their sticker", || {
        let m = last(&client, 1);
        matches!(m.body, Body::Media { kind: Kind::Sticker { .. }, ready: true, .. })
            .then_some(m.seq)
    });
    let name = format!("sticker-{seq}");
    assert!(!drawn(&name).is::<gdk::Texture>());
    // GTK 4.14 under X11 loses the first press where the panel has been, unless the pointer leaves that place first.
    app.mouse(&app.window, (60.0, 300.0), "");
    app.mouse(&app.get::<gtk::Picture>(&name), (20.0, 20.0), "click 1");
    let uncovered = |name: &str| {
        until("uncovered", || {
            app.get::<gtk::Picture>(name).paintable().filter(|p| p.is::<gdk::Texture>())
        })
    };
    uncovered(&name);
    app.pause(600);
    // Two quick presses answer the letter as anywhere else, and nothing is asked over the answer.
    app.mouse(&app.get::<gtk::Picture>(&name), (20.0, 20.0), "click --repeat 2 --delay 60 1");
    until("an answer", || app.quoted.get().filter(|to| *to == seq));
    app.pause(1200);
    app.no_dialog();
    // Also when it is being answered already.
    app.mouse(&app.get::<gtk::Picture>(&name), (20.0, 20.0), "click --repeat 2 --delay 60 1");
    app.pause(1200);
    app.no_dialog();
    app.unquote();
    // The next press offers to keep it, and so it is asked only once.
    app.mouse(&app.get::<gtk::Picture>(&name), (20.0, 20.0), "click 1");
    app.see(tr("Add the sticker to yours?"));
    app.pause(400);
    app.shot("36-keep-sticker");
    app.agree();
    app.see(tr("The sticker is among yours"));
    let mine = client.my_stickers().unwrap();
    assert_eq!(mine.len(), 1);
    app.pause(600);
    app.mouse(&app.get::<gtk::Picture>(&name), (20.0, 20.0), "click 1");
    app.pause(1200);
    app.no_dialog();
    // From the keyboard the fog is lifted in the menu, and only then can the sticker be kept.
    let blue = image::RgbaImage::from_fn(200, 200, |x, _| image::Rgba([9, x as u8, 200, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    blue.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let (file, shape) = msgr_pack::prepare(png.get_ref()).unwrap();
    friend.answer_media(at_b, None, file, shape.into(), false).unwrap();
    let other = until("the blue one", || {
        let m = last(&client, 1);
        (m.seq > seq && matches!(m.body, Body::Media { ready: true, .. })).then_some(m.seq)
    });
    let name = format!("sticker-{other}");
    assert!(!drawn(&name).is::<gdk::Texture>());
    app.letter(other, "show");
    uncovered(&name);
    app.letter(other, "keep");
    until("two of one's own", || (client.my_stickers().unwrap().len() == 2).then_some(()));
    // It goes from the panel like any other, and what is one's own is never under the fog.
    app.mouse(&button, (14.0, 14.0), "mousedown 1 sleep 1 mouseup 1");
    let kept = format!("sticker-mine-{}", mine[0]);
    drawn(&format!("look-{kept}"));
    app.pause(400);
    app.shot("37-my-stickers");
    // One that does not move is drawn once under the pointer, and not without end.
    app.mouse(&app.get::<gtk::Button>(&kept), (30.0, 30.0), "sleep 0.1");
    app.pause(700);
    let look = app.get::<gtk::Picture>(&format!("look-{kept}"));
    let drawn_once = look.paintable();
    app.pause(400);
    assert_eq!(look.paintable(), drawn_once);
    app.click(&kept);
    let sent = until("it is sent", || {
        let m = last(&client, 1);
        let own = matches!(m.body, Body::Media { kind: Kind::Sticker { .. }, .. }) && m.outgoing;
        own.then_some(m.seq)
    });
    assert!(drawn(&format!("sticker-{sent}")).is::<gdk::Texture>());
    // Here the panel has been too.
    app.mouse(&app.window, (60.0, 300.0), "");
    app.mouse(&button, (14.0, 14.0), "mousedown 1 sleep 1 mouseup 1");
    app.mouse(&app.get::<gtk::Button>(&kept), (30.0, 30.0), "click 3");
    app.see(tr("Remove the sticker?"));
    app.agree();
    until("it is gone", || (client.my_stickers().unwrap().len() == 1).then_some(()));
    app.change_settings(|all| all.blur = false);

    // One of a picture is shown before it goes.
    let raw = png.into_inner();
    app.make_sticker(move || Ok(msgr_pack::prepare(&raw)?), 1, None);
    drawn("sticker-made");
    app.pause(500);
    app.shot("33-own-sticker");
    // The second press of a double one reaches a dialog that is going away.
    let send = app.get::<gtk::Button>("sticker-send");
    app.click("sticker-send");
    assert!(!send.is_sensitive());
    app.no_dialog();
    until("the friend has it", || {
        matches!(
            last(friend, at_b).body,
            Body::Media { kind: Kind::Sticker { .. }, ready: true, .. }
        )
        .then_some(())
    });
    // What is not a picture is refused before anything is sent.
    app.make_sticker(|| Ok(msgr_pack::prepare(b"GIF89a")?), 1, None);
    app.no_dialog();
    app.pause(300);
    app.shot("34-stickers-in-chat");
    sets_of_stickers(app, friend, at_b);
}

/// A set from a file and from a letter: looked through, kept, sent, saved and removed.
fn sets_of_stickers(app: &Rc<App>, friend: &Client, at_b: u32) {
    let client = app.client().unwrap();
    let last = |c: &Client, chat| c.messages(chat, 1).unwrap().pop().unwrap();
    let drawn = |name: &str| {
        until(&format!("{name} is drawn"), || app.find::<gtk::Picture>(name)?.paintable())
    };
    let round = |word: &str, emoji: &[&str], red: u8| {
        let mut png = std::io::Cursor::new(Vec::new());
        let ball = |x: u32, y: u32| x.abs_diff(80).pow(2) + y.abs_diff(80).pow(2) < 5000;
        let ball = |x, y| image::Rgba([red, 120, x as u8, 255 * u8::from(ball(x, y))]);
        let picture = image::RgbaImage::from_fn(160, 160, ball);
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let sticker = msgr_pack::Sticker {
            word: word.into(),
            emoji: emoji.iter().map(|e| (*e).to_owned()).collect(),
        };
        (sticker, msgr_pack::prepare(png.get_ref()).unwrap().0)
    };
    let raw = msgr_pack::Set::write(
        "Balls",
        &[round("Red ball", &["🔴", "🥳"], 250), round("Sad", &["😢"], 10)],
    );
    let raw = raw.unwrap();
    let dir = temp("sets");
    let from = dir.join("balls.pwngerStick");
    std::fs::write(&from, &raw).unwrap();
    let path = from.clone();
    app.show_pack(None, move |_| Pack::at(&path));
    drawn("look-pack-1");
    app.see("Стикеров: 2");
    app.see("Red ball");
    let full = app.get::<gtk::Label>("pack-full").text();
    assert!(full.starts_with("Balls__") && full.len() == 37);
    app.pause(500);
    app.shot("36-set");
    app.click("pack-add");
    app.get::<gtk::Button>("pack-remove");
    app.close();
    let id = client.sets().unwrap()[0].id;

    // It is in the panel at once, and its stickers go from there and from the hints.
    let button: gtk::Widget = app.get("smiles");
    // Here the panel has been as well.
    app.mouse(&app.window, (60.0, 300.0), "");
    app.mouse(&button, (14.0, 14.0), "mousedown 1 sleep 1 mouseup 1");
    app.click(&format!("tab-k{id}"));
    drawn(&format!("look-sticker-k{id}-1"));
    app.pause(400);
    app.shot("37-set-in-the-panel");
    // Only a question: nothing is opened from here without an answer.
    app.click("pack-make");
    app.see("pwnger.github.io/stickers");
    app.close();
    app.mouse(&button, (14.0, 14.0), "mousedown 1 sleep 1 mouseup 1");
    app.click(&format!("sticker-k{id}-1"));
    let is_own = |m: &Message| matches!(m.body, Body::Media { kind: Kind::Sticker { .. }, .. });
    until("our own sticker", || is_own(&last(&client, 1)).then_some(()));
    app.fill("entry", "🥳");
    app.click(&format!("hint-k{id}-0"));
    app.gone(&format!("hint-k{id}-0"));

    // Another program has damaged it, or somebody has given it the name of this one.
    let digits = full.rsplit('_').next().unwrap();
    let other = msgr_pack::Set::write("Balls", &[round("Red ball", &["🔴"], 9)]).unwrap();
    let mut damaged = raw.clone();
    damaged[raw.len() - 1] ^= 1;
    for (name, raw) in [(format!("Balls__{digits}"), other), ("x".into(), damaged)] {
        let path = dir.join(format!("{name}.pwngerStick"));
        std::fs::write(&path, raw).unwrap();
        app.show_pack(None, move |_| Pack::at(&path));
        app.see(tr::error(ClientError::BadSet));
        app.no_dialog();
        app.hush();
    }

    // To the friend and back again.
    let path = from.clone();
    app.show_pack(None, move |_| Pack::at(&path));
    app.click("pack-send");
    app.no_dialog();
    let theirs = until("the friend has the set", || {
        let m = last(friend, at_b);
        matches!(m.body, Body::Media { kind: Kind::Set { count: 2 }, ready: true, .. })
            .then_some(m.seq)
    });
    let set = friend.set_in(at_b, theirs).unwrap();
    friend.send_set(at_b, None, &set).unwrap();
    let seq = until("their set", || {
        let m = last(&client, 1);
        let whole = matches!(m.body, Body::Media { kind: Kind::Set { .. }, ready: true, .. });
        (whole && !m.outgoing).then_some(m.seq)
    });
    app.see("Набор стикеров: Balls");
    app.pause(500);
    app.shot("38-set-in-a-letter");
    // Nothing of theirs is drawn before the set is opened.
    assert!(app.find::<gtk::Picture>(&format!("sticker-{seq}")).is_none());
    app.click(&format!("set-{seq}"));
    app.get::<gtk::Button>("pack-remove");
    let to = dir.join("saved.pwngerStick");
    app.save_pack(Arc::new(client.set(id).unwrap()), to.clone());
    until("saved", || std::fs::read(&to).ok().filter(|saved| *saved == raw));
    app.fill("entry", "🥳");
    app.get::<gtk::Button>(&format!("hint-k{id}-0"));
    app.click("pack-remove");
    app.agree();
    app.no_dialog();
    assert!(client.sets().unwrap().is_empty());
    app.gone(&format!("hint-k{id}-0"));
    app.fill("entry", "");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A letter at the top of the chat: from the menu and from the other side, one after another, with a line about it.
fn pinned(app: &Rc<App>, friend: &Client, at_b: u32) {
    let client = app.client().unwrap();
    let texts = ["первое важное", "второе важное"].map(|text| {
        friend.send_text(at_b, text).unwrap();
        app.see(text);
        client.messages(1, 1).unwrap()[0].seq
    });
    let there = |n: usize| {
        let pins = friend.pinned(at_b).unwrap();
        (pins.len() == n).then(|| pins.iter().map(|m| m.seq).collect::<Vec<_>>())
    };
    let bar = &app.chat.pins.bar;
    assert!(!bar.reveals_child());
    app.letter(texts[0], "pin");
    app.see("Вы закрепили сообщение");
    app.see("Закреплённое сообщение");
    assert!(bar.reveals_child());
    until("the friend has the pin", || there(1));
    // The other side pins one too, and that one is shown.
    let second = friend.messages(at_b, 3).unwrap().into_iter();
    let mut second =
        second.filter(|m| matches!(&m.body, Body::Text(t) if t.plain() == "второе важное"));
    friend.pin_letter(at_b, second.next_back().unwrap().seq, true).unwrap();
    app.see("Борис: сообщение закреплено");
    app.see("Закреплённое сообщение 2 из 2");
    app.pause(500);
    app.shot("30-pinned");
    for (now, next) in [(1, "1 из 2"), (0, "2 из 2")] {
        app.click("pinned");
        let letter = app.get::<gtk::Widget>(&format!("letter-{}", texts[now]));
        until("the letter is shown", || letter.has_css_class("aimed").then_some(()));
        app.see(&format!("Закреплённое сообщение {next}"));
    }
    // The line about it leads there too.
    let line = client.messages(1, 1).unwrap()[0].seq;
    app.click(&format!("pin-line-{line}"));
    app.click("unpin");
    app.agree();
    app.see("Вы открепили сообщение");
    app.see("Закреплённое сообщение");
    until("one is left there", || there(1));
    let left = friend.pinned(at_b).unwrap()[0].seq;
    friend.pin_letter(at_b, left, false).unwrap();
    app.see("Борис: сообщение откреплено");
    until("the bar goes", || (!bar.reveals_child()).then_some(()));
    app.open_chat(Some(1), true);
}

/// Letters in another language: what is downloaded for them, and what then stands in the chat.
fn languages(app: &Rc<App>, friend: &Client, at_b: u32, dir: &Path) {
    let client = app.client().unwrap();
    let last = || client.messages(1, 1).unwrap().pop().unwrap().seq;
    let text = |seq: u64| app.get::<gtk::Label>(&format!("text-{seq}")).text();
    friend.send_text(at_b, "Ahoj, jak se máš?").unwrap();
    app.see("Ahoj, jak se máš?");
    let seq = last();
    // Nothing is there and nothing comes without a question. By hand one gets to the page of downloads, where the general
    // package is marked.
    app.letter(seq, "translate");
    app.see("Скачать общий пакет?");
    app.agree();
    app.see("Отличает языки друг от друга и переводит на ваш: Русский");
    assert!(app.get::<adw::ActionRow>("offer-en").has_css_class("sought"));
    assert!(
        app.find::<gtk::Widget>("offer-ru").is_none(),
        "nobody reads their own language translated"
    );
    app.shot("31-languages");
    app.fill("tongue-find", "немец");
    until("the others are gone", || app.find::<gtk::Widget>("offer-cs").is_none().then_some(()));
    app.fill("tongue-find", "");
    app.click("take-en");
    app.see("создателей Firefox");
    app.shot("32-language");
    app.window.visible_dialog().unwrap().close();
    app.pause(500);
    assert_eq!(client.tongues().unwrap(), (Some("ru".into()), Vec::new()));
    app.close();
    app.no_dialog();

    // The page of translation: the language of the window is the own one, and the arrow calls.
    app.action("win.tongues");
    assert_eq!(app.get::<gtk::Label>("tongue-into").label(), "Русский");
    assert!(app.get::<gtk::Button>("tongue-add").has_css_class("calls"));
    app.shot("33-translation");
    // The connection breaks halfway, and one sees how much is here. The general package comes with the first language.
    let broken = dir.join("net/broken");
    std::fs::write(&broken, "").unwrap();
    app.click("tongue-add");
    app.click("take-cs");
    app.see("Общий пакет придёт вместе с ним");
    app.decide("tor");
    let state = |code: &str| {
        let name = app.get::<gtk::Stack>(&format!("state-{code}")).visible_child_name();
        name.unwrap().to_string()
    };
    until("both are coming", || (state("en") == "comes" && state("cs") == "comes").then_some(()));
    assert_eq!(state("de"), "take");
    app.shot("33-half");
    // Under way it may still be asked for another way.
    app.click("state-again-cs");
    app.decide("direct");
    std::fs::remove_file(broken).unwrap();
    app.click("take-de");
    app.decide("direct");
    until("all of them", || {
        ["en", "cs", "de"].iter().all(|code| state(code) == "here").then_some(())
    });
    app.close();
    app.see("Русский, и отличает языки · 0.6 МБ");
    app.see("Čeština · Чешский");
    assert!(!app.get::<gtk::Button>("tongue-add").has_css_class("calls"));
    let (_, all) = client.tongues().unwrap();
    assert!(all.iter().all(|had| had.ready && had.direct != had.own));
    app.pause(500);
    app.shot("34-tongues");
    app.close();
    app.no_dialog();

    // One letter by hand, and back. Words chosen in the original are not chosen in the translation.
    let label = app.get::<gtk::Label>(&format!("text-{seq}"));
    label.grab_focus();
    label.select_region(0, 4);
    app.letter(seq, "translate");
    until("the translation", || (text(seq) == "Привет, как дела?").then_some(()));
    assert_eq!(app.get::<gtk::Label>(&format!("text-{seq}")).selection_bounds(), None);
    app.sign("Переведено");
    app.letter_menu(&app.get(&format!("letter-{seq}")), None, false);
    app.pause(300);
    app.shot("34-original");
    // The menu opened once more over the open one: the chat stays where it is.
    app.letter(seq, "original");
    until("the original", || (text(seq) == "Ahoj, jak se máš?").then_some(()));
    app.pause(500);
    let place = app.chat.scroll.vadjustment();
    assert!(place.value() + place.page_size() > place.upper() - 5.0, "at {}", place.value());

    // From now on by themselves, and the language has been found by itself too.
    app.action("win.about");
    let choice = app.get::<adw::SwitchRow>("tongue-chat");
    assert!(!choice.is_active());
    choice.set_active(true);
    until("the language of the chat", || (choice.subtitle().unwrap() == "Чешский").then_some(()));
    app.shot("35-chat-language");
    app.close();
    app.no_dialog();
    friend.send_text(at_b, "Uvidíme se večer").unwrap();
    app.see("Увидимся вечером");
    app.pause(500);
    app.shot("36-translated");

    // What is missing is said at once, on the page that is open too.
    app.action("win.about");
    let choice = app.get::<adw::SwitchRow>("tongue-chat");
    client.remove_tongue("cs").unwrap();
    until("it is missing", || {
        (choice.subtitle().unwrap() == "Ещё не скачан: Чешский").then_some(())
    });
    choice.set_active(false);
    assert_eq!(client.chat_tongue(1).unwrap(), None);
    choice.set_active(true);
    app.see("Скачать язык: Чешский?");
    app.shot("35-missing");
    app.agree();
    assert!(app.get::<adw::ActionRow>("offer-cs").has_css_class("sought"));
    app.close();
    app.get::<adw::SwitchRow>("tongue-chat").set_active(false);
    app.close();
    app.no_dialog();

    // Another language of one's own, and its package comes in place of the former one.
    app.action("win.tongues");
    app.enter("tongue-own");
    app.fill("tongue-find", "англ");
    app.enter("into-en");
    app.decide("direct");
    until("English", || {
        client.tongues().unwrap().1.iter().any(|h| h.own && h.code == "en" && h.ready).then_some(())
    });
    app.see("Английский, и отличает языки · 1 КБ");
    for code in ["de", "en"] {
        app.click(&format!("drop-{code}"));
        app.agree();
        app.gone(&format!("drop-{code}"));
    }
    // The page of downloads knows the language that has been chosen over it.
    app.click("tongue-add");
    app.get::<gtk::Widget>("offer-en");
    app.see("Отличает языки друг от друга и переводит на ваш: Английский");
    client.set_tongue("ru", None).unwrap();
    app.see("Отличает языки друг от друга и переводит на ваш: Русский");
    client.set_tongue("en", None).unwrap();
    app.close();
    app.enter("tongue-own");
    app.enter("into-ru");
    until("no questions without a package", || {
        (client.tongues().unwrap() == (Some("ru".into()), Vec::new())).then_some(())
    });
    app.close();
    app.no_dialog();
}

fn lists(app: &Rc<App>, friend: &Client, at_b: u32) {
    let client = app.client().unwrap();
    app.action("win.list");
    let send = app.get::<gtk::Button>("list-send");
    assert!(!send.is_sensitive());
    app.fill("list-title", "Поход");
    let points = || {
        let mut all = Vec::new();
        walk(app.window.upcast_ref(), &mut |w| {
            if w.widget_name() == "list-point" && w.is_mapped() {
                all.push(w.clone().downcast::<gtk::Entry>().unwrap());
            }
            false
        });
        all
    };
    for (i, text) in ["Палатка", "Спички", "лишнее", "Котелок с крышкой"].iter().enumerate()
    {
        // An empty line is always there for the next one.
        let line = until("the next line", || points().get(i).cloned());
        line.set_text(text);
        line.emit_activate();
    }
    until("five lines", || (points().len() == 5).then_some(()));
    app.see("4 из 32");
    app.shot("28-list-new");
    let removed = points()[2].next_sibling().unwrap().downcast::<gtk::Button>().unwrap();
    removed.emit_clicked();
    until("one less", || (points().len() == 4).then_some(()));
    // Closed, it waits for the next time.
    app.close();
    assert_eq!(client.draft(1).unwrap().list.unwrap().points.len(), 3);
    app.action("win.list");
    until("the draft", || (points().len() == 4).then_some(()));
    assert_eq!(app.get::<gtk::Entry>("list-title").text(), "Поход");
    app.click("list-send");
    app.no_dialog();
    assert_eq!(client.draft(1).unwrap().list, None);
    let last = |c: &Client, id: u32| c.messages(id, 1).unwrap().pop().unwrap();
    let theirs = until("the friend has the list", || {
        Some(last(friend, at_b)).filter(|m| matches!(&m.body, Body::List(l) if l.points.len() == 3))
    });
    let seq = last(&client, 1).seq;
    app.see("0 из 3");
    friend.tick(at_b, theirs.seq, 1, true).unwrap();
    app.see("1 из 3");
    let tick = |i: usize| app.get::<gtk::CheckButton>(&format!("tick-{seq}-{i}"));
    assert!(tick(1).is_active() && tick(1).has_css_class("theirs") && !tick(0).is_active());
    // A real press, and it is seen on the other side.
    app.jump(seq);
    app.pause(2500);
    app.mouse(&tick(0), (8.0, 10.0), "click 1");
    app.see("2 из 3");
    assert!(tick(0).is_active() && !tick(0).has_css_class("theirs"));
    let mine = || last(friend, at_b).ticks.iter().any(|t| !t.mine && t.marks == 1);
    until("the friend sees our tick", || mine().then_some(()));
    // One that others have ticked stays so without ours.
    for own in [true, false] {
        tick(1).activate();
        until("our tick beside theirs", || {
            let ours = last(&client, 1).ticks.iter().any(|t| t.mine && t.marks & 2 != 0);
            (ours == own && tick(1).is_active() && tick(1).has_css_class("theirs") != own)
                .then_some(())
        });
    }
    app.letter(seq, "copy");
    // The receipt for the last tick draws the list anew, and the made-up people below would go.
    let seen = || last(friend, at_b).ticks.iter().any(|t| !t.mine && t.marks & 2 != 0);
    until("the friend sees that the last tick is off", || {
        (!seen() && !client.is_busy()).then_some(())
    });
    app.pause(1500);
    // More than two people: two faces and a plus, and everybody by a press.
    let some =
        Ticked { mine: false, name: "Борис".into(), ..last(&client, 1).ticks[0].clone() };
    let crowd = ["Борис", "Вера", "Глеб", ""].map(|name| Ticked {
        name: name.into(),
        marks: 4,
        ..some.clone()
    });
    app.chat.letters.borrow_mut().iter_mut().find(|m| m.seq == seq).unwrap().ticks = crowd.into();
    app.show_ticks();
    app.see("+");
    app.shot("28-list");
    app.click(&format!("who-{seq}-2"));
    app.see("Глеб");
    app.see("Бывший участник");
    app.see("Котелок с крышкой");
    app.shot("28-list-who");
    // Nobody has ticked it any more.
    app.renew_messages();
    app.no_dialog();
    // The letter that is answered goes while the list is being written, and the list is sent without it.
    friend.send_text(at_b, "что взять?").unwrap();
    app.see("что взять?");
    let asked = last(&client, 1).seq;
    app.letter(asked, "reply");
    app.action("win.list");
    app.fill("list-title", "Забытое");
    client.remove_message(1, asked).unwrap();
    app.close_dialogs();
    // At once: whoever quits takes the database away in the same moment.
    assert_eq!(client.draft(1).unwrap().list.unwrap().title, "Забытое");
    app.no_dialog();
    app.quoted.set(Some(asked));
    app.action("win.list");
    until("the first line", || points().first().cloned()).set_text("соль");
    let send = app.get::<gtk::Button>("list-send");
    app.click("list-send");
    send.emit_clicked();
    app.no_dialog();
    app.shot("28-list-alone");
    let same = |m: &&Message| matches!(&m.body, Body::List(l) if l.title == "Забытое");
    let sent = client.messages(1, 50).unwrap();
    assert_eq!(sent.iter().filter(same).count(), 1, "a double press sends it twice");
    // It would lie over what is pressed next.
    app.hush();
    assert!(matches!(&last(&client, 1).body, Body::List(l) if l.title == "Забытое"));
    app.unquote();
}

/// Files that are dropped, pasted or chosen wait to be sent, photos open first.
fn carried(app: &Rc<App>, friend: &Client, at_b: u32, dir: &Path) {
    let client = app.client().unwrap();
    let last = || friend.messages(at_b, 1).unwrap().pop().unwrap();
    let named = |m: Message| {
        if let Body::Media { name, ready: true, .. } = m.body { name } else { String::new() }
    };
    let (song, notes, photo) =
        (dir.join("гудок.wav"), dir.join("заметки.txt"), dir.join("кот.png"));
    let mut wav = b"RIFF\x24\x7d\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\0\x7d\0\0".to_vec();
    wav.extend(
        (0..16_000).flat_map(|i| (((f64::from(i) * 0.1).sin() * 9000.0) as i16).to_le_bytes()),
    );
    std::fs::write(&song, wav).unwrap();
    std::fs::write(&notes, "раз").unwrap();
    image::RgbImage::from_pixel(300, 200, image::Rgb([200, 90, 30])).save(&photo).unwrap();
    let files = |paths: &[&PathBuf]| {
        let all: Vec<_> = paths.iter().map(gio::File::for_path).collect();
        gdk::FileList::from_array(&all)
    };

    // Dragged by a real mouse over the chat: the chat steps back, and nothing goes by itself.
    let handle =
        gtk::Label::builder().label("⠿ файл").name("handle").halign(gtk::Align::Start).build();
    let source = gtk::DragSource::new();
    source.set_content(Some(&gdk::ContentProvider::for_value(&files(&[&song]).to_value())));
    handle.add_controller(source);
    // The chat may be drawn anew after the last letters, and it is not one of them.
    until("the handle stays", || {
        if handle.root().is_none() {
            app.chat.list.append(&handle);
        }
        app.pause(500);
        app.see_end();
        let place = handle.compute_bounds(&app.chat.scroll)?;
        (f64::from(place.y() + place.height()) <= f64::from(app.chat.scroll.height())).then_some(())
    });
    let step = "mousemove_relative --sync -- 12 -9 sleep 0.05 ".repeat(8);
    app.mouse(&handle, (10.0, 6.0), &format!("mousedown 1 sleep 0.1 {step}"));
    let landing = || app.get::<gtk::Revealer>("landing").reveals_child();
    until("the place to drop", || landing().then_some(()));
    app.shot("29-drop");
    app.mouse(&app.chat.scroll, (120.0, 60.0), "sleep 0.1 mouseup 1");
    app.see("гудок.wav");
    until("no place to drop", || (!landing()).then_some(()));
    app.chat.list.remove(&handle);
    // It can be heard before it goes, and it is not sent as a voice.
    app.get::<gtk::Button>("listen");
    app.see("0:01");
    app.shot("29-waits");
    assert!(app.find::<gtk::Widget>("once").is_none());
    app.click("send");
    until("the sound has come", || (named(last()) == "гудок.wav").then_some(()));
    app.gone("held");

    // Several of them, copied somewhere else: Ctrl+V takes them, and the bin throws them away.
    let clipboard = app.window.clipboard();
    let entry: gtk::Entry = app.get("entry");
    let paste = || {
        entry.grab_focus_without_selecting();
        entry.delegate().and_downcast::<gtk::Text>().unwrap().emit_paste_clipboard();
    };
    clipboard.set(&files(&[&song, &notes]));
    paste();
    // The person goes on typing while the disk is being asked: the next space must not send the files.
    entry.set_text("пишу дальше");
    app.see("Файлов: 2");
    until("the bin is in focus, not the button that sends", || {
        let focus = gtk::prelude::GtkWindowExt::focus(&app.window)?;
        (focus.widget_name() == "cancel").then_some(())
    });
    app.click("cancel");
    app.gone("held");
    entry.set_text("");
    // The same by the real keys. A photo among them opens to be looked over.
    clipboard.set(&files(&[&notes, &photo]));
    app.mouse(&entry, (20.0, 8.0), "click 1 sleep 0.2 key ctrl+v");
    app.get::<gtk::Button>("photo-send");
    app.shot("29-photo");
    app.close();
    app.see("заметки.txt");
    app.click("send");
    until("the notes have come", || (named(last()) == "заметки.txt").then_some(()));
    // A copied picture, and words as ever.
    let texture = gdk::Texture::from_filename(&photo).unwrap();
    clipboard.set_texture(&texture);
    paste();
    // Who goes on typing meanwhile does not send it by the next key, whatever stands in the field then.
    entry.set_text("пишу дальше");
    entry.set_text("");
    let send = app.get::<gtk::Button>("photo-send");
    let page = app.top_dialog().unwrap();
    until("no button waits for a key", || {
        (page.default_widget().is_none() && !send.has_focus()).then_some(())
    });
    app.close();
    entry.set_text("");
    app.no_dialog();
    paste();
    let send = app.get::<gtk::Button>("photo-send");
    until("Enter sends it", || send.has_focus().then_some(()));
    app.close();
    app.no_dialog();
    // Two at once open one after the other, however long the first is read.
    let raw = std::fs::read(&photo).unwrap();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let (one, two) = (raw.clone(), raw);
    let held = move || {
        wait.recv().ok();
        Ok(one)
    };
    app.look_over(held, 1, None, 0);
    app.look_over(move || Ok(two), 1, None, 0);
    app.pause(700);
    assert!(app.top_dialog().is_none() && app.chat.photos.borrow().len() == 1);
    go.send(()).unwrap();
    app.get::<gtk::Button>("photo-send");
    assert_eq!(app.chat.photos.borrow().len(), 1);
    // A result of the search in the same chat leaves them alone.
    app.open_chat(Some(1), false);
    assert_eq!(app.chat.photos.borrow().len(), 1);
    app.close();
    app.get::<gtk::Button>("photo-send");
    app.close();
    app.no_dialog();
    // One that is never read holds up nobody after the chat has been left, and opens nowhere.
    let (late, wait) = std::sync::mpsc::channel::<()>();
    let again = std::fs::read(&photo).unwrap();
    let stuck = move || {
        wait.recv().ok();
        Ok(again)
    };
    app.look_over(stuck, 1, None, 0);
    app.select(None);
    app.select(Some(1));
    paste();
    app.get::<gtk::Button>("photo-send");
    app.close();
    app.no_dialog();
    late.send(()).unwrap();
    app.pause(700);
    assert!(app.top_dialog().is_none());
    // Nor does one that the clipboard gives only when the chat has been left and opened anew.
    paste();
    app.select(None);
    app.select(Some(1));
    app.pause(1000);
    assert!(app.top_dialog().is_none() && app.chat.photos.borrow().is_empty());
    // Nothing opens over what the person is busy with: the panel with the emoji, a search.
    paste();
    app.chat.smiles.popup();
    app.pause(1000);
    assert!(app.top_dialog().is_none());
    app.chat.smiles.popdown();
    app.get::<gtk::Button>("photo-send");
    app.close();
    app.no_dialog();
    paste();
    app.action("win.find");
    app.pause(1000);
    assert!(app.find::<gtk::Button>("photo-send").is_none());
    app.close();
    let send = app.get::<gtk::Button>("photo-send");
    assert!(!send.has_focus());
    app.click("photo-send");
    let is_photo =
        |m: Message| matches!(m.body, Body::Media { kind: Kind::Photo { .. }, ready: true, .. });
    until("the picture has come", || is_photo(last()).then_some(()));
    clipboard.set_text("просто слова");
    paste();
    until("words", || (entry.text() == "просто слова").then_some(()));
    entry.set_text("");
    // What is not a file at all is told, and leaving the chat lets go of what waits.
    app.hold(vec![dir.to_owned()]);
    app.see("Это нельзя отправить как файл");
    // No question about one that would be refused after the answer too.
    let heavy = dir.join("тяжесть.bin");
    std::fs::File::create(&heavy).unwrap().set_len(300 << 20).unwrap();
    app.hold(vec![heavy]);
    app.click("send");
    app.see(tr("Too large"));
    assert!(app.top_dialog().is_none());
    app.click("cancel");
    app.gone("held");
    // Whoever has gone elsewhere on the page while the disk was asked stays there.
    let find = app.get::<gtk::Button>("find-here");
    clipboard.set(&files(&[&notes]));
    paste();
    app.pause(1);
    find.grab_focus();
    app.get::<gtk::Widget>("held");
    app.pause(300);
    assert!(find.has_focus());
    app.click("cancel");
    app.gone("held");
    // Meant for the last visit to the same chat.
    app.hold(vec![notes.clone()]);
    app.select(None);
    app.select(Some(1));
    app.pause(500);
    assert!(app.chat.held.borrow().is_empty());
    // Something was sent a moment ago: this press is the second one of a double.
    app.hold(vec![notes.clone()]);
    app.get::<gtk::Widget>("held");
    app.chat.sent.set(Some(Instant::now()));
    app.click("send");
    assert!(app.chat.asking.borrow().is_none() && !app.chat.held.borrow().is_empty());
    app.chat.sent.set(None);
    // A finger that was on the button before another one came has not seen that one.
    let button: gtk::Button = app.get("send");
    let later = dir.join("позже.txt");
    std::fs::write(&later, "ещё").unwrap();
    app.mouse(&button, (10.0, 10.0), "mousedown 1");
    app.hold(vec![later]);
    until("both", || (app.chat.held.borrow().len() == 2).then_some(()));
    app.mouse(&button, (10.0, 10.0), "mouseup 1");
    assert!(app.chat.asking.borrow().is_none() && app.chat.held.borrow().len() == 2);
    // A key that is held down sends them, but not the words that come to light after them.
    entry.set_text("недописанное");
    button.grab_focus();
    app.mouse(&app.window, (60.0, 300.0), "keydown Return sleep 1.5 keyup Return");
    assert!(app.chat.held.borrow().is_empty());
    assert_eq!(entry.text(), "недописанное");
    // Nor does a held space send two photos: the button of the second one stands where that of the first was.
    let raw = std::fs::read(&photo).unwrap();
    for file in [raw.clone(), raw] {
        app.look_over(move || Ok(file), 1, None, app.chat.edits.get());
    }
    let first = app.get::<gtk::Button>("photo-send");
    until("the key would press it", || first.has_focus().then_some(()));
    app.mouse(&app.window, (60.0, 300.0), "keydown space sleep 1.5 keyup space");
    let second = app.get::<gtk::Button>("photo-send");
    assert!(second != first && app.top_dialog().is_some());
    app.close();
    app.no_dialog();
    // Among words a space that is held goes on.
    app.chat.entry.grab_focus();
    app.mouse(&app.window, (60.0, 300.0), "keydown space sleep 1.5 keyup space");
    let typed = app.chat.entry.text();
    assert!(typed.len() > 3 && typed.trim().is_empty(), "{typed:?}");
    app.chat.entry.set_text("");
    // An input method takes a press, thinks, and gives the very same one back: that is not a repeated one.
    let (method, taken) = (gtk::EventControllerKey::new(), Cell::new(false));
    method.set_propagation_phase(gtk::PropagationPhase::Capture);
    method.connect_key_pressed(move |keys, _, _, _| {
        let Some(event) = keys.current_event().filter(|_| !taken.replace(true)) else {
            return glib::Propagation::Proceed;
        };
        #[expect(deprecated, reason = "this is how they do it")]
        glib::idle_add_local_once(move || event.display().unwrap().put_event(&event));
        glib::Propagation::Stop
    });
    entry.add_controller(method.clone());
    app.chat.sent.set(None);
    app.mouse(&entry, (20.0, 8.0), "click 1 sleep 0.2 key Return");
    until("the words have gone", || entry.text().is_empty().then_some(()));
    entry.remove_controller(&method);
    app.hold(vec![notes.clone()]);
    app.get::<gtk::Widget>("held");
    // Blocked meanwhile, they get nothing, and the person is told.
    app.send_held();
    client.block(1, true).unwrap();
    app.show_contacts();
    assert_eq!(app.notice().as_deref(), Some(tr("You have blocked this person")));
    assert!(app.chat.asking.borrow().is_none() && app.chat.held.borrow().is_empty());
    client.block(1, false).unwrap();
    app.show_contacts();
    // Told to go, and left while it was being looked at: that is told once.
    app.hold(vec![notes.clone()]);
    app.get::<gtk::Widget>("held");
    app.send_held();
    app.send_held();
    app.select(None);
    let words = tr("Not sent: you left the chat while the files were being checked");
    assert!(app.notice().as_deref() == Some(words) && app.chat.asking.borrow().is_none());
    app.select(Some(1));
    // In a chat that is being hidden nothing may be said before it is opened again.
    client.hide(1, "тихий омут").unwrap();
    client.reveal("тихий омут").unwrap();
    app.show_contacts();
    app.select(Some(1));
    app.hold(vec![notes.clone()]);
    app.get::<gtk::Widget>("held");
    app.send_held();
    app.veil();
    assert!(app.current.get().is_none() && app.notice().is_none());
    client.reveal("тихий омут").unwrap();
    app.show_contacts();
    app.select(Some(1));
    assert_eq!(app.notice().as_deref(), Some(words));
    // The same if it leaves the list before anything else, and another such chat keeps its own.
    app.cut_off.borrow_mut().insert(99);
    app.hold(vec![notes.clone()]);
    app.get::<gtk::Widget>("held");
    app.send_held();
    app.hush();
    client.conceal();
    app.show_contacts();
    assert!(app.current.get().is_none() && app.notice().is_none());
    client.reveal("тихий омут").unwrap();
    app.show_contacts();
    app.select(Some(1));
    assert_eq!(app.notice().as_deref(), Some(words));
    assert!(app.cut_off.borrow_mut().drain().eq([99]));
    client.unhide(1).unwrap();
    // Refused words count as well, and nothing that opens by itself takes the next press for its own.
    let edits = app.chat.edits.get();
    app.chat.wrote.set(None);
    app.chat.entry.set_text(&"я".repeat(40_000));
    app.click("send");
    assert!(app.chat.wrote.get().is_some() && !app.chat.entry.text().is_empty());
    // When words have gone, the microphone comes to the place of the button.
    app.toggle_recording();
    assert!(app.recorder.borrow().is_none());
    assert_eq!(app.chat.edits.get(), edits.wrapping_add(2));
    app.chat.entry.set_text("");
    // Words have just gone: this press is the second one of a double, and a file has come in between.
    app.hold(vec![notes.clone()]);
    app.get::<gtk::Widget>("held");
    app.chat.wrote.set(Some(Instant::now()));
    app.click("send");
    assert!(app.chat.asking.borrow().is_none() && !app.chat.held.borrow().is_empty());
    app.chat.wrote.set(None);
    app.select(None);
    app.select(Some(1));
    // Dropped together, the one that stays behind is named.
    app.hold(vec![dir.to_owned(), notes]);
    app.get::<gtk::Widget>("held");
    let name = dir.file_name().unwrap().to_string_lossy();
    assert_eq!(app.notice(), Some(format!("{name}: Это нельзя отправить как файл")));
    app.select(None);
    app.select(Some(1));
    assert!(app.chat.held.borrow().is_empty() && app.find::<gtk::Widget>("held").is_none());
    drop(client);
}

/// Everything sent in the chat, from the page of the contact.
fn gallery(app: &Rc<App>) {
    let client = app.client().unwrap();
    app.action("win.about");
    let count = |name: &str| {
        let button = app.get::<gtk::Button>(&format!("media-{name}"));
        until(name, || button.is_sensitive().then_some(()));
        app.shot("31-profile");
        button.emit_clicked();
        until("the page", || app.holds("gallery").then_some(()));
    };
    let all = client.gallery(1).unwrap();
    let first = |want: fn(&Kind) -> bool| {
        all.iter().find_map(|m| match m.body {
            Body::Media { kind, blob, .. } if want(&kind) => Some((m.seq, blob)),
            _ => None,
        })
    };
    // It may name people who are hidden before it is ready.
    let files = app.get::<gtk::Button>("media-files");
    until("the files are counted", || files.is_sensitive().then_some(()));
    // Counted anew when one more comes.
    let number = || {
        let mut all = Vec::new();
        walk(files.upcast_ref(), &mut |w| {
            all.extend(w.downcast_ref::<gtk::Label>().and_then(|l| l.text().parse::<u32>().ok()));
            false
        });
        all.pop()
    };
    let before = number().unwrap();
    let file = app.config.db.with_file_name("ещё один.txt");
    std::fs::write(&file, "1").unwrap();
    client.send_path(1, None, &file).unwrap();
    until("one more", || (number() == Some(before + 1)).then_some(()));
    files.emit_clicked();
    client.conceal();
    app.pause(600);
    assert!(!app.holds("gallery"));
    count("files");
    app.see("заметки.txt");
    app.shot("31-files");
    app.close();
    count("sounds");
    let (_, voice) = first(|kind| matches!(kind, Kind::Voice { .. })).unwrap();
    app.get::<gtk::Button>(&format!("play-{voice}"));
    app.shot("31-sounds");
    // The chat is drawn anew under it, and the sound is still shown here.
    let here = || {
        let button = app.voices.borrow()[&voice].button.clone();
        button.ancestor(adw::Dialog::static_type()).is_some()
    };
    app.show_messages();
    assert!(here());
    app.close();
    assert!(!app.voices.borrow().contains_key(&voice) || !here());
    app.change_settings(|s| s.blur = true);
    app.opened.take();
    count("photos");
    let (seq, blob) = first(|kind| matches!(kind, Kind::Photo { .. })).unwrap();
    let tile = format!("tile-{blob}");
    let paint = || {
        let tile = app.get::<gtk::Button>(&tile);
        let picture = walk(tile.upcast_ref(), &mut |w| w.is::<gtk::Picture>());
        picture.unwrap().downcast::<gtk::Picture>().unwrap().paintable()
    };
    until("a blurred photo", || paint().filter(|p| !p.is::<gdk::Texture>()));
    app.shot("31-photos");
    app.click(&tile);
    until("uncovered", || paint().filter(|p| p.is::<gdk::Texture>()));
    app.click(&tile);
    app.get::<gtk::Picture>("whole");
    app.click("view-close");
    app.gone("whole");
    // A letter that goes takes its picture along.
    app.action("win.about");
    count("photos");
    app.get::<gtk::Button>(&tile);
    client.remove_message(1, seq).unwrap();
    app.gone(&tile);
    app.close();
    app.close();
    app.change_settings(|s| s.blur = false);
}

/// The letter shows only the smile, and only under the mouse. The rest is in its menu; two clicks or a pull answer it.
fn letters_and_the_mouse(app: &Rc<App>, friend: &Client, at_b: u32) {
    let client = app.client().unwrap();
    friend.send_text(at_b, "Первое слово и ещё несколько").unwrap();
    app.see("Первое слово и ещё несколько");
    let seq = client.messages(1, 1).unwrap()[0].seq;
    app.jump(seq);
    app.pause(2500);
    let (letter, words) = (format!("letter-{seq}"), format!("text-{seq}"));
    let bubble = || app.get::<gtk::Widget>(&letter);
    let answered = || {
        let quoted = app.quoted.take();
        app.chat.show_quote("");
        quoted == Some(seq)
    };
    // A widget counts from inside its padding.
    let edge = (-6.0, -4.0);
    let react = app.get::<gtk::Button>(&format!("react-{seq}"));
    let seen = || react.state_flags().contains(gtk::StateFlags::PRELIGHT);
    app.mouse(&app.chat.entry, (5.0, 5.0), "");
    app.shot("33-letter");
    assert!(!seen() && !bubble().state_flags().contains(gtk::StateFlags::PRELIGHT));
    app.mouse(&bubble(), edge, "");
    assert!(bubble().state_flags().contains(gtk::StateFlags::PRELIGHT));
    app.shot("33-letter-hover");

    // Over the words themselves, where GTK would select one.
    app.mouse(&app.get::<gtk::Label>(&words), (20.0, 8.0), "click 1");
    assert!(!answered());
    app.pause(500);
    app.mouse(&app.get::<gtk::Label>(&words), (20.0, 8.0), "click --repeat 2 --delay 60 1");
    assert!(answered() && app.get::<gtk::Label>(&words).selection_bounds().is_none());
    // What has been typed already is not selected: the next key would replace it.
    app.chat.entry.set_text("начатое");
    app.pause(500);
    let label = app.get::<gtk::Label>(&words);
    app.mouse(&label, (20.0, 8.0), "click --repeat 2 --delay 60 1 sleep 0.1 key a");
    assert!(answered());
    until("typed on", || (app.chat.entry.text().chars().count() == 8).then_some(()));
    app.chat.entry.set_text("");
    assert!(app.chat.entry.has_focus() || app.chat.entry.focus_child().is_some());
    app.pause(500);

    // By the edge of the letter: a short way is nothing, a long one is a reply. The words are selected as before.
    let pull = |way: i32| {
        let part = way / 4;
        let step = format!("mousemove_relative --sync -- {part} 0 sleep 0.05 ");
        format!("mousedown 1 sleep 0.05 {}", step.repeat(4))
    };
    app.mouse(&bubble(), edge, &(pull(32) + "mouseup 1"));
    assert!(!answered());
    app.mouse(&bubble(), edge, &pull(80));
    assert!(bubble().has_css_class("pulled-right"));
    app.shot("33-letter-pulled");
    app.mouse(&bubble(), (edge.0 + 80.0, edge.1), "mouseup 1");
    assert!(answered() && !bubble().has_css_class("pulled-right"));
    // Again if the chat was drawn anew under the mouse.
    let (from, to) = until("the words are selected", || {
        app.mouse(&app.get::<gtk::Label>(&words), (4.0, 8.0), &(pull(80) + "mouseup 1"));
        app.get::<gtk::Label>(&words).selection_bounds()
    });
    assert!(!answered());
    let chosen = "Первое слово и ещё несколько".chars().skip(from as usize);
    let chosen = chosen.take((to - from) as usize).collect::<String>();

    let copied = || {
        let got = Rc::new(RefCell::new(None));
        let put = got.clone();
        app.window.clipboard().read_text_async(gio::Cancellable::NONE, move |text| {
            put.replace(text.ok().flatten());
        });
        until("the clipboard", || got.take()).to_string()
    };
    app.menu_by(|| app.get::<gtk::Label>(&words), (20.0, 8.0), "click 3");
    app.shot("33-letter-menu");
    app.pick_in_menu("copy");
    assert_eq!(copied(), chosen);
    app.get::<gtk::Label>(&words).select_region(0, 0);
    app.letter(seq, "copy");
    assert_eq!(copied(), "Первое слово и ещё несколько");
    // The list is drawn anew under an open menu, and the menu still knows its letter.
    app.menu_by(bubble, edge, "click 3");
    app.show_messages();
    // Even if newer ones have pushed it off the list.
    app.chat.letters.take();
    app.pick_in_menu("reply");
    assert!(answered());
    app.show_messages();
    assert!(app.chat.menu.activate_action("letter.save", None).is_err(), "nothing to save");
    // With the keyboard alone, and the list is drawn anew in between.
    bubble().grab_focus();
    app.show_messages();
    let focus = gtk::prelude::GtkWindowExt::focus(&app.window).unwrap();
    assert_eq!(crate::letter::letter_of(&focus).unwrap().widget_name(), letter);
    app.menu_by(|| app.chat.entry.clone(), (5.0, 5.0), "key Menu");
    app.pick_in_menu("erase");
    app.see("Сотрётся только на этом устройстве");
    // Deleted while its menu is open: nothing to answer any more.
    app.close();
    app.letter_menu(&bubble(), None, false);
    app.menu_is_open();
    client.remove_message(1, seq).unwrap();
    app.gone(&letter);
    app.pick_in_menu("reply");
    assert!(!answered());
}

/// A photo over the whole window: at its own size, closer and back, and gone together with its letter.
fn looks_closer(app: &Rc<App>, blob: u64, again: impl Fn()) {
    let photo = format!("photo-{blob}");
    // Whoever takes the mouse sees no frame of the keyboard.
    app.window.set_focus_visible(true);
    app.mouse(&app.get::<gtk::Button>(&photo), (40.0, 40.0), "click 1");
    let whole: gtk::Picture = app.get("whole");
    assert!(!app.window.gets_focus_visible());
    until("its own size", || (whole.paintable()?.intrinsic_width() == 900).then_some(()));
    app.get::<gtk::Button>("view-save");
    assert_eq!(whole.width(), app.window.width(), "not the whole window");
    app.shot("27-whole");
    let wide = whole.width();
    let at = (wide as f32 / 2.0, whole.height() as f32 / 2.0);
    app.mouse(&whole, at, "click --repeat 2 --delay 60 1");
    until("closer", || (whole.width() == (f64::from(wide) * 2.5) as i32).then_some(()));
    app.shot("27-closer");
    // GTK takes no double click for one that follows another at once and elsewhere.
    app.pause(500);
    app.mouse(&app.window, (450.0, 400.0), "click --repeat 2 --delay 60 1");
    until("as before", || (whole.width() == wide).then_some(()));
    // Beside the photo.
    app.pause(500);
    app.mouse(&whole, (4.0, at.1), "click 1");
    until("the photo out of memory", || whole.paintable().is_none().then_some(()));
    app.gone("whole");
    // The same with the keys and with the wheel.
    app.click(&photo);
    let whole: gtk::Picture = app.get("whole");
    app.mouse(&whole, at, "key plus");
    until("closer", || (whole.width() == (f64::from(wide) * 1.5) as i32).then_some(()));
    app.mouse(&whole, at, "key 0");
    until("as before", || (whole.width() == wide).then_some(()));
    app.mouse(&whole, at, "keydown ctrl click 4 keyup ctrl");
    until("closer", || (whole.width() == (f64::from(wide) * 1.25) as i32).then_some(()));
    // Its letter is drawn anew meanwhile, and the keyboard comes back to it and not to the left column.
    app.show_messages();
    app.mouse(&whole, at, "key Escape");
    app.gone("whole");
    let focus = gtk::prelude::GtkWindowExt::focus(&app.window).unwrap();
    assert!(crate::letter::letter_of(&focus).is_some(), "{focus:?}");
    // It is not left on the screen when its letter goes.
    again();
    let client = app.client().unwrap();
    let last = || client.messages(1, 1).unwrap().pop();
    let (seq, photo) = until("another photo", || match last()? {
        Message { seq, body: Body::Media { blob: new, ready: true, .. }, .. } if new != blob => {
            Some((seq, format!("open-{new}")))
        }
        _ => None,
    });
    app.click(&photo);
    app.click(&photo.replace("open", "photo"));
    app.get::<gtk::Picture>("whole");
    client.remove_message(1, seq).unwrap();
    app.gone("whole");
    app.get::<gtk::Button>("find");
}

/// The button of some photo that is seen in the open chat, uncovered if it was blurred.
fn client_photo(app: &App) -> String {
    let find = |start: &str| {
        let found = walk(app.window.upcast_ref(), &mut |w| {
            w.widget_name().starts_with(start) && w.is_mapped()
        });
        found.map(|w| w.widget_name().to_string())
    };
    until("a photo", || {
        if let Some(name) = find("open-") {
            app.click(&name);
        }
        find("photo-")
    })
}

/// A press beside a dialog closes it, unless something would be lost.
fn missed_dialogs(app: &Rc<App>) {
    let miss = || app.mouse(&app.window, (6.0, 6.0), "click 1");
    let open = |name: &str| {
        let dialog = until(name, || {
            app.window.visible_dialog().filter(|d| d.is_mapped() && d.widget_name() == name)
        });
        // It has stopped moving.
        until("the dialog stands", || {
            let place = || dialog.child()?.compute_bounds(&dialog);
            let before = place()?;
            app.pause(200);
            (place() == Some(before)).then_some(())
        });
    };
    app.action("win.settings");
    open("settings");
    app.shot("28-dimmed");
    // Inside it nothing is missed, and the lock knows that somebody is there.
    let before = app.touched.get() - 1;
    app.touched.set(before);
    app.mouse(&app.window, (450.0, 300.0), "click 1");
    assert_ne!(app.touched.get(), before);
    assert!(app.window.visible_dialog().is_some());
    miss();
    app.no_dialog();
    app.action("win.rename");
    open("rename");
    miss();
    app.no_dialog();
    app.action("win.rename");
    open("rename");
    app.fill("rename-name", "Начатое имя");
    miss();
    app.pause(500);
    assert!(app.window.visible_dialog().is_some(), "what was typed is lost");
    app.close();
    // What has been saved is not lost either.
    app.action("win.profile");
    open("profile");
    app.fill("profile-about", "Мосты");
    app.get::<adw::EntryRow>("profile-about").emit_by_name::<()>("apply", &[]);
    miss();
    app.no_dialog();
    // The wheel over a log that has come to its end moves the page under it.
    app.action("win.connection");
    open("settings");
    let log: gtk::TextView = app.get("journal");
    log.buffer().set_text(&"строка\n".repeat(60));
    let up = |from: &gtk::Widget| {
        let view = from.ancestor(gtk::ScrolledWindow::static_type());
        view.and_downcast::<gtk::ScrolledWindow>().unwrap()
    };
    let inner = up(log.upcast_ref());
    let outer = up(&inner.parent().unwrap()).vadjustment();
    let place = inner.compute_bounds(&app.window).unwrap();
    let most = outer.upper() - outer.page_size();
    outer.set_value(most.min(outer.value() + f64::from(place.y()) - 150.0));
    app.pause(200);
    let before = outer.value();
    app.mouse(&inner, (60.0, 30.0), "click --repeat 45 --delay 40 4");
    app.pause(500);
    assert!(outer.value() < before, "the page stands: {before} of {most}");
    app.close();
    app.deed(1, "delete");
    until("a question", || app.window.visible_dialog());
    app.pause(400);
    miss();
    app.no_dialog();
    app.get::<gtk::ListBoxRow>("contact-1");
}

/// The list of chats: what a row says, its menu, and the two widths of it.
fn left_column(app: &Rc<App>, friend: &Client, at_b: u32) {
    let client = app.client().unwrap();
    let row = || app.get::<gtk::ListBoxRow>("contact-1");
    let says = |text: &str| {
        until(text, || {
            walk(row().upcast_ref(), &mut |w| {
                w.downcast_ref::<gtk::Label>().is_some_and(|l| l.label() == text && w.is_mapped())
            })
        })
    };
    app.select(None);
    friend.send_text(at_b, "Первая строка <b>\nвторая").unwrap();
    friend
        .send_text(at_b, "Последняя строка, которая ни за что не поместится в узкий столбец")
        .unwrap();
    says("2");
    let gist = says("Последняя строка, которая ни за что не поместится в узкий столбец");
    let gist: gtk::Label = gist.downcast().unwrap();
    until("cut to one line", || gist.layout().is_ellipsized().then_some(()));
    drop(gist);
    until("online", || row_has(&row(), "online").then_some(()));
    app.shot("26-list");
    // The keyboard stays with the chat when its row is drawn anew.
    row().grab_focus();
    friend.send_text(at_b, "Ещё одна").unwrap();
    says("Ещё одна");
    assert!(row().has_focus());
    // Nor does a long list jump to its beginning.
    let guests: Vec<_> = (0..14).map(|i| client.invite(&format!("Гость {i}")).unwrap().0).collect();
    let last = *guests.first().unwrap();
    let guest: gtk::ListBoxRow = app.get(&format!("contact-{last}"));
    let view = guest.ancestor(gtk::ScrolledWindow::static_type());
    let height = view.and_downcast::<gtk::ScrolledWindow>().unwrap().vadjustment();
    until("a long list", || (height.upper() > height.page_size() + 60.0).then_some(()));
    guest.grab_focus();
    drop(guest);
    height.set_value(50.0);
    client.rename(last, "Другой гость").unwrap();
    app.see("Другой гость");
    app.pause(200);
    assert_eq!(height.value(), 50.0);
    assert!(app.get::<gtk::ListBoxRow>(&format!("contact-{last}")).has_focus());
    // A step of the wheel is a way and not a jump, and a second one adds to it.
    let steps = Rc::new(RefCell::new(Vec::new()));
    let seen = steps.clone();
    let watch = height.connect_value_changed(move |height| seen.borrow_mut().push(height.value()));
    height.set_value(0.0);
    app.mouse(&app.contacts.page, (40.0, 200.0), "click 5");
    let step = height.page_size().powf(2.0 / 3.0).min(height.upper() - height.page_size());
    until("the wheel", || ((height.value() - step).abs() < 1.0).then_some(()));
    let steps = steps.take();
    assert!(steps.len() > 4 && steps.is_sorted(), "{steps:?}");
    height.disconnect(watch);
    guests.iter().for_each(|id| client.remove_contact(*id).unwrap());
    app.gone(&format!("contact-{last}"));
    row().grab_focus();
    let status = client.status();
    for (net, name) in [(State::Starting(40), "26-connecting"), (State::Ready, "26-connected")] {
        app.contacts.link.show(&Status { net, ..status });
        app.pause(1000);
        app.shot(name);
    }
    // The mouse opens the menu and not the chat.
    app.mouse(&row(), (30.0, 20.0), "click 3");
    until("the menu of the chat", || app.contacts.menu.is_mapped().then_some(()));
    assert!(app.current.get().is_none());
    app.shot("26-list-menu");
    app.contacts.menu.popdown();

    app.mouse(&app.window, (700.0, 500.0), "");
    // Only the photos: the names are said another way.
    let width = || app.contacts.page.width();
    let wide = width();
    app.click("fold");
    until("narrow", || (width() < 100 && row().tooltip_text().is_some()).then_some(()));
    app.gone("find");
    // One line through the middle of everything, and nothing is cut off at the edge.
    app.contacts.link.show(&Status { net: State::Starting(40), ..status });
    app.pause(600);
    let page = &app.contacts.page;
    let face = row().child().and_then(|line| line.first_child()).unwrap();
    let all =
        ["fold-small", "find-small", "settings-small", "connection"].map(|name| app.get(name));
    for widget in all.iter().chain([&face, app.contacts.new.upcast_ref::<gtk::Widget>()]) {
        let place = widget.compute_bounds(page).unwrap();
        let (left, right) = (place.x(), place.x() + place.width());
        let (name, wide) = (widget.widget_name(), page.width() as f32);
        assert!(left >= 8.0 && right <= wide - 8.0, "{name}: {left}..{right} of {wide}");
        assert!((left + right - wide).abs() <= 2.0, "{name}: {left}..{right} of {wide}");
    }
    app.shot("26-narrow-connecting");
    app.contacts.link.show(&Status { net: State::Ready, ..status });
    assert_eq!(row().tooltip_text().as_deref(), Some("Борис"));
    assert!(row_has(&row(), "small"));
    app.shot("26-list-narrow");
    assert!(settings::Settings::load(&app.config.settings).narrow);
    app.click("fold-small");
    until("wide again", || (width() == wide).then_some(()));
    app.get::<gtk::Button>("find");

    // Two letters whose common neighbour goes stand in the order the core gives them.
    app.select(Some(1));
    client.send_text(1, "между ними").unwrap();
    let between = client.messages(1, 1).unwrap()[0].seq;
    friend.send_text(at_b, "после").unwrap();
    says("после");
    client.remove_message(1, between).unwrap();
    app.gone(&format!("letter-{between}"));
    let shown = || app.letters().iter().map(WidgetExt::widget_name).collect::<Vec<_>>();
    let wanted = client.messages(1, app.chat.shown.get()).unwrap();
    let wanted: Vec<_> = wanted.iter().map(|m| format!("letter-{}", m.seq)).collect();
    assert_eq!(shown(), wanted);
}

/// Whether something in it has this class and is on the screen.
fn row_has(row: &gtk::ListBoxRow, class: &str) -> bool {
    walk(row.upcast_ref(), &mut |w| w.has_css_class(class) && w.is_mapped()).is_some()
}

/// A photo is turned, cut and drawn on before it goes, and an untouched one goes as it is.
fn photo_editor(app: &Rc<App>, friend: &Client, at_b: u32, path: &gio::File) {
    let theirs = || match friend.messages(at_b, 1).unwrap().pop().unwrap().body {
        Body::Media { kind: Kind::Photo { width, height }, blob, ready: true, .. } => {
            Some((width, height, blob))
        }
        _ => None,
    };
    // Opened too late: the chat is not on the screen any more.
    app.send_photo(path, 1, None);
    app.select(None);
    app.pause(600);
    app.no_dialog();
    app.select(Some(1));
    app.send_photo(path, 1, None);
    let area: gtk::DrawingArea = app.get("sketch");
    app.pause(400);
    app.shot("34-photo");
    let board = (f64::from(area.width()), f64::from(area.height()));
    let at = |x: f64, y: f64| ((board.0 * x) as f32, (board.1 * y) as f32);
    let window = app.window.visible_dialog().unwrap();
    assert!(window.can_close());
    app.get::<gtk::ToggleButton>("sketch-draw").set_active(true);
    app.pause(500);
    app.get::<gtk::Scale>("hue").set_value(0.33);
    let pull = "mousedown 1 sleep 0.05 mousemove_relative --sync -- 60 30 sleep 0.05 mousemove_relative --sync -- 60 -30 sleep 0.05 mouseup 1";
    app.mouse(&area, at(0.4, 0.4), pull);
    app.get::<gtk::Button>("sketch-undo");
    app.shot("34-photo-draw");
    app.mouse(&area, at(0.4, 0.6), &format!("{pull} key ctrl+z"));
    app.get::<gtk::Button>("sketch-undo");
    assert!(!window.can_close(), "what was drawn is not lost by a slip of the hand");
    app.get::<gtk::ToggleButton>("sketch-crop").set_active(true);
    assert!(!app.get::<gtk::ToggleButton>("sketch-draw").is_active());
    app.pause(500);
    // With the keys: the lower right corner comes a fifth of the way back.
    area.grab_focus();
    let go = "key --repeat 10 --delay 30 shift+Left key --repeat 5 --delay 30 Right";
    app.mouse(&area, at(0.5, 0.5), go);
    app.pause(300);
    app.shot("34-photo-crop");
    app.click("sketch-turn");
    app.pause(600);
    app.shot("34-photo-turned");
    window.close();
    app.see("Изменения фото пропадут.");
    app.close();
    app.click("photo-send");
    app.gone("photo-send");
    let (width, height, blob) = until("the changed photo", theirs);
    // 900 by 600, less a fifth of its width, on its side.
    assert_eq!(height, 720, "{width}");
    assert_eq!(width, 600);
    let photo = image::load_from_memory(&friend.media(blob).unwrap().unwrap()).unwrap().to_rgb8();
    let green = photo.pixels().filter(|p| p.0[1] > 200 && p.0[0] < 90 && p.0[2] < 90).count();
    assert!(green > 200, "the line is on it: {green}");
}

/// Our own voice: it can be heard and cut before it goes, and a letter with a voice is heard from any place.
fn own_voice(app: &Rc<App>, friend: &Client, at_b: u32) {
    app.click("record");
    app.pause(1500);
    app.shot("35-recording");
    app.click("record");
    app.get::<gtk::Button>("listen");
    app.shot("35-recorded");
    let wave = &app.chat.wave;
    let width = f64::from(wave.area.width());
    // The end comes to the middle, the beginning stays.
    let half = format!(
        "mousedown 1 sleep 0.05 mousemove_relative --sync -- -{0} 0 sleep 0.05 mousemove_relative --sync -- -{0} 0 sleep 0.05 mouseup 1",
        (width / 4.0) as i32
    );
    app.mouse(&wave.area, (width as f32 - 3.0, 16.0), &half);
    let (from, till) = wave.part();
    assert!(from == 0.0 && (0.4..0.6).contains(&till), "{from} {till}");
    app.shot("35-cut");
    // The same chat pressed again: nothing is lost.
    app.select(Some(1));
    assert_eq!(app.chat.wave.part(), (from, till));
    app.click("listen");
    until("it sounds", || app.player.borrow().is_some().then_some(()));
    until("to the end of the part", || app.player.borrow().is_none().then_some(()));
    let whole = app.recorder.borrow().as_ref().unwrap().ms();
    app.get::<gtk::Button>("send").grab_focus();
    app.click("send");
    app.gone("recorded");
    let focus = gtk::prelude::GtkWindowExt::focus(&app.window).unwrap();
    assert!(focus.is_ancestor(&app.chat.entry), "the next letter is typed at once");
    let ms = until("the voice", || match friend.messages(at_b, 1).unwrap().pop()?.body {
        Body::Media { kind: Kind::Voice { ms }, ready: true, .. } => Some(ms),
        _ => None,
    });
    assert!(ms < whole * 2 / 3 && ms > whole / 3, "{ms} of {whole}");
    // With the ring of what is on its way it is no wider than without.
    let mut sent = app.client().unwrap().messages(1, 1).unwrap().remove(0);
    let wide = |m: &Message| app.bubble(m, "").measure(gtk::Orientation::Horizontal, -1).0;
    sent.progress = None;
    let alone = wide(&sent);
    sent.progress = Some((1, 3));
    assert!(wide(&sent) <= alone, "{} {alone}", wide(&sent));

    // Long: the speaker here is many times faster than a real one.
    let rising = (0..16_000 * 240).map(|i| (i / 4 % 2 * i / 200) as i16);
    let (voice, kind) = encode_voice(&rising.collect::<Vec<_>>()).unwrap();
    friend.send_media(at_b, voice, kind).unwrap();
    app.see("4:00");
    let Body::Media { blob, .. } = app.client().unwrap().messages(1, 1).unwrap()[0].body else {
        panic!("not a voice")
    };
    until("its picture", || app.waves.borrow().get(&blob)?.is_some().then_some(()));
    let wave: gtk::DrawingArea = app.get(&format!("wave-{blob}"));
    app.pause(600);
    app.shot("35-wave");
    let at = || app.voices.borrow()[&blob].wave.at();
    app.mouse(&wave, (wave.width() as f32 * 0.3, 16.0), "click 1");
    until("it plays from there", || (app.player.borrow().is_some() && at() > 0.28).then_some(()));
    app.click(&format!("play-{blob}"));
    let left = at();
    assert!(app.player.borrow().is_none() && left > 0.28, "it waits where it was left");
    app.click(&format!("play-{blob}"));
    until("it goes on from there", || (at() > left).then_some(()));
    until("to the end", || app.player.borrow().is_none().then_some(()));
    assert_eq!(at(), 0.0);
}

#[test]
#[ignore = "started by desk_on_x11_in_russian"]
fn desk() {
    let lab = Lab::new();
    crate::take_emoji();
    gtk::init().unwrap();
    adw::init().unwrap();
    let (_bus, shown) = desktop();
    let program = application(Config { single: true, ..lab.config("none.db") });
    program.register(gio::Cancellable::NONE).unwrap();
    let app = App::open(&program, lab.config("a.db"));
    app.begin();
    let client = app.client().unwrap();
    let words = client.words("верный пароль").unwrap();

    // An invitation taken from our screen verifies both.
    app.action("win.invite");
    app.fill("invite-name", "Борис");
    app.click("invite-create");
    let link = app.get::<gtk::Label>("invite-link").label().to_string();
    let picture = app.get::<gtk::Picture>("invite-qr").paintable().unwrap();
    let picture = picture.downcast::<gdk::Texture>().unwrap().save_to_png_bytes();
    let live = qr::from_picture(&picture).unwrap().remove(0);
    assert!(live.starts_with(&link) && live.len() > link.len());
    app.close();
    let friend = lab.person("b.db");
    let running = lab.run(&friend);
    let at_b = friend.meet(&live, "Анна").unwrap();
    app.see(tr("No messages yet"));
    assert!(friend.contacts().unwrap()[0].verified);
    app.get::<gtk::ListBoxRow>("contact-1").emit_activate();
    assert_eq!(app.chat.title.subtitle(), "", "all is well, and nothing speaks of it");
    app.action("win.about");
    app.see("Код сверен");
    app.shot("20-person");
    app.enter("person-code");

    // The security code from the other screen: the right one matches, a foreign one removes the mark.
    app.shot("21-code");
    let mark: adw::SwitchRow = app.get("code-verified");
    assert!(
        app.find::<gtk::Picture>("code-qr").is_none_or(|p| !p.is_mapped()),
        "nothing left to verify"
    );
    mark.set_active(false);
    let theirs = friend.safety_mark(at_b).unwrap().unwrap();
    let picture = app.get::<gtk::Picture>("code-qr").paintable().unwrap();
    let picture = picture.downcast::<gdk::Texture>().unwrap().save_to_png_bytes();
    assert_eq!(qr::from_picture(&picture).unwrap(), [theirs.as_str()]);
    let last = if theirs.ends_with('0') { "1" } else { "0" };
    assert!(app.compare(1, &format!("{}{last}", &theirs[..theirs.len() - 1]), &mark));
    app.see("Код НЕ совпал");
    assert!(!client.contacts().unwrap()[0].verified);
    assert!(app.compare(1, &theirs, &mark));
    app.see("Код совпал: контакт проверен");
    assert!(client.contacts().unwrap()[0].verified && mark.is_active());
    app.close();
    app.close();

    // A reply with a quote both ways; a tap on the quote leads to the message, even the oldest one.
    friend.send_text(at_b, "Где <b>встретимся</b>?").unwrap();
    app.see("Где <b>встретимся</b>?");
    let asked = client.messages(1, 1).unwrap()[0].seq;
    app.letter(asked, "reply");
    app.get::<gtk::Box>("quote");
    app.click("unquote");
    app.gone("quote");
    app.letter(asked, "reply");
    let offered = |name: &str| app.find::<gtk::Widget>(name).is_some();
    let offers = || ["attach", "record", "send"].map(offered);
    assert_eq!(offers(), [true, true, false]);
    app.fill("entry", "  ");
    pump();
    assert_eq!(offers(), [true, true, false], "there is nothing to send yet");
    app.fill("entry", "У моста");
    pump();
    assert_eq!(offers(), [false, false, true]);
    app.shot("22-reply");
    app.click("send");
    app.gone("quote");
    assert_eq!(offers(), [true, true, false]);
    let answer =
        until("the friend has the answer", || friend.messages(at_b, 9).unwrap().pop()?.quote);
    assert!(answer.outgoing && answer.body == Body::Text("Где <b>встретимся</b>?".into()));
    let ours = client.messages(1, 1).unwrap()[0].seq;
    for i in 0..40 {
        friend.send_text(at_b, format!("письмо {i}")).unwrap();
    }
    app.see("письмо 39");
    app.chat.shown.set(5);
    app.show_messages();
    app.pause(200);
    // A few more if the last letters to be written were not the last to come.
    assert!((5..=10).contains(&app.letters().len()));
    app.jump(ours);
    app.see("Борис: Где <b>встретимся</b>?");
    let aimed = until("the letter is in sight", || {
        app.letters().into_iter().find(|w| w.has_css_class("aimed"))
    });
    assert_eq!(aimed.widget_name(), format!("letter-{ours}"));
    until("scrolled", || {
        let view = app.chat.scroll.upcast_ref::<gtk::Widget>();
        let at = aimed.compute_bounds(view)?;
        (at.y() >= -1.0 && at.y() + at.height() <= view.height() as f32 + 1.0).then_some(())
    });
    app.shot("23-quote");
    // On a long way without a stop, too, it is noticed what passes by.
    let (place, looks) = (app.chat.scroll.vadjustment(), Cell::new(0));
    for step in 0..40 {
        place.set_value(place.value() + if step % 2 == 0 { 3.0 } else { -3.0 });
        app.pause(20);
        if app.window.is_active() && app.chat.seen.replace(0) > 0 {
            looks.set(looks.get() + 1);
        }
    }
    assert!(!app.window.is_active() || looks.get() > 0);
    letters_and_the_mouse(&app, &friend, at_b);
    left_column(&app, &friend, at_b);
    missed_dialogs(&app);
    app.jump(ours);
    // A new name of theirs stands in the quote at once.
    client.rename(1, "Боря").unwrap();
    app.see("Боря: Где <b>встретимся</b>?");
    client.rename(1, "Борис").unwrap();
    app.see("Борис: Где <b>встретимся</b>?");
    // Whoever leaves the chat while it goes to an old letter finds the newest ones on their return.
    let ways =
        [(0, true), (30, true), (60, true), (120, true), (400, true), (0, false), (30, false)];
    for (pause, away) in ways {
        app.click(&format!("quoted-{ours}"));
        app.pause(pause);
        // In the list of chats the open one can be chosen too.
        if away {
            app.select(None);
        }
        app.select(Some(1));
        app.pause(400);
        let end = place.value() + place.page_size() >= place.upper() - 1.0;
        assert!(
            end && app.chat.follow.get(),
            "left after {pause} ms: {} of {}",
            place.value(),
            place.upper()
        );
    }
    // Whoever looks for a letter that is on the screen already stays at the end.
    app.jump(client.messages(1, 1).unwrap()[0].seq);
    app.pause(1500);
    assert!(app.chat.follow.get());
    // Nor does a letter that comes meanwhile leave them behind.
    app.jump(client.messages(1, 2).unwrap()[0].seq);
    for more in (1..20).map(|n| 12 + n * 5) {
        app.chat.list.set_margin_bottom(more);
        app.pause(20);
    }
    app.pause(1500);
    let end = place.value() + place.page_size() >= place.upper() - 1.0;
    assert!(end && app.chat.follow.get(), "left behind");
    app.chat.list.set_margin_bottom(12);
    // Whoever turns the list back before it has gone there is not called to the end: the letter is still on the screen.
    app.pause(200);
    for letter in [3, 1] {
        app.jump(client.messages(1, letter).unwrap()[0].seq);
        place.set_value(place.value() - 80.0);
        app.pause(1500);
        let left = place.upper() - place.page_size() - place.value();
        assert!(left > 60.0 && !app.chat.follow.get(), "turned back: {left} from the end");
        place.set_value(place.upper());
        app.pause(100);
    }
    // The list grows at its end while it goes to an old one: that does not call it back.
    app.jump(ours);
    app.pause(1500);
    place.set_value(place.upper());
    app.pause(100);
    app.jump(ours);
    for more in (13..32).chain([12]) {
        app.chat.list.set_margin_bottom(more);
        app.pause(20);
    }
    app.pause(1500);
    let left = place.upper() - place.page_size() - place.value();
    assert!(left > 100.0 && !app.chat.follow.get(), "called back: {left} from the end");
    app.click(&format!("quoted-{ours}"));
    emphasis_and_links(&app, &friend, at_b);

    // The search: in a chat and in all at once, a result opens the message.
    app.action("win.find-here");
    app.fill("find-words", "МОСТА");
    app.found(1);
    app.fill("find-words", "нет такого");
    app.see("Ничего не нашлось");
    app.found(0);
    app.close();
    app.gone("find-words");
    app.select(None);
    app.click("find");
    app.fill("find-words", "письмо 1");
    app.found(11);
    app.fill("find-words", "борис");
    app.found(1);
    // What was found says what was typed: it goes together with the word, though nothing was hidden.
    app.veil();
    assert!(app.get::<gtk::ListBox>("found").row_at_index(0).is_none());
    app.fill("find-words", "письмо 17");
    app.found(1);
    app.see("письмо 17");
    let row = app.get::<gtk::ListBox>("found").row_at_index(0).unwrap();
    let face = walk(row.upcast_ref(), &mut |w| w.is::<adw::Avatar>()).and_downcast::<adw::Avatar>();
    assert_eq!(face.unwrap().text().as_deref(), Some("Борис"));
    app.shot("24-search");
    let row = app.get::<gtk::ListBox>("found").row_at_index(0).unwrap();
    row.emit_activate();
    until("the found one is opened", || {
        app.letters().into_iter().find(|w| w.has_css_class("aimed"))
    });
    assert_eq!(app.current.get(), Some(1));

    // Notifications: without a name and text by default, then as the person decides.
    if !app.window.is_active() {
        app.change_settings(|s| s.notify = 1);
        for (kind, want) in [
            (1, ("Pwnger", "Новое сообщение")),
            (2, ("Борис", "Новое сообщение")),
            (3, ("Борис", "вид 3 ‹b>")),
        ] {
            shown.borrow_mut().clear();
            app.change_settings(|s| s.notify = kind);
            friend.send_text(at_b, format!("вид {kind} <b>")).unwrap();
            let (title, body) = until("notification", || shown.borrow().last().cloned());
            assert_eq!((title.as_str(), body.as_str()), want);
        }
        shown.borrow_mut().clear();
        app.change_settings(|s| s.notify = 0);
        friend.send_text(at_b, "тихо").unwrap();
        app.see("тихо");
        app.pause(200);
        assert!(shown.borrow().is_empty());
        app.change_settings(|s| s.notify = 3);
    }

    // Pin and hide: until the password is typed into the search the chat is nowhere, yet messages come.
    let group = client.create_group("Поход", "Аня").unwrap();
    app.deed(1, "pin");
    until("pinned", || client.contacts().unwrap()[0].pinned.then_some(()));
    app.deed(1, "hide");
    app.fill("hide-password", "мало");
    app.click("hide-ok");
    app.see("Наименьшая длина пароля");
    app.fill("hide-password", "тихий омут");
    app.shot("25-hide");
    app.fill("entry", "недописанное");
    // Files that are still being looked at do not set off while it hides, and that is told when it is opened again: also if the
    // window is locked meanwhile, so it is written down at once. Until then nothing is sent from under the page.
    app.chat.asking.replace(Some(Rc::default()));
    // Before the main loop turns: it may be hidden right after that.
    app.get::<gtk::Button>("hide-ok").emit_clicked();
    assert!(app.chat.asking.borrow().is_none() && app.cut_off.borrow().contains(&1));
    assert!(!app.top_dialog().unwrap().can_close());
    app.gone("contact-1");
    app.see("Чат скрыт");
    assert!(app.cut_off.borrow_mut().drain().eq([1]));
    app.see("Выберите контакт");
    shown.borrow_mut().clear();
    friend.send_text(at_b, "тайное письмо").unwrap();
    until("arrived", || {
        friend.messages(at_b, 1).unwrap()[0].status.eq(&MessageStatus::Delivered).then_some(())
    });
    app.pause(200);
    assert!(shown.borrow().is_empty(), "the notification gave away a hidden chat");
    let reveal = || {
        app.click("find");
        app.fill("find-words", "тайное");
        app.see("Ничего не нашлось");
        app.fill("find-words", "тихий омут");
        app.gone("find-words");
        app.get::<gtk::ListBoxRow>("contact-1").emit_activate();
        app.see("тайное письмо");
    };
    reveal();
    let draft = client.draft(1).unwrap().text;
    assert_eq!(draft, "недописанное");
    app.fill("entry", "");
    app.shot("26-revealed");
    app.click("find");
    app.choosing.set(Some(crate::guard::uptime()));
    app.veil();
    assert!(app.current.get().is_some(), "choosing a file does not hide the hidden");
    app.choosing.set(None);
    app.close();
    app.click("record");
    until("it records", || app.recorder.borrow().is_some().then_some(()));
    // A file dialog left open for longer than a minute: nobody is here, and still nothing opens under it.
    app.choosing.set(Some(crate::guard::uptime() - 61));
    assert!(!app.bare());
    app.veil();
    assert!(app.choosing.get().is_none());
    assert!(app.recorder.borrow().is_none() && app.said.borrow().is_none(), "it tells of a chat");
    app.gone("contact-1");
    assert!(app.current.get().is_none());
    app.no_dialog();
    // Typed, and the window went aside before the search began.
    app.click("find");
    app.fill("find-words", "тихий омут");
    app.veil();
    assert_eq!(app.get::<gtk::SearchEntry>("find-words").text(), "");
    app.pause(1500);
    assert!(app.find::<gtk::ListBoxRow>("contact-1").is_none());
    app.close();
    app.gone("find-words");
    reveal();
    app.deed(1, "hide");
    until("no longer hidden", || (!client.contacts().unwrap()[0].hidden).then_some(()));
    app.veil();
    app.get::<gtk::ListBoxRow>("contact-1");
    app.select(Some(group));
    app.deed(group, "hide");
    app.fill("hide-password", "забытый пароль");
    app.click("hide-ok");
    app.gone(&format!("contact-{group}"));
    app.action("win.settings");
    app.window
        .visible_dialog()
        .and_downcast::<adw::PreferencesDialog>()
        .unwrap()
        .set_visible_page_name("security");
    app.shot("26-security");
    app.enter("win.drop-hidden");
    app.agree();
    app.see("Скрытые чаты удалены");
    app.close();
    assert!(!client.reveal("забытый пароль").unwrap());

    // Attachments: the progress of the download, the blur until a tap, saving as an ordinary file.
    app.select(Some(1));
    app.change_settings(|s| s.blur = true);
    let picture = image::RgbImage::from_fn(900, 600, |x, y| {
        image::Rgb([(x * 7) as u8, (y * 5) as u8, (x * y) as u8])
    });
    let mut raw = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut raw, image::ImageFormat::Png).unwrap();
    let (photo, kind) = msgr_core::media::prepare_photo(raw.get_ref()).unwrap();
    friend.send_media(at_b, photo.clone(), kind).unwrap();
    let blob = until("photo", || match client.messages(1, 1).unwrap().pop()?.body {
        Body::Media { blob, ready: true, .. } => Some(blob),
        _ => None,
    });
    app.get::<gtk::Button>(&format!("open-{blob}"));
    app.shot("27-blurred");
    app.click(&format!("open-{blob}"));
    app.gone(&format!("open-{blob}"));
    looks_closer(&app, blob, || friend.send_media(at_b, photo.clone(), kind).unwrap());
    let saved = lab.dir.join("saved");
    app.save_file(&gio::File::for_path(&saved), blob, kind);
    app.see("Сохранено. Этот файл уже не зашифрован");
    assert_eq!(std::fs::read(&saved).unwrap(), photo);
    app.save_file(&gio::File::for_path(lab.dir.join("нет/такой")), blob, kind);
    app.see(tr::error(ClientError::NotFound));
    let (voice, kind) = encode_voice(&vec![5000; 16_000]).unwrap();
    friend.send_media(at_b, voice, kind).unwrap();
    let blob = until("voice", || match client.messages(1, 1).unwrap().pop()?.body {
        Body::Media { blob, ready: true, kind: Kind::Voice { .. }, .. } => Some(blob),
        _ => None,
    });
    app.save_file(&gio::File::for_path(&saved), blob, kind);
    until("sound in the file", || {
        let file = std::fs::read(&saved).ok()?;
        (file.starts_with(b"RIFF") && file.len() > 32_000).then_some(())
    });
    let coming = Message { progress: Some((1, 4)), ..client.messages(1, 1).unwrap().remove(0) };
    let mut coming = Message { status: MessageStatus::Received, ..coming };
    let Body::Media { ready, .. } = &mut coming.body else { panic!("not an attachment") };
    *ready = false;
    app.chat.list.append(&app.bubble(&coming, ""));
    assert_eq!(app.get::<gtk::Label>(&format!("percent-{}", coming.seq)).label(), "25 %");
    let photo = client
        .messages(1, 9)
        .unwrap()
        .into_iter()
        .find(|m| matches!(m.body, Body::Media { kind: Kind::Photo { .. }, .. }));
    let sent = Message { outgoing: true, seq: u64::MAX, progress: Some((2, 3)), ..photo.unwrap() };
    app.chat.list.append(&app.bubble(&sent, ""));
    app.get::<gtk::Button>(&format!("stop-{}", sent.seq));
    app.shot("27-ring");
    app.show_messages();

    // Any file as it is; a one-time letter is shown once; a place opens on a site; a letter is deleted.
    let last = |c: &Client, id: u32| c.messages(id, 1).unwrap().pop().unwrap();
    let report = lab.dir.join("отчёт.pdf");
    std::fs::write(&report, [7; 300_000]).unwrap();
    app.hold(vec![report.clone()]);
    app.see("отчёт.pdf");
    app.click("send");
    until("the friend has the file", || match last(&friend, at_b).body {
        Body::Media { kind: Kind::File, blob, name, ready: true, .. } if name == "отчёт.pdf" => {
            (friend.media(blob).unwrap()? == [7; 300_000]).then_some(())
        }
        _ => None,
    });
    app.see("отчёт.pdf, 0.3 МБ");
    let big = lab.dir.join("big.bin");
    std::fs::File::create(&big).unwrap().set_len(1 << 20).unwrap();
    app.hold(vec![big.clone()]);
    app.see("big.bin");
    // It grows while it waits.
    std::fs::File::create(&big).unwrap().set_len(70 << 20).unwrap();
    app.pause(500);
    app.click("send");
    app.see("а в этом чате советуем до 66.0 МБ");
    app.shot("30-heavy");
    // Only what was there at the press goes, and what has come under the question waits on.
    app.hold(vec![report.clone()]);
    app.see("Файлов: 2");
    app.close();
    let asked: Vec<_> = app.chat.held.borrow().iter().map(|held| held.path.clone()).collect();
    let asked: Vec<_> = asked.into_iter().filter(|path| **path == *report).collect();
    // Thrown away and put there anew, it waits for another press.
    app.click("cancel");
    app.hold(vec![big.clone(), report.clone()]);
    app.see("Файлов: 2");
    app.send_files(1, None, &asked, None);
    assert_eq!(app.chat.held.borrow().len(), 2);
    let asked: Vec<_> = app.chat.held.borrow().iter().map(|held| held.path.clone()).collect();
    let asked: Vec<_> = asked.into_iter().filter(|path| **path == *report).collect();
    app.send_files(1, None, &asked, None);
    until("the other one waits", || (app.chat.held.borrow().len() == 1).then_some(()));
    app.see("big.bin");
    // Larger by now than what goes without a question.
    let asked: Vec<_> = app.chat.held.borrow().iter().map(|held| held.path.clone()).collect();
    let answered = last(&client, 1).seq;
    app.letter(answered, "reply");
    app.send_files(1, Some(answered), &asked, Some(66_000_000));
    assert!(app.chat.held.borrow().is_empty());
    until("it waits again", || (app.chat.held.borrow().len() == 1).then_some(()));
    app.see("За это время файл вырос и не отправлен");
    app.see("big.bin");
    assert_eq!(app.quoted.get(), Some(answered), "and it is still an answer");
    app.unquote();
    app.click("cancel");
    app.gone("held");
    friend.send_path(at_b, None, &report).unwrap();
    let seq = until("file", || Some(last(&client, 1)).filter(|m| !m.outgoing)).seq;
    until("the whole letter", || match last(&client, 1).body {
        Body::Media { ready: true, .. } => Some(()),
        _ => None,
    });
    // It was being answered: the quote goes with it, what was typed stays.
    app.letter(seq, "reply");
    app.fill("entry", "ответ");
    app.letter(seq, "erase");
    app.see("Сотрётся только на этом устройстве");
    app.agree();
    app.gone(&format!("letter-{seq}"));
    app.see("Сообщения, на которое вы отвечали, больше нет");
    app.gone("quote");
    assert_eq!(app.get::<gtk::Entry>("entry").text(), "ответ");
    app.fill("entry", "");
    let path = lab.dir.join("photo.png");
    std::fs::write(&path, raw.get_ref()).unwrap();
    let path = gio::File::for_path(path);
    // Whatever is in a channel stays there for its readers, so nothing in it can be for one viewing.
    let feed = client.create_channel("Вести").unwrap();
    app.select(Some(feed));
    app.send_photo(&path, feed, None);
    app.get::<gtk::Button>("photo-send");
    assert!(app.find::<gtk::ToggleButton>("photo-once").is_none());
    app.close();
    // One's own post is never under the fog.
    app.change_settings(|all| all.blur = true);
    let (file, shape) = msgr_pack::prepare(raw.get_ref()).unwrap();
    client.answer_media(feed, None, file, shape.into(), false).unwrap();
    let post = format!("sticker-{}", last(&client, feed).seq);
    until("the sticker is drawn", || {
        app.find::<gtk::Picture>(&post)?.paintable().filter(|p| p.is::<gdk::Texture>())
    });
    app.change_settings(|all| all.blur = false);
    app.select(Some(1));
    photo_editor(&app, &friend, at_b, &path);
    own_voice(&app, &friend, at_b);
    lists(&app, &friend, at_b);
    pinned(&app, &friend, at_b);
    languages(&app, &friend, at_b, &lab.dir);
    carried(&app, &friend, at_b, &lab.dir);
    gallery(&app);

    app.send_photo(&path, 1, None);
    app.get::<gtk::ToggleButton>("photo-once").set_active(true);
    app.click("photo-send");
    app.see("Фото · на один просмотр");
    let seq = until("the friend has the view-once one", || match last(&friend, at_b) {
        Message { body: Body::Media { ready: true, once: true, .. }, seq, .. } => Some(seq),
        _ => None,
    });
    friend.drop_file(friend.open_once(at_b, seq).unwrap()).unwrap();
    let (jpeg, kind) = msgr_core::media::prepare_photo(raw.get_ref()).unwrap();
    friend.answer_media(at_b, None, jpeg, kind, true).unwrap();
    let mine = |client: &Client| match last(client, 1) {
        Message {
            outgoing: false, body: Body::Media { ready: true, once: true, .. }, seq, ..
        } => Some(seq),
        _ => None,
    };
    let seq = until("view-once", || mine(&client));
    // An invitation waits for the one who comes back, a photo does not, whatever lies over or under them.
    app.ask_join("", Some(seq));
    app.sure("?", "", "!", |_, _| {});
    app.aside();
    app.close();
    let under = || app.window.visible_dialog().filter(|d| d.widget_name() == "join");
    until("the invitation under it", under);
    app.close_once();
    app.no_dialog();
    app.ask_join("", None);
    app.click(&format!("once-{seq}"));
    app.see("исчезнет навсегда");
    app.shot("31-once");
    app.mouse(&app.window, (6.0, 6.0), "click 1");
    app.pause(500);
    assert!(app.holds("once"), "a stray press has ended the only viewing");
    // Hidden from captures even by those who have switched that off.
    let hide = |on: bool| {
        app.settings.borrow_mut().concealed = on;
        app.conceal();
        CONCEALED.load(Ordering::Relaxed)
    };
    assert!(hide(false));
    // Even under another dialog.
    app.sure("?", "", "!", |_, _| {});
    assert!(hide(false) && app.window.visible_dialog().unwrap().widget_name() != "once");
    app.close();
    assert!(client.open_once(1, seq).is_err(), "the file is still on disk");
    app.aside();
    assert!(!hide(false) && hide(true));
    put_away(&until("the invitation is left", under));
    app.see("Просмотрено");
    let (jpeg, kind) = msgr_core::media::prepare_photo(raw.get_ref()).unwrap();
    friend.answer_media(at_b, None, jpeg, kind, true).unwrap();
    let seq = until("another view-once one", || mine(&client).filter(|new| *new != seq));
    app.click(&format!("once-{seq}"));
    // Minimised while it was being opened: either its turn had not come and it is still there, or it is gone.
    app.close_once();
    if let Ok(blob) = client.open_once(1, seq) {
        client.drop_file(blob).unwrap();
    }
    app.gone(&format!("once-{seq}"));
    // Nor does it wait for the one who comes back. A dialog put away while it was opening needs two frames for that.
    app.no_dialog();
    // The database is busy; the person leaves, comes back and opens the same letter: the first opening ends in
    // nothing and must not take the second one with it.
    let (jpeg, kind) = msgr_core::media::prepare_photo(raw.get_ref()).unwrap();
    friend.answer_media(at_b, None, jpeg, kind, true).unwrap();
    let seq = until("a third view-once one", || mine(&client).filter(|new| *new != seq));
    // Shown and marked as read: from here on the window itself has nothing to write.
    app.get::<gtk::Button>(&format!("once-{seq}"));
    until("read", || client.contacts().unwrap().iter().all(|c| c.unread == 0).then_some(()));
    let ((busy, is_busy), (free, is_free)) =
        (std::sync::mpsc::channel(), std::sync::mpsc::channel());
    let holder = std::thread::spawn({
        let client = client.clone();
        move || {
            client.open_once_for(1, seq, || {
                busy.send(()).unwrap();
                // Not for ever: the window may be waiting for the database itself, to mark a letter as read.
                is_free.recv_timeout(Duration::from_secs(5)).unwrap_or(false)
            })
        }
    });
    is_busy.recv().unwrap();
    app.click(&format!("once-{seq}"));
    app.close_once();
    app.click(&format!("once-{seq}"));
    let _ = free.send(false);
    assert!(holder.join().unwrap().is_err());
    app.see("исчезнет навсегда");
    app.close_once();
    let (voice, kind) = encode_voice(&vec![5000; 16_000]).unwrap();
    friend.answer_media(at_b, None, voice, kind, true).unwrap();
    let seq = until("view-once voice", || mine(&client).filter(|new| *new != seq));
    // It would sound into our own recording, and there is no second time.
    app.click("record");
    app.click(&format!("once-{seq}"));
    app.see(tr("Send or discard your recording first"));
    assert!(!last(&client, 1).spent);
    // Nor does a photo hide that the microphone listens.
    app.click(&client_photo(&app));
    app.gone("whole");
    app.click("cancel");
    app.click(&format!("once-{seq}"));
    if crate::audio::Player::start().is_ok() {
        app.see("Прослушано");
    } else {
        app.see(tr("Sound is unavailable"));
        assert!(!last(&client, 1).spent, "spent and not heard");
    }
    friend.answer_media(at_b, None, vec![1; 90], Kind::Circle { ms: 900 }, true).unwrap();
    app.see("на один просмотр, эта программа пока не умеет его показать");

    let spot = Spot { lat: 488_583_710, lon: 22_944_810, accuracy: 8 };
    friend.send_spot(at_b, None, spot, false).unwrap();
    let seq =
        until("location", || Some(last(&client, 1)).filter(|m| matches!(m.body, Body::Spot(_))))
            .seq;
    app.shot("32-pin");
    app.click(&format!("place-{seq}"));
    app.see("узнает это место");
    app.shot("32-place");
    app.close();
    // Nothing of a letter outlives it, not even in a dialog.
    app.click(&format!("place-{seq}"));
    app.see("узнает это место");
    client.remove_message(1, seq).unwrap();
    app.no_dialog();
    // For one viewing the coordinates are not in the chat, and with the window they are gone.
    friend
        .send_spot(at_b, None, Spot { lat: -338_567_844, lon: 1_512_152_967, accuracy: 12 }, true)
        .unwrap();
    // The last one before it is for one viewing too.
    let seq = until("view-once location", || mine(&client).filter(|new| *new > seq));
    app.gone(&format!("place-{seq}"));
    app.click(&format!("once-{seq}"));
    app.see("-33.856784, 151.215297");
    assert!(client.open_once(1, seq).is_err(), "the location is still on disk");
    app.click(&format!("place-{seq}"));
    app.see("узнает это место");
    app.close_once();
    app.see("Просмотрено");

    // More than 16 MiB waits for the person and can be put off again.
    std::fs::File::create(&big).unwrap().set_len(17 << 20).unwrap();
    friend.send_path(at_b, None, &big).unwrap();
    let seq = until("big file", || Some(last(&client, 1)).filter(|m| m.held)).seq;
    // Without a network it cannot arrive before we put it off.
    std::fs::write(&lab.cut, "").unwrap();
    app.see("big.bin, 17.8 МБ");
    app.see("Ждёт вашего решения");
    app.click(&format!("hold-{seq}"));
    until("loading is in progress", || (!last(&client, 1).held).then_some(()));
    app.click(&format!("hold-{seq}"));
    until("loading is postponed", || last(&client, 1).held.then_some(()));
    client.remove_message(1, seq).unwrap();
    std::fs::remove_file(&lab.cut).unwrap();

    // The backup: it needs its own words and a whole file, and a failure does no harm to the old database.
    app.action("win.backup");
    app.get::<gtk::Button>("backup-save");
    app.shot("28-backup");
    let copy = lab.dir.join("copy.msgrbak");
    app.save_backup(&gio::File::for_path(&copy));
    app.see("Копия сохранена");
    app.close();
    drop(client);
    app.window.close();
    until("closing", || program.active_window().is_none().then_some(()));
    let whole = std::fs::read(&copy).unwrap();
    let broken = lab.dir.join("broken.msgrbak");
    std::fs::write(&broken, &whole[..whole.len() - 1]).unwrap();
    let app = App::open(&program, lab.config("a.db"));
    app.start.over.set(true);
    app.start.set_mode(start::Mode::Restore);
    app.fill("words", &words);
    app.fill("password", "новое место");
    app.fill("again", "новое место");
    app.start.choose(Some(broken));
    app.see("broken.msgrbak");
    app.shot("29-restore");
    app.click("submit");
    app.see(tr::error(ClientError::BadBackup));
    assert!(app.config.db.exists(), "the old database is not in place");
    app.start.choose(Some(copy));
    let submit: gtk::Button = app.get("submit");
    submit.emit_clicked();
    let password: adw::PasswordEntryRow = app.get("password");
    assert!(!password.is_editable(), "another password typed now would be lost");
    // The screen is locked meanwhile: what has been done is told inside.
    app.leave_start();
    until("the entrance", || submit.is_sensitive().then_some(()));
    assert!(password.is_editable() && app.client().is_none());
    // The right password, and the same once more: whoever comes back may be typing already.
    app.fill("password", "новое место");
    submit.emit_clicked();
    assert!(password.is_editable());
    app.leave_start();
    password.set_text("но");
    until("the answer", || submit.is_sensitive().then_some(()));
    assert!(app.client().is_none() && password.text() == "но");
    app.fill("password", "новое место");
    app.click("submit");
    app.see("Переписка вернулась");
    app.get::<gtk::ListBoxRow>("contact-1").emit_activate();
    app.see("У моста");
    // A locked window keeps no photo, whatever stood over it.
    let letter = client_photo(&app);
    app.click(&letter);
    let whole: gtk::Picture = app.get("whole");
    app.lock();
    app.get::<adw::PasswordEntryRow>("password");
    until("the photo out of memory", || whole.paintable().is_none().then_some(()));
    // All that failed behind the lock is told at once, and nothing of it stays over the next lock.
    app.fill("password", "новое место");
    app.click("submit");
    app.get::<gtk::ListBoxRow>("contact-1").emit_activate();
    let held = lab.dir.join("держу.txt");
    std::fs::write(&held, "раз").unwrap();
    app.hold(vec![held]);
    app.get::<gtk::Widget>("held");
    app.news.borrow().borrow_mut().push("весть");
    app.send_held();
    app.lock();
    app.fill("password", "новое место");
    app.click("submit");
    let words = tr("Something could not be sent while the window was locked");
    app.see(&format!("весть\n{words}"));
    // One that comes a moment later does not take their place.
    app.later("поздняя")(&app);
    assert_eq!(app.notice(), Some(format!("весть\n{words}\nпоздняя")));
    app.shot("45-news");
    app.lock();
    app.get::<adw::PasswordEntryRow>("password");
    assert!(app.said.borrow().is_none() && app.news.borrow().borrow().is_empty());
    // A dialog that was open when the window went out of sight does not come back over the lock.
    app.fill("password", "новое место");
    app.click("submit");
    app.get::<gtk::ListBoxRow>("contact-1");
    app.action("win.find");
    until("the search", || app.top_dialog());
    // A form has one line for all such words, and they go with it.
    app.later("раз")(&app);
    app.later("два")(&app);
    app.see("раз\nдва");
    // What the form itself has to say does not push them out.
    app.toast("своё");
    app.see("раз\nдва\nсвоё");
    app.toast("");
    app.see("раз\nдва");
    app.close();
    until("closed", || app.news.borrow().borrow().is_empty().then_some(()));
    app.action("win.find");
    until("the search again", || app.top_dialog());
    app.pause(500);
    app.window.set_visible(false);
    app.lock();
    app.window.present();
    assert!(app.window.visible_dialog().is_none());
    app.pause(500);
    app.get::<adw::PasswordEntryRow>("password");
    // Nor does one that has come up while the window was out of sight.
    app.fill("password", "новое место");
    app.click("submit");
    app.get::<gtk::ListBoxRow>("contact-1");
    app.window.set_visible(false);
    app.sure("Вопрос", "над замком", "Да", |_, _| ());
    app.pause(500);
    app.lock();
    app.window.present();
    app.pause(1000);
    assert!(app.window.visible_dialog().is_none() && app.find::<gtk::Button>("yes").is_none());
    app.fill("password", "новое место");
    app.click("submit");
    app.get::<gtk::ListBoxRow>("contact-1").emit_activate();
    app.fill("entry", "я вернулась");
    app.click("send");
    until("letter after restore", || {
        let all = friend.messages(at_b, 5).unwrap().into_iter();
        all.map(|m| m.body).find(|b| *b == Body::Text("я вернулась".into()))
    });
    app.window.close();
    running.abort();
}

#[test]
#[ignore = "started by window_on_x11_in_russian and window_on_wayland_in_english"]
fn scenario() {
    let lab = Lab::new();
    let (dir, cut) = (lab.dir.clone(), lab.cut.clone());
    let ms = Duration::from_millis;
    let config = |db: &str| lab.config(db);
    crate::take_emoji();
    gtk::init().unwrap();
    adw::init().unwrap();

    let (session_bus, shown) = desktop();

    // An ordinary launch shows the window, a repeated one shows the same, closing leaves nothing behind.
    let program = application(Config { single: true, ..config("first.db") });
    program.register(gio::Cancellable::NONE).unwrap();
    program.activate();
    let window = until("window", || program.active_window());
    program.activate();
    pump();
    assert_eq!(program.windows().len(), 1);
    window.close();
    until("closing", || program.active_window().is_none().then_some(()));
    // Started again while it still finishes something without a window.
    program.activate();
    until("another window", || program.active_window()).close();
    until("closing", || program.active_window().is_none().then_some(()));

    let app = App::open(&program, config("a.db"));
    first_start(&app, &dir);
    app.fill("password", "короткий"[..6].as_ref());
    app.click("submit");
    app.see(tr("At least 8 characters are needed"));
    app.fill("password", "верный пароль");
    app.fill("again", "другой пароль");
    app.click("submit");
    app.see(tr("Passwords do not match"));
    app.shot("1-start");
    app.fill("again", "верный пароль");
    // Locked while the database is being made: the words are still shown, after the login.
    let submit: gtk::Button = app.get("submit");
    submit.emit_clicked();
    app.leave_start();
    until("made", || submit.is_sensitive().then_some(()));
    assert!(app.client().is_none() && app.find::<gtk::Button>("words-done").is_none());
    app.fill("password", "верный пароль");
    app.click("submit");
    app.get::<gtk::Button>("words-done");
    let client = app.client().unwrap();
    let card = client.card().unwrap();
    assert_eq!((card.name.as_str(), card.about.as_str()), ("Анна", "Люблю тишину"));
    assert!(card.photo.is_some());
    let words = client.words("верный пароль").unwrap();
    app.see(&format!(" 1. {}", words.split(' ').next().unwrap()));
    app.see(&format!("24. {}", words.split(' ').next_back().unwrap()));
    app.shot("2-words");
    app.click("words-done");
    app.gone("words-done");
    assert!(app.said.borrow().is_none(), "a notification stayed from the login screen");

    // Network: without a connection the program offers bridges and does not save a wrong one.
    until("connection", || (client.status().net == msgr_net::net::State::Ready).then_some(()));
    app.gone("connection");
    std::fs::write(&cut, "").unwrap();
    until("no internet", || {
        let sign = app.find::<gtk::Button>("connection")?;
        (sign.tooltip_text().as_deref() == Some(tr("No internet"))).then_some(())
    });
    app.shot("12-offline");
    // Chosen on a phone and come with a backup: it goes back there.
    let phone = msgr_net::tor::Rules { cover: true, ..client.rules().unwrap() };
    client.set_network(phone, None, true).unwrap();
    app.action("win.network");
    app.get::<adw::SwitchRow>("network-only-bridges").set_active(true);
    app.click("network-save");
    // With lyrebird on the computer the built-in bridges are enough.
    let rules = msgr_net::tor::Rules { only_bridges: true, ..Default::default() };
    if msgr_net::tor::no_way(&rules) {
        app.see(tr("Add bridges first"));
    } else {
        app.gone("network-save");
        app.action("win.network");
    }
    let lines: gtk::TextView = app.get("network-bridges");
    let only_mailbox: adw::SwitchRow = app.get("network-only-mailbox");
    app.get::<adw::SwitchRow>("network-only-bridges").set_active(true);
    lines.buffer().set_text("опечатка");
    app.click("network-save");
    app.see(tr("Not recognized"));
    let bridge = |n: u8| format!("192.0.2.{n}:443 0123456789ABCDEF0123456789ABCDEF0123456{n}");
    lines.buffer().set_text(&format!("['{}']", bridge(1)));
    app.window.clipboard().set_text(&format!("['{}', '{}']", bridge(1), bridge(2)));
    app.click("network-paste");
    let both = format!("{}\n{}", bridge(1), bridge(2));
    until("bridges from the clipboard", || (dialogs::shown(&lines.buffer()) == both).then_some(()));
    app.fill("network-entry", "страна");
    app.click("network-save");
    app.see(tr("Not recognized"));
    app.fill("network-entry", "de, fr");
    only_mailbox.set_active(true);
    app.click("network-save");
    app.see(tr("This needs a mailbox: add its link first"));
    only_mailbox.set_active(false);
    app.shot("13-network");
    let mailbox = encode_link("msgrbox:1:", Zeroizing::new(vec![9; 80]));
    app.window.clipboard().set_text(&mailbox);
    app.click("network-paste");
    app.click("network-save");
    app.gone("network-save");
    let rules = client.rules().unwrap();
    assert!(rules.only_bridges && rules.cover && rules.bridges.join("\n") == both);
    assert_eq!(rules.avoid_entry, [*b"DE", *b"FR"]);
    assert_eq!(client.addresses().unwrap(), (Some(mailbox), true));
    std::fs::remove_file(&cut).unwrap();
    app.gone("connection");
    app.action("win.connection");
    app.see(tr("the mailbox does not answer"));
    app.click("reconnect");
    let log: gtk::TextView = app.get("journal");
    until("connection log", || {
        dialogs::shown(&log.buffer()).contains(tr("Starting over at your request")).then_some(())
    });
    app.shot("14-connection");
    app.enter("win.network");
    app.fill("network-mailbox", "");
    app.click("network-save");
    app.gone("network-save");
    app.close();
    assert_eq!(client.addresses().unwrap(), (None, true));

    // Invitation: the link, the QR code and the clipboard carry the same thing.
    app.action("win.invite");
    app.fill("invite-name", "Борис <b>");
    app.click("invite-create");
    let link = app.get::<gtk::Label>("invite-link").label().to_string();
    let picture = app.get::<gtk::Picture>("invite-qr").paintable().unwrap();
    let invitation = picture.downcast::<gdk::Texture>().unwrap();
    let live = qr::from_picture(&invitation.save_to_png_bytes()).unwrap().remove(0);
    assert!(live.starts_with(&link), "the code holds the same link and the live screen mark");
    app.click("invite-link-copy");
    app.see(tr("Link copied"));
    app.shot("3-invite");
    app.close();

    let friend = lab.person("b.db");
    let run = |c: &Arc<Client>| lab.run(c);
    let friend_task = run(&friend);
    let at_b = friend.join(&link, "Анна").unwrap();
    app.see(tr("No messages yet"));
    let row: gtk::ListBoxRow = app.get("contact-1");
    row.emit_activate();
    app.see(tr("code not verified"));
    app.get::<gtk::Entry>("entry");

    // The chat. Markup in someone else's text stays text.
    app.get::<gtk::Entry>("entry").emit_activate();
    app.fill("entry", "Привет! Как добрался?");
    app.click("send");
    let texts = |c: &Client, id: u32| -> Vec<String> {
        let all = c.messages(id, 50).unwrap().into_iter().filter(|m| !m.outgoing);
        all.filter_map(|m| if let Body::Text(t) = m.body { Some(t.plain()) } else { None })
            .collect()
    };
    until("the friend has the message", || {
        (texts(&friend, at_b) == ["Привет! Как добрался?"]).then_some(())
    });
    friend.send_text(at_b, "Хорошо <b>&amp;</b> быстро").unwrap();
    app.see("Хорошо <b>&amp;</b> быстро");
    app.sign(tr("delivered"));
    // Only what is on the screen has been read: the rest of a long page has not.
    friend.send_text(at_b, "высоко\n".repeat(60)).unwrap();
    app.see(tr("Click to see it in full"));
    let newest = app.client().unwrap().newest(1).unwrap().unwrap().seq;
    app.click(&format!("whole-{newest}"));
    until("the end of a long letter", || {
        app.see_end();
        (app.on_screen() == [newest]).then_some(())
    });
    app.jump(app.client().unwrap().messages(1, 50).unwrap()[0].seq);
    until("the beginning", || (app.on_screen().len() > 1).then_some(()));
    let end = app.chat.scroll.vadjustment();
    end.set_value(end.upper());
    friend.send_text(at_b, "Снова <b>&amp;</b> быстро").unwrap();
    app.see("Снова <b>&amp;</b> быстро");
    if !app.window.is_active() {
        let (title, body) = until("notification", || shown.borrow().last().cloned());
        assert_eq!(title, "Pwnger");
        assert_eq!(body, tr("New message"), "no foreign text in the notification");
    }

    // Reactions both ways and disappearing messages.
    let last = app.client().unwrap().messages(1, 1).unwrap().remove(0).seq;
    let rows = || std::iter::successors(app.chat.list.first_child(), WidgetExt::next_sibling);
    let letters = || rows().collect::<Vec<_>>();
    // What happened just before is on the screen already, or it would be counted as well.
    app.pause(1000);
    let before = letters();
    let entry = app.chat.entry.clone();
    entry.grab_focus();
    app.click(&format!("react-{last}"));
    app.shot("4-reaction");
    app.click("emoji-🔥");
    let reacted = |c: &Client, id: u32| {
        let all = c.messages(id, 50).unwrap().into_iter().flat_map(|m| m.reactions);
        all.map(|r| (r.emoji, r.mine)).collect::<Vec<_>>()
    };
    until("the friend has the reaction", || {
        (reacted(&friend, at_b) == [("🔥".into(), false)]).then_some(())
    });
    app.get::<gtk::ToggleButton>("reacted-🔥");
    let after = letters();
    let names = |all: &[gtk::Widget]| all.iter().map(WidgetExt::widget_name).collect::<Vec<_>>();
    assert_eq!(names(&before), names(&after), "each in its place");
    let anew: Vec<_> = after.iter().filter(|row| !before.contains(row)).collect();
    assert!(anew.len() == 1 && anew[0].widget_name() == format!("letter-{last}"), "{anew:?}");
    // Their buttons hold the window.
    drop((before, after));
    let theirs = friend.messages(at_b, 50).unwrap().into_iter().find(|m| !m.outgoing).unwrap();
    friend.react(at_b, theirs.seq, "👍").unwrap();
    app.get::<gtk::ToggleButton>("reacted-👍");
    app.click("reacted-🔥");
    until("reaction removed", || (reacted(&friend, at_b) == [("👍".into(), true)]).then_some(()));
    app.action("win.timer");
    ActionRowExt::activate(&app.get::<adw::ActionRow>("timer-3600"));
    until("the friend has the timer", || (friend.timer(at_b).unwrap() == 3600).then_some(()));
    let sign = || app.get::<gtk::Button>("timer").has_css_class("accent");
    until("the sign speaks of the timer", || sign().then_some(()));
    app.shot("4-timer");
    app.close();
    let timer = |seconds| {
        let words = fading::words(seconds);
        let words = [("name", tr("You")), ("time", words.as_str())];
        fill(tr("{name}: disappearing messages: {time}"), &words)
    };
    app.see(&timer(3600));
    app.change_settings(|s| s.notify = 3);
    shown.borrow_mut().clear();
    friend.send_text(at_b, "Это исчезнет").unwrap();
    app.see(&fill(tr("disappears: {time}"), &[("time", &fading::words(3600))]));
    if !app.window.is_active() {
        let (_, body) = until("notification", || shown.borrow().last().cloned());
        assert_eq!(body, tr("New message"), "a disappearing letter does not stay on the desktop");
    }
    app.change_settings(|s| s.notify = 1);
    app.shot("4-fading");
    app.action("win.timer");
    friend.set_timer(at_b, 0).unwrap();
    until("the choice on the screen follows the other side", || {
        let dialog = app.window.visible_dialog();
        dialog.is_some_and(|d| d.widget_name() == "timer 0").then_some(())
    });
    app.close();
    app.see(&fill(
        tr("{name}: disappearing messages: {time}"),
        &[("name", "Борис <b>"), ("time", tr("off"))],
    ));

    app.action("win.code");
    let code = app.get::<gtk::Label>("code-text").label().replace('\n', " ");
    assert_eq!(Some(code), friend.safety_code(at_b).unwrap());
    app.shot("4-code");
    let (matches, scan) =
        (app.get::<adw::SwitchRow>("code-verified"), app.get::<gtk::Button>("code-scan"));
    for on in [true, false, true] {
        matches.set_active(on);
        assert_eq!(scan.parent().unwrap().get_visible(), !on, "nothing left to verify");
        // Three turns within one frame make the switch of GTK stay in memory.
        app.pause(300);
    }
    drop((matches, scan));
    app.close();
    until("nothing to warn of", || app.chat.title.subtitle().is_empty().then_some(()));

    // Photos both ways; a damaged one is shown as damaged.
    let picture = image::RgbImage::from_fn(900, 600, |x, y| image::Rgb([x as u8, y as u8, 120]));
    let photo = dir.join("photo.png");
    picture.save(&photo).unwrap();
    app.send_photo(&gio::File::for_path(&photo), 1, None);
    app.click("photo-send");
    let media = |c: &Client, id: u32, want: fn(&Kind) -> bool| {
        c.messages(id, 50).unwrap().into_iter().filter(|m| !m.outgoing).find_map(|m| match m.body {
            Body::Media { kind, blob, ready: true, .. } if want(&kind) => c.media(blob).unwrap(),
            _ => None,
        })
    };
    let jpeg = until("the friend has the photo", || {
        media(&friend, at_b, |k| matches!(k, Kind::Photo { .. }))
    });
    assert_eq!(image::load_from_memory(&jpeg).unwrap().width(), 900);
    friend.send_media(at_b, jpeg, Kind::Photo { width: 900, height: 600 }).unwrap();
    let pictures = |n: usize| {
        until("photo in the window", || {
            let mut seen = 0;
            walk(app.chat.list.upcast_ref(), &mut |w| {
                seen += usize::from(w.is::<gtk::Picture>());
                false
            });
            (seen == n).then_some(())
        });
    };
    pictures(2);
    // The room for a photo follows its proportions, with no empty margins.
    let size = |w: &gtk::Widget| (w.width(), w.height());
    until("photo size", || {
        let shown = walk(app.chat.list.upcast_ref(), &mut |w| w.is::<gtk::Picture>())?;
        let (w, h) = size(&shown);
        ((h - w * 2 / 3).abs() < 3 && (200..=320).contains(&h)).then_some(())
    });
    friend.send_media(at_b, vec![7; 900], Kind::Photo { width: 9, height: 9 }).unwrap();
    app.see(tr("Damaged photo"));
    app.send_photo(&gio::File::for_path(dir.join("нет.png")), 1, None);
    app.see(tr("Not found"));

    // Voice: recording from the "microphone" and playback into the "speaker".
    app.click("record");
    assert!(app.get::<gtk::Label>("recording").label().starts_with("0:"));
    assert!(app.find::<gtk::Entry>("entry").is_none(), "the draft does not cover the recording");
    app.click("cancel");
    app.see(tr("Recording discarded"));
    assert!(app.recorder.borrow().is_none());
    app.click("record");
    app.see("");
    assert!(app.recorder.borrow().is_some(), "recording did not start");
    let start = Instant::now();
    while start.elapsed() < ms(300) {
        pump();
    }
    app.click("record");
    app.click("send");
    let voice = until("the friend has the voice", || {
        media(&friend, at_b, |k| matches!(k, Kind::Voice { .. }))
    });
    let loud = decode_voice(&voice).unwrap().iter().filter(|s| s.unsigned_abs() > 3000).count();
    assert!(loud > 1000, "silence in the recording");
    let (short, kind) = encode_voice(&vec![5000; 16_000]).unwrap();
    friend.send_media(at_b, short, kind).unwrap();
    app.see("0:01");
    // The letter we answer has disappeared: the recording goes on, and is sent alone.
    client.send_text(1, "скоро исчезнет").unwrap();
    let newest = || client.messages(1, 1).unwrap().remove(0);
    let gone = newest().seq;
    app.letter(gone, "reply");
    // What was sent before is long ago.
    app.chat.wrote.set(None);
    app.chat.sent.set(None);
    app.click("record");
    client.remove_message(1, gone).unwrap();
    let start = Instant::now();
    while start.elapsed() < ms(300) {
        pump();
    }
    app.see(tr("The message you were answering is gone"));
    assert!(app.recorder.borrow().is_some() && app.quoted.get().is_none());
    // At once, without looking at it. The next press is not for what opens or comes meanwhile.
    let edits = app.chat.edits.get();
    app.chat.sent.set(None);
    app.click("send");
    assert!(app.chat.edits.get() != edits && app.chat.sent.get().is_some());
    // Nor does it open the microphone again.
    app.toggle_recording();
    assert!(app.recorder.borrow().is_none());
    until("the recording is sent", || {
        let m = newest();
        (m.outgoing && matches!(m.body, Body::Media { kind: Kind::Voice { .. }, .. })).then_some(())
    });
    // What was selected to be copied stays selected when the list is built anew.
    let text: gtk::Label = until("letter text", || {
        let mut found = None;
        walk(app.chat.list.upcast_ref(), &mut |w| {
            found = w.clone().downcast().ok().filter(|_| w.widget_name().starts_with("text-"));
            found.is_some()
        });
        found
    });
    // A mouse selects what is on the screen, and this one may be far above it.
    let view: gtk::Viewport = app.chat.scroll.child().and_downcast().unwrap();
    view.set_scroll_to_focus(false);
    text.grab_focus();
    text.select_region(0, 2);
    let name = text.widget_name();
    app.show_messages();
    assert_eq!(app.get::<gtk::Label>(&name).selection_bounds(), Some((0, 2)));
    app.get::<gtk::Entry>("entry").grab_focus();
    app.shot("5-chat");
    until("end of the conversation on screen", || {
        let a = app.chat.scroll.vadjustment();
        (a.upper() > a.page_size() && a.value() + a.page_size() >= a.upper() - 1.0).then_some(())
    });
    let play = until("play button", || {
        let mut last = None;
        walk(app.chat.list.upcast_ref(), &mut |w| {
            if w.widget_name().starts_with("play-") {
                last = w.clone().downcast::<gtk::Button>().ok();
            }
            false
        });
        last
    });
    play.emit_clicked();
    let blob: u64 = play.widget_name().strip_prefix("play-").unwrap().parse().unwrap();
    let icon = || app.voices.borrow()[&blob].button.icon_name().unwrap();
    until("pause button", || icon().contains("pause").then_some(()));
    let speaker = dir.join("speaker.raw");
    until("sound", || std::fs::metadata(&speaker).ok().filter(|f| f.len() > 3_200));
    until("silence after the end", || app.player.borrow().is_none().then_some(()));
    assert!(icon().contains("start"));
    play.emit_clicked();
    until("what was heard can be replayed", || app.player.borrow().is_some().then_some(()));
    play.emit_clicked();
    assert!(app.player.borrow().is_none(), "a second press stops it");
    // Its handler owns the window.
    drop(play);
    let (long, kind) = encode_voice(&vec![5000; 16_000 * 60]).unwrap();
    friend.send_media(at_b, long, kind).unwrap();
    // Not by the words "1:00": the time of a letter may end so.
    let long = until("the long voice", || {
        let m = newest();
        matches!(m.body, Body::Media { ready: true, kind: Kind::Voice { ms: 60_000, .. }, .. })
            .then_some(m)
    });
    let Body::Media { blob, .. } = long.body else { panic!() };
    until("its button", || {
        app.find::<gtk::Button>(&format!("play-{blob}")).map(|b| b.emit_clicked())
    });
    until("the long voice sounds", || app.player.borrow().is_some().then_some(()));
    // Even if its row has left the page.
    friend.send_text(at_b, "поверх голосового").unwrap();
    app.see("поверх голосового");
    app.chat.shown.set(1);
    app.show_messages();
    assert!(app.player.borrow().is_some() && !app.voices.borrow().contains_key(&blob));
    let start = Instant::now();
    client.remove_message(1, long.seq).unwrap();
    until("it is cut short", || app.player.borrow().is_none().then_some(()));
    assert!(start.elapsed() < Duration::from_secs(30), "it was heard to the end");

    // A button loads older messages.
    app.chat.shown.set(1);
    app.show_messages();
    app.click("earlier");
    app.see("Привет! Как добрался?");

    // Nothing from a blocked person is shown, until we want it again.
    let person = app.current.get().unwrap();
    app.deed(person, "block");
    app.agree();
    app.see(tr("You have blocked this person"));
    assert!(!app.chat.may_write());
    app.answer(&app.chat.list.last_child().unwrap());
    assert!(app.quoted.get().is_none(), "nothing can be sent to answer with");
    app.shot("5-blocked");
    app.click("unblock");
    app.gone("unblock");
    assert!(app.chat.may_write());
    client.block(person, true).unwrap();
    app.action("win.settings");
    let window = app.window.visible_dialog().and_downcast::<adw::PreferencesDialog>().unwrap();
    window.set_visible_page_name("security");
    drop(window);
    app.pause(600);
    app.shot("5-blocked-settings");
    app.action("win.blocked");
    app.get::<gtk::Button>("blocked-free");
    app.pause(600);
    app.shot("5-blocked-people");
    app.click("blocked-free");
    app.gone("blocked-free");
    app.see(tr("You have not blocked anyone"));
    app.close_dialogs();
    assert!(app.chat.may_write());
    app.deed(person, "report");
    app.see(tr("Report"));
    app.shot("5-report");
    app.decide("copy");

    // A group: first we create one, then we are invited.
    app.action("win.group");
    app.fill("group-name", "Поход <b>");
    // Our own name stands there already.
    assert_eq!(app.get::<adw::EntryRow>("group-me").text(), "Анна");
    app.fill("group-me", "");
    app.click("group-create");
    app.see(tr("Enter a name"));
    app.fill("group-me", "Аня");
    app.click("group-create");
    app.click("member-invite");
    app.see(tr("Not in the group yet"));
    let theirs = |standing: Standing| {
        until("the friend has the group", || {
            friend.groups().unwrap().into_iter().find(|g| g.standing == standing)
        })
    };
    friend.join_group(theirs(Standing::Invited).id, "Боря").unwrap();
    app.see(tr("Code verified"));
    app.click("member-block");
    app.agree();
    app.see(tr("You have blocked this person"));
    app.click("member-block");
    app.see(tr("Code verified"));
    let chat = theirs(Standing::Member).id;
    app.shot("5-members");
    app.close();
    app.see(&fill(tr("Members: {count}"), &[("count", "2")]));
    app.fill("entry", "Всем привет");
    app.click("send");
    until("letter in the group", || (texts(&friend, chat) == ["Всем привет"]).then_some(()));
    friend.send_text(chat, "И тебе").unwrap();
    app.see("И тебе");
    app.see(&format!("{}: Борис <b>", tr("Joined the group")));
    app.shot("5-group");
    app.action("win.about");
    app.click("member-remove");
    app.agree();
    app.close();
    theirs(Standing::Out);
    app.see(&format!("{}: Борис <b>", tr("No longer in the group")));
    app.deed(app.current.get().unwrap(), "delete");
    app.agree();
    app.see(tr("Choose a contact"));
    assert!(app.client().unwrap().groups().unwrap().is_empty());

    let id = friend.create_group("Дача", "Боря").unwrap();
    friend.invite_to_group(id, at_b).unwrap();
    app.see(&fill(tr("{name} invites you to the group"), &[("name", "Борис <b>")]));
    let ours = || app.client().unwrap().groups().unwrap().into_iter().next();
    let open = || {
        let row = format!("contact-{}", until("invitation", ours).id);
        app.get::<gtk::ListBoxRow>(&row).emit_activate();
        app.get::<gtk::Button>("accept-join");
    };
    open();
    app.shot("5-accept");
    app.click("accept-decline");
    until("refusal", || ours().is_none().then_some(()));
    until("the friend has the refusal", || {
        let ours = friend.groups().unwrap().into_iter().find(|g| g.id == id).unwrap();
        ours.invited.is_empty().then_some(())
    });
    friend.invite_to_group(id, at_b).unwrap();
    open();
    // Taken back while the question is open: neither it nor an empty chat stays.
    let asked = || friend.groups().unwrap().into_iter().find(|g| g.id == id)?.invited.pop();
    let us = until("invited again", asked).peer;
    friend.remove_member(id, &us).unwrap();
    app.gone("accept-join");
    app.see(tr("Choose a contact"));
    friend.invite_to_group(id, at_b).unwrap();
    open();
    // The name from a group that was deleted has gone with it, the one from the profile stands there.
    assert_eq!(app.get::<adw::EntryRow>("group-me").text(), "Анна");
    app.fill("group-me", "Аня");
    app.click("accept-join");
    app.see(&fill(tr("Members: {count}"), &[("count", "2")]));
    app.action("win.leave");
    app.agree();
    app.see(tr("You are no longer in the group"));
    // From its page this time.
    app.action("win.about");
    app.enter("chat.delete");
    app.agree();

    // A channel: a friend reads ours, we read someone else's.
    app.action("win.channel");
    app.fill("channel-name", "Вести <b>");
    app.click("channel-create");
    app.see(tr(
        "Whoever gets this link can read the channel and pass the link on. It cannot be revoked.",
    ));
    app.shot("5-channel-link");
    app.close();
    app.see(tr("Your channel"));
    app.fill("entry", "Воду дадут в шесть");
    app.click("send");
    app.see("Воду дадут в шесть");
    let feed = app.client().unwrap().channels().unwrap()[0].link.clone();
    let theirs = friend.follow_channel(&feed).unwrap();
    until("the friend has the post", || {
        (texts(&friend, theirs) == ["Воду дадут в шесть"]).then_some(())
    });
    // How many have seen it is counted, and nobody is named. Reactions wait for the owner's word.
    let us = app.client().unwrap();
    let newest = |who: &Client, chat: u32| who.messages(chat, 1).unwrap().pop().unwrap();
    let post = newest(&us, app.current.get().unwrap()).seq;
    let copy = newest(&friend, theirs).seq;
    let counted = |post: u64, count: &str| {
        until(count, || {
            let views = app.get::<adw::Bin>(&format!("views-{post}")).child()?;
            let number = views.last_child().and_downcast::<gtk::Label>()?;
            (number.label() == count).then_some(())
        });
    };
    counted(post, "0");
    friend.mark_read(theirs, copy, copy, &[copy].into()).unwrap();
    counted(post, "1");
    app.gone(&format!("react-{post}"));
    app.action("win.about");
    app.get::<adw::SwitchRow>("channel-reactions").set_active(true);
    app.shot("5-channel-page");
    app.close();
    app.click(&format!("react-{post}"));
    app.gone("seek-emoji");
    app.shot("5-channel-reactions");
    app.click("emoji-👍");
    until("the reader may react", || Some(newest(&friend, theirs)).filter(Message::may_react));
    friend.react(theirs, copy, "👍").unwrap();
    until("both", || {
        let button = app.get::<gtk::ToggleButton>("reacted-👍");
        (button.is_active() && button.label()? == "👍 2").then_some(())
    });
    app.letter(post, "pin");
    app.see(tr("You pinned a message"));
    until("the reader has the pin", || friend.pinned(theirs).unwrap().pop());
    app.shot("5-channel-counts");
    app.action("win.about");
    app.enter("chat.delete");
    app.agree();
    app.see(tr("Choose a contact"));

    friend.remove_channel(theirs).unwrap();
    let theirs = friend.create_channel("Погода").unwrap();
    friend.send_text(theirs, "Завтра снег").unwrap();
    let feed = friend.channels().unwrap()[0].link.clone();
    app.action("win.join");
    app.window.clipboard().set_text(&feed);
    app.click("join-paste");
    app.gone("join-name");
    app.click("join-accept");
    app.see("Завтра снег");
    app.see(tr("You read this channel"));
    app.see(tr("Only the owner of the channel can write here"));
    app.gone("entry");
    // The other way round: we read, and the owner hears that somebody has.
    let post = newest(&us, app.current.get().unwrap()).seq;
    if app.window.is_active() {
        counted(post, "1");
        until("the owner counts us", || {
            Some(newest(&friend, theirs)).filter(|m| m.echo.is_some_and(|echo| echo.views == 1))
        });
    } else {
        // Nobody is in front of the screen.
        counted(post, "0");
    }
    friend.set_channel_reactions(theirs, true).unwrap();
    friend.pin_letter(theirs, newest(&friend, theirs).seq, true).unwrap();
    app.see(&fill(tr("{name} pinned a message"), &[("name", "Погода")]));
    app.get::<gtk::Button>("pinned");
    app.gone("unpin");
    drop(us);
    app.click(&format!("react-{post}"));
    app.click("emoji-🔥");
    until("the owner sees only a number", || {
        // The pin has come after it.
        let all = friend.messages(theirs, 5).unwrap();
        all.into_iter().find(|m| m.reactions.iter().any(|r| r.emoji == "🔥" && !r.mine))
    });
    app.shot("5-channel");
    app.deed(app.current.get().unwrap(), "delete");
    app.agree();
    until("unsubscribed", || app.client().unwrap().channels().unwrap().is_empty().then_some(()));
    app.get::<gtk::ListBoxRow>("contact-1").emit_activate();

    // Without internet: the switch and a bundle as a file.
    app.action("win.offline");
    app.get::<adw::SwitchRow>("offline-switch").set_active(true);
    app.action("win.connection");
    // Another copy of this test may be nearby.
    app.see(&fill(tr("nearby: {count}"), &[("count", "")]));
    app.close();
    let share = app.get::<adw::SwitchRow>("offline-share");
    assert!(share.is_sensitive() && !share.is_active(), "others' only with permission");
    share.set_active(true);
    assert!(app.client().unwrap().status().share);
    share.set_active(false);
    drop(share);
    app.shot("6-offline");
    app.get::<adw::SwitchRow>("offline-switch").set_active(false);
    app.close();
    let bundle = gio::File::for_path(dir.join("bundle"));
    app.save_bundle(&bundle);
    app.see(tr("Bundle saved"));
    app.open_bundle(&bundle);
    app.see(&fill(tr("For you: {own}, to pass on: {carried}"), &[("own", "0"), ("carried", "0")]));

    // libadwaita frees a closing dialog in the middle of layout if the window is being narrowed then.
    for ms in (0..200).step_by(40) {
        app.action("win.offline");
        app.pause(300);
        app.close();
        app.pause(ms);
        app.window.set_default_size(360, 640);
        app.pause(100);
        app.window.set_default_size(900, 640);
        app.pause(100);
    }

    app.window.set_default_size(360, 640);
    app.pause(400);
    // However many reactions a letter has.
    let mut letter = client.messages(1, 1).unwrap().remove(0);
    letter.reactions = ["👍", "❤", "😂", "😮", "😢", "🔥"]
        .map(|emoji| Reacted { emoji: emoji.into(), count: 2, mine: emoji == "🔥" })
        .into();
    app.chat.list.append(&app.bubble(&letter, ""));
    app.get::<gtk::ToggleButton>("reacted-🔥");
    assert_eq!(app.get::<gtk::Button>(&format!("more-{}", letter.seq)).label().unwrap(), "+3");
    app.pause(100);
    let fits = || {
        let least = app.chat.page.measure(gtk::Orientation::Horizontal, -1).0;
        // The chain of widgets that ask for it.
        let mut wide = Vec::new();
        walk(app.chat.page.upcast_ref(), &mut |w| {
            if w.measure(gtk::Orientation::Horizontal, -1).0 > 326 {
                wide.push(format!("{} {}", w.type_().name(), w.widget_name()));
            }
            false
        });
        assert!(least <= 350, "it does not fit into the narrowest window: {least}, {wide:?}");
    };
    fits();
    app.shot("8-narrow");
    // The time of a photo stands right under it.
    let letter = app
        .letters()
        .into_iter()
        .find(|letter| walk(letter, &mut |w| w.is::<gtk::Picture>()).is_some());
    let drawn = walk(&letter.unwrap(), &mut |w| w.is::<gtk::Picture>()).unwrap();
    let size = (drawn.width(), drawn.height());
    drop(drawn);
    assert!((size.1 - size.0 * 2 / 3).abs() < 3, "{size:?}");
    app.show_messages();
    // Back at the list nobody sees that a recording goes on.
    app.click("record");
    app.pause(300);
    fits();
    app.click("record");
    app.get::<gtk::Button>("listen");
    fits();
    app.shot("8-narrow-voice");
    app.click("cancel");
    app.click("record");
    assert!(app.recorder.borrow().is_some());
    app.chat.uncovered.borrow_mut().insert(1);
    app.split.set_show_content(false);
    until("recording cancelled", || app.recorder.borrow().is_none().then_some(()));
    assert!(app.chat.uncovered.borrow().is_empty(), "whoever comes back by the list sees it");
    app.see(tr("Recording discarded"));
    app.split.set_show_content(true);
    app.action("win.rename");
    let name: adw::EntryRow = app.get("rename-name");
    assert_eq!(name.text(), "Борис <b>");
    app.shot("9-narrow-rename");
    app.fill("rename-name", "   ");
    app.click("rename-save");
    app.gone("rename-name");
    assert_eq!(client.contacts().unwrap()[0].name, "Борис <b>", "an empty name is not saved");
    app.action("win.rename");
    app.fill("rename-name", "Борис Иванович");
    app.click("rename-save");
    app.see("Борис Иванович");

    // Invited through the window: the contact appears and waits for an answer.
    let (_, other_link) = friend.invite("Анна два").unwrap();
    app.fill("entry", "недописанное Борису");
    app.action("win.join");
    let field: adw::EntryRow = app.get("join-link");
    app.window.clipboard().set_text("просто текст");
    app.click("join-paste");
    app.see(tr("There is nothing suitable in the clipboard"));
    app.window.clipboard().set_text(&other_link);
    app.click("join-paste");
    until("link from the clipboard", || (field.text() == *other_link).then_some(()));
    app.window.clipboard().set_texture(&invitation);
    app.click("join-paste");
    until("code from the clipboard", || (field.text() == live).then_some(()));
    let empty = photo.clone();
    // One that has been overtaken says nothing.
    let (heard, hear) = tokio::sync::watch::channel(false);
    let taken = move |text: &str, _| text.is_empty() && !heard.send_replace(true);
    let other = empty.clone();
    app.read_qr(Rc::new(taken), move || read_most(&other, MAX_PICTURE));
    until("the overtaken one", || hear.borrow().then_some(()));
    let refused = tr("There is no suitable code in the picture");
    let label =
        |w: &gtk::Widget| w.downcast_ref::<gtk::Label>().is_some_and(|l| l.text() == refused);
    assert!(walk(app.window.upcast_ref(), &mut |w| label(w)).is_none());
    app.read_qr(Rc::new(|_, _| false), move || read_most(&empty, MAX_PICTURE));
    app.see(tr("There is no suitable code in the picture"));
    // With `MSGR_CAMERA=1` an invitation must be in front of the camera: this checks a virtual one (vivid).
    let camera = std::env::var_os("MSGR_CAMERA").is_some();
    if camera || !Path::new("/dev/video0").exists() {
        field.set_text("");
        app.click("join-camera");
        if camera {
            until("code from the camera", || field.text().starts_with("msgr:").then_some(()));
            app.gone("camera-view");
        } else {
            app.gone("camera-view");
            app.see(tr("The camera is unavailable"));
        }
    }
    app.shot("10-join");
    // Libadwaita 1.5 does not forget the field of a dialog that lay under another one, and writes into the freed dialog when
    // the field goes after it.
    drop(field);
    app.fill("join-link", &other_link);
    app.fill("join-name", "Вера");
    app.click("join-accept");
    app.gone("join-accept");
    assert_eq!(app.get::<gtk::Entry>("entry").text(), "", "the draft stayed with its contact");
    app.see("Вера");
    // What was typed and rubbed out by hand is not brought back by whoever presses Ctrl+Z later.
    let entry = app.get::<gtk::Entry>("entry");
    entry.insert_text("тайна", &mut 0);
    entry.delete_text(0, -1);
    app.select(None);
    app.select(Some(2));
    gtk::prelude::WidgetExt::activate_action(&entry.delegate().unwrap(), "text.undo", None)
        .unwrap();
    assert_eq!(entry.text(), "");
    drop(entry);
    app.select(Some(1));
    assert_eq!(app.get::<gtk::Entry>("entry").text(), "недописанное Борису");

    // Password: change, lock, wrong, right, words by password.
    app.action("win.password");
    app.fill("password-old", "верный пароль");
    app.fill("password-new", "новый пароль");
    app.fill("password-again", "новый пароль!");
    app.click("password-save");
    app.see(tr("Passwords do not match"));
    app.fill("password-again", "новый пароль");
    app.click("password-save");
    let save = app.find::<gtk::Button>("password-save");
    assert!(save.is_none_or(|b| !b.is_sensitive()), "a second press would do it again");
    app.no_dialog();
    app.see(tr("Password changed"));
    // Locked before the answer, they still hear which password is right now.
    app.action("win.password");
    for name in ["password-old", "password-new", "password-again"] {
        app.fill(name, "новый пароль");
    }
    app.click("password-save");
    app.action("win.lock");
    until("told at the entrance", || {
        app.start.place().filter(|place| place.label() == tr("Password changed")).map(drop)
    });
    app.fill("password", "новый пароль");
    app.click("submit");
    app.see("Борис Иванович");
    let again = app.notice();
    assert_eq!(again.as_deref(), Some(tr("Password changed")), "the entrance has one line for all");
    // Refused behind the lock: they must not believe that the new one is in force.
    app.action("win.password");
    for (name, text) in [("old", "неверный"), ("new", "другой пароль"), ("again", "другой пароль")]
    {
        app.fill(&format!("password-{name}"), text);
    }
    app.click("password-save");
    app.action("win.lock");
    until("refused", || app.news.borrow().borrow().first().copied());
    app.fill("password", "новый пароль");
    app.click("submit");
    until("inside", || app.client());
    let refused = app.notice();
    assert_eq!(refused.as_deref(), Some(tr("Wrong password")));
    let weak = Arc::downgrade(&client);
    drop(client);
    app.window.clipboard().set_text("ссылка");
    app.action("win.lock");
    assert!(app.window.clipboard().content().is_none(), "the link stayed in the clipboard");
    assert!(app.client().is_none());
    let left = walk(app.window.upcast_ref(), &mut |w| {
        w.downcast_ref::<gtk::Label>().is_some_and(|l| l.label().contains("Борис"))
    });
    assert!(left.is_none(), "the contact name stayed on the locked screen");
    assert!(weak.strong_count() > 0, "nothing receives behind the lock");
    until("notifications from the previous screen are gone", || {
        let toast = |w: &gtk::Widget| w.css_name() == "toast" && w.is_mapped();
        walk(app.window.upcast_ref(), &mut |w| toast(w)).is_none().then_some(())
    });
    app.shot("7-locked");
    app.fill("password", "верный пароль");
    app.click("submit");
    app.see(tr("Wrong password"));
    let unlock = || {
        app.fill("password", "новый пароль");
        app.click("submit");
        app.see("Борис Иванович");
    };
    unlock();
    app.select(Some(1));
    assert_eq!(app.get::<gtk::Entry>("entry").text(), "недописанное Борису");
    app.fill("entry", "");

    // Settings are saved; the window locks itself: on inactivity, with the screen and through logind.
    app.action("win.settings");
    app.shot("11-settings");
    app.get::<adw::ComboRow>("settings-notify").set_selected(3);
    let window = app.window.visible_dialog().and_downcast::<adw::PreferencesDialog>().unwrap();
    window.set_visible_page_name("about");
    app.shot("11-about");
    window.set_visible_page_name("security");
    drop(window);
    app.get::<adw::ComboRow>("settings-after").set_selected(2);
    assert!(CONCEALED.load(Ordering::Relaxed), "hidden from screenshots without being asked");
    app.get::<adw::SwitchRow>("settings-concealed").set_active(false);
    assert!(!CONCEALED.load(Ordering::Relaxed));
    app.close();
    let saved = settings::Settings::load(&app.config.settings);
    assert_eq!((saved.lock_after, saved.lock_with_screen, saved.notify), (5, true, 3));
    assert!(!saved.concealed);
    let locked = |why: &str| until(why, || app.client().is_none().then_some(()));
    app.touched.set(guard::uptime() - 299);
    locked("lock on idle");
    unlock();
    let screen = |on: bool| {
        let (path, name) = ("/org/gnome/ScreenSaver", "org.gnome.ScreenSaver");
        let on = (on,).to_variant();
        session_bus.emit_signal(None, path, name, "ActiveChanged", Some(&on)).unwrap();
    };
    screen(false);
    app.pause(200);
    assert!(app.client().is_some(), "an unlocked screen locks nothing");
    screen(true);
    locked("lock with the screen");
    // The screen is locked before the password has been checked: nothing may open behind it.
    app.fill("password", "новый пароль");
    app.click("submit");
    screen(true);
    until("typed words are gone", || {
        app.get::<adw::PasswordEntryRow>("password").text().is_empty().then_some(())
    });
    until("the login is over", || app.get::<gtk::Button>("submit").is_sensitive().then_some(()));
    assert!(app.client().is_none(), "it opened on a locked screen");
    unlock();
    LOCKED.store(true, Ordering::Relaxed);
    locked("lock with a screen that says nothing itself");
    LOCKED.store(false, Ordering::Relaxed);
    unlock();
    let system_bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).unwrap();
    own_name(&system_bus, "org.freedesktop.login1");
    let (path, name) = ("/org/freedesktop/login1/session/_31", "org.freedesktop.login1.Session");
    // The same computer serves another person too, and it is their session that is being locked.
    let info = r#"<node><interface name="org.freedesktop.login1.Session">
        <property name="User" type="(uo)" access="read"/></interface></node>"#;
    let info = gio::DBusNodeInfo::for_xml(info).unwrap().lookup_interface(name).unwrap();
    let stranger = "/org/freedesktop/login1/session/_32";
    let user = |_, _: Option<&str>, _: &str, _: &str, _: &str| {
        let path = glib::variant::ObjectPath::try_from("/org/freedesktop/login1/user/_7").unwrap();
        (u32::MAX - 7, path).to_variant()
    };
    system_bus.register_object(stranger, &info).property(user).build().unwrap();
    system_bus.emit_signal(None, stranger, name, "Lock", None).unwrap();
    app.pause(500);
    assert!(app.client().is_some(), "another person's session is not ours");
    system_bus.emit_signal(None, path, name, "Lock", None).unwrap();
    locked("lock by logind");
    unlock();
    app.action("win.words");
    app.fill("confirm-password", "новый пароль");
    app.click("confirm-ok");
    app.click("words-done");
    app.gone("words-done");
    // The question is closed before the answer: nobody expects the words on the screen any more.
    app.action("win.words");
    app.fill("confirm-password", "новый пароль");
    app.click("confirm-ok");
    app.close();
    app.pause(1500);
    assert!(app.find::<gtk::Widget>("words-done").is_none());

    // Work that finishes after locking shows nothing.
    app.background(
        || std::thread::sleep(Duration::from_millis(200)),
        |app, ()| app.toast("поздно"),
    );
    app.action("win.lock");
    app.pause(500);
    assert_eq!(
        app.get::<gtk::Label>("notice").label(),
        "",
        "the result of the work is seen on the login screen"
    );
    unlock();
    // But what has not gone they have to know of.
    app.sends(
        || {
            std::thread::sleep(Duration::from_millis(200));
            Err::<(), _>(())
        },
        |_, _| panic!("the chat is not there any more"),
    );
    app.action("win.lock");
    app.pause(500);
    assert_eq!(app.get::<gtk::Label>("notice").label(), "");
    unlock();
    let said = app.notice();
    let lost = tr("Something could not be sent while the window was locked");
    assert_eq!(said.as_deref(), Some(lost));

    // Removing a contact.
    app.get::<gtk::ListBoxRow>("contact-1").emit_activate();
    app.see("Хорошо <b>&amp;</b> быстро");
    // The window is narrow: the list is behind the chat.
    app.split.set_show_content(false);
    app.deed(1, "delete");
    let delete = until("delete button", || {
        walk(app.window.upcast_ref(), &mut |w| {
            let button = w.downcast_ref::<gtk::Button>();
            button.and_then(|b| b.label()).as_deref() == Some(tr("Delete")) && w.is_mapped()
        })
    });
    delete.downcast::<gtk::Button>().unwrap().emit_clicked();
    app.gone("contact-1");
    app.window.close();
    friend_task.abort();
    forgotten(app, "long talk");

    // Recovery from words gives the same identity.
    let app = App::open(&program, config("restored.db"));
    let first = app.settings.borrow().language;
    let other = if first == "ru" { "en" } else { "ru" };
    app.see(slogan());
    // A database lies where the settings should: the window stays, or the reason would go with it.
    let settings = app.config.settings.clone();
    let kept = std::fs::read(&settings).unwrap();
    std::fs::write(&settings, b"redb").unwrap();
    assert!(app.switch_language(other).is_none() && app.settings.borrow().language == first);
    app.see(tr("The settings were not saved"));
    std::fs::write(&settings, kept).unwrap();
    let next = app.switch_language(other).unwrap();
    next.see(slogan());
    forgotten(app, "first language");
    let app = next.switch_language(first).unwrap();
    forgotten(next, "second language");
    app.click("hello-words");
    app.see(consent());
    app.shot("1-restore");
    app.click("switch");
    app.click("hello-words");
    app.fill("words", "не те слова");
    app.fill("password", "третий пароль");
    app.fill("again", "третий пароль");
    app.click("submit");
    app.see(tr("Not recognized"));
    app.fill("words", &words);
    app.click("submit");
    until("login", || app.client());
    assert_eq!(*app.client().unwrap().words("третий пароль").unwrap(), *words);
    // Nobody yet: in words, and in the narrow column as a tumbleweed.
    app.see(tr("Nobody yet. Invite your first contact"));
    assert!(app.find::<gtk::Widget>("tumbleweed").is_none());
    app.action("win.fold");
    let weed = app.get::<gtk::DrawingArea>("tumbleweed");
    until("the narrow column", || (app.contacts.page.width() < 100).then_some(()));
    assert!(weed.width() > 40 && weed.width() <= app.contacts.page.width());
    assert_eq!(weed.tooltip_text().as_deref(), Some(tr("Nobody yet. Invite your first contact")));
    app.shot("1-tumbleweed");
    drop(weed);
    app.action("win.fold");
    app.gone("tumbleweed");
    app.window.close();
    until("closing", || program.active_window().is_none().then_some(()));

    // Forgotten password: the old database is set aside, and the words bring the identity back.
    let app = App::open(&program, config("restored.db"));
    app.click("switch");
    let again = until("start over", || {
        walk(app.window.upcast_ref(), &mut |w| {
            let button = w.downcast_ref::<gtk::Button>();
            button.and_then(|b| b.label()).as_deref() == Some(tr("Keep the old database"))
        })
    });
    again.downcast::<gtk::Button>().unwrap().emit_clicked();
    // Until there is a new database the old one stays in place: the password may still be remembered.
    let old = dir.join("home/restored.db.old1");
    app.fill("words", "не те слова");
    app.fill("password", "четвёртый пароль");
    app.fill("again", "четвёртый пароль");
    app.click("submit");
    app.see(tr("Not recognized"));
    assert!(app.config.db.exists() && !old.exists());
    app.fill("words", &words);
    app.click("submit");
    until("login", || app.client());
    assert!(app.config.db.exists() && old.exists());

    // The duress password: set it, remove it, set it again and give it instead of the real one.
    let duress = |button: &str| {
        app.action("win.duress");
        app.fill("duress-real", "четвёртый пароль");
        app.fill("duress-new", "под принуждением");
        app.fill("duress-again", "под принуждением");
        app.shot("14-duress");
        app.click(button);
        app.gone(button);
        app.client().unwrap().has_duress().unwrap()
    };
    assert!(duress("duress-save") && !duress("duress-off") && duress("duress-save"));
    // Locked before the answer: whoever stands at the entrance must not read that there is one.
    app.action("win.duress");
    app.fill("duress-real", "четвёртый пароль");
    app.fill("duress-new", "под принуждением");
    app.fill("duress-again", "под принуждением");
    app.click("duress-save");
    app.action("win.lock");
    let done = until("it is set", || app.news.borrow().borrow().first().copied());
    assert_eq!(app.start.place().unwrap().label(), "", "the entrance tells of it");
    app.fill("password", "четвёртый пароль");
    app.click("submit");
    until("inside", || app.client());
    assert_eq!(app.notice().as_deref(), Some(done));
    app.action("win.words");
    app.fill("confirm-password", "под принуждением");
    app.click("confirm-ok");
    until("closed", || app.client().is_none().then_some(()));
    app.see(tr("Wrong password"));
    assert!(!old.exists(), "the postponed database remained");
    mistake_of_another(&app, "не тот пароль");
    app.fill("password", "под принуждением");
    app.click("submit");
    until("login", || app.client());
    assert_ne!(*app.client().unwrap().words("под принуждением").unwrap(), *words);
    // The same with the window locked before the answer: what has been erased does not go on behind the lock.
    let mut now = "под принуждением";
    for (page, next) in [("words", "снова под принуждением"), ("password", "и ещё раз под ним")]
    {
        app.client().unwrap().set_duress(now, Some(next)).unwrap();
        app.action(&format!("win.{page}"));
        if page == "words" {
            app.fill("confirm-password", next);
            app.click("confirm-ok");
        } else {
            ["old", "new", "again"].iter().for_each(|n| app.fill(&format!("password-{n}"), next));
            app.click("password-save");
        }
        app.action("win.lock");
        until("the erased one is gone", || app.resident().is_none().then_some(()));
        app.fill("password", next);
        app.click("submit");
        until("login", || app.client());
        now = next;
    }
    // Given at the lock itself it goes on there, and what was asked for before is about nobody any more.
    let client = app.client().unwrap();
    client.set_duress(now, Some("последний под ним")).unwrap();
    app.action("win.lock");
    app.try_cover(Zeroizing::new("не тот пароль".into()));
    // That mistake is found before the erasing, and nobody hears of it until after.
    app.pause(1);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(client.check_screen("последний под ним").is_err());
    assert!(app.forget_erased() && app.resident().is_some());
    drop(client);
    until("the erased one is gone", || app.resident().is_none().then_some(()));
    assert!(!app.start.is_busy());
    app.window.close();
}
