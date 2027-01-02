//! When to lock by ourselves: inactivity, a locked screen, the computer going to sleep.

use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
#[cfg(target_os = "linux")]
use gtk::gio;
use gtk::{gdk, glib};

use crate::App;
use crate::audio::Recorder;

/// Seconds since the computer was started, including time asleep.
pub fn uptime() -> i64 {
    #[cfg(target_os = "linux")]
    let time = rustix::time::clock_gettime(rustix::time::ClockId::Boottime).tv_sec;
    #[cfg(target_os = "macos")]
    let time = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic).tv_sec;
    // Only differences matter, and on Windows this clock goes on in sleep.
    #[cfg(windows)]
    let time = {
        static START: std::sync::LazyLock<std::time::Instant> =
            std::sync::LazyLock::new(std::time::Instant::now);
        START.elapsed().as_secs().cast_signed()
    };
    time
}

impl App {
    pub(crate) fn guard(self: &Rc<Self>) {
        let input = gtk::EventControllerLegacy::new();
        input.set_propagation_phase(gtk::PropagationPhase::Capture);
        // Dialogs keep their events to themselves since GTK 4.18, and whoever types there is not away.
        input.set_propagation_limit(gtk::PropagationLimit::None);
        let app = Rc::downgrade(self);
        input.connect_event(move |_, event| {
            if let Some(app) = app.upgrade() {
                app.touched.set(uptime());
                // Whoever takes the mouse does not need the frame of the keyboard. GTK hides it after three seconds, but on
                // macOS never: a pressed letter would stay framed.
                if matches!(
                    event.event_type(),
                    gdk::EventType::ButtonPress | gdk::EventType::TouchBegin
                ) {
                    app.window.set_focus_visible(false);
                }
            }
            glib::Propagation::Proceed
        });
        self.window.add_controller(input);

        // Before the first frame.
        let app = Rc::downgrade(self);
        self.window.connect_realize(move |_| {
            if let Some(app) = app.upgrade() {
                app.conceal();
            }
        });

        // From now on it counts the time of sleep.
        (self.config.locked)();
        let app = Rc::downgrade(self);
        let (mut was, mut last) = (false, uptime());
        glib::timeout_add_local(Duration::from_secs(2), move || {
            let Some(app) = app.upgrade() else { return glib::ControlFlow::Break };
            // Its window is closed, and only some work still holds it: the next window has its own settings.
            if app.alive.borrow().is_none() {
                return glib::ControlFlow::Break;
            }
            // Without D-Bus we look ourselves, and a pause this long was sleep.
            let slept = !cfg!(target_os = "linux") && uptime() - last > 30;
            let now = (app.config.locked)();
            last = uptime();
            if slept || now && !was {
                app.screen_locked();
            }
            was = now;
            // Menus are windows of their own, and new ones come.
            app.conceal();
            // While a person is speaking or listening, they do not touch the mouse.
            let speaks = app.recorder.borrow().as_ref().is_some_and(Recorder::live);
            if speaks || app.player.borrow().is_some() {
                app.touched.set(uptime());
            }
            if !app.window.is_active() && app.choosing.get().is_some() {
                app.veil();
            }
            let limit = i64::from(app.settings.borrow().lock_after) * 60;
            if limit > 0 && app.client().is_some() && uptime() - app.touched.get() >= limit {
                app.lock();
            }
            glib::ControlFlow::Continue
        });

        // Minimised or covered: a one-time photo does not wait for whoever comes back.
        let app = Rc::downgrade(self);
        self.window.connect_suspended_notify(move |window| {
            let Some(app) = app.upgrade() else { return };
            app.attend();
            if window.is_suspended() {
                app.aside();
            }
        });
        let attend = self.act(|app| app.attend());
        self.window.connect_visible_notify(move |_| attend());

        // Every desktop has its own interface name, but the signal is the same.
        #[cfg(target_os = "linux")]
        {
            self.lock_on(gio::BusType::Session, None, "ActiveChanged");
            let login = Some("org.freedesktop.login1");
            self.lock_on(gio::BusType::System, login, "PrepareForSleep");
            self.lock_on(gio::BusType::System, login, "Lock");
        }
    }

    /// Such a dialog is open. Another one may lie over it.
    pub(crate) fn holds(&self, name: &str) -> bool {
        self.window.dialogs().iter::<adw::Dialog>().flatten().any(|d| d.widget_name() == name)
    }

    /// What is for one viewing never gets into a screenshot, whatever the setting says.
    pub(crate) fn conceal(&self) {
        if let Some(conceal) = self.config.conceal {
            conceal(self.holds("once") || self.settings.borrow().concealed);
        }
    }

    fn screen_locked(self: &Rc<Self>) {
        if !self.settings.borrow().lock_with_screen {
            return;
        }
        if self.client().is_some() {
            self.lock();
        } else {
            self.leave_start();
        }
    }

    /// shortcut: sleep is not delayed, the keys are wiped within fractions of a second; if that is not
    /// enough, logind's `Inhibit` is needed.
    #[cfg(target_os = "linux")]
    fn lock_on(
        self: &Rc<Self>,
        bus: gio::BusType,
        sender: Option<&'static str>,
        signal: &'static str,
    ) {
        let app = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // Without D-Bus, locking on inactivity remains.
            let Ok(bus) = gio::bus_get_future(bus).await else { return };
            let Some(this) = app.upgrade() else { return };
            let flags = gio::DBusSignalFlags::NONE;
            let lock = move |signal: gio::DBusSignalRef<'_>| {
                let (Some(app), args) = (app.upgrade(), signal.parameters) else { return };
                // `false` means the screen was unlocked; `Lock` has no value.
                let on = args.n_children() == 0 || args.child_value(0).get() == Some(true);
                if !on {
                    return;
                }
                if signal.signal_name != "Lock" {
                    return app.screen_locked();
                }
                // It tells about a login session, and another person may have one on this computer.
                let (bus, app) = (signal.connection.clone(), Rc::downgrade(&app));
                let (path, login) = (signal.object_path.to_owned(), signal.sender_name.to_owned());
                glib::spawn_future_local(async move {
                    let of = owner(&bus, &login, &path).await;
                    if of.is_none_or(|of| of == rustix::process::getuid().as_raw()) {
                        app.upgrade().iter().for_each(|app| app.screen_locked());
                    }
                });
            };
            let watch =
                bus.subscribe_to_signal(sender, None, Some(signal), None, None, flags, lock);
            this.watching.borrow_mut().push(watch);
        });
    }
}

/// Whose login session it is, if that can be found out.
#[cfg(target_os = "linux")]
async fn owner(bus: &gio::DBusConnection, login: &str, session: &str) -> Option<u32> {
    let ask = ("org.freedesktop.login1.Session", "User").to_variant();
    let (flags, wait) = (gio::DBusCallFlags::NONE, 1000);
    let properties = "org.freedesktop.DBus.Properties";
    let call =
        bus.call_future(Some(login), session, properties, "Get", Some(&ask), None, flags, wait);
    let (user,): (glib::Variant,) = call.await.ok()?.get()?;
    Some(user.get::<(u32, glib::variant::ObjectPath)>()?.0)
}
