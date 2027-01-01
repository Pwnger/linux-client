//! The Linux client. The optional argument is the database file: with it windows do not get in each other's way,
//! and the settings lie beside it.

use std::path::Path;

use gtk::gio;
use gtk::prelude::*;
use msgr_core::client::Options;

/// The portals of the desktop, which choose files for us, look into a program at its first call and then know it for as long
/// as it is connected. Once closed to others it could not be looked into, and they would refuse it. Each of the two is a
/// service of its own, and what they answer does not matter.
fn introduce() {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    let look = ("org.freedesktop.appearance", "color-scheme").to_variant();
    let calls = [
        ("Desktop", "/org/freedesktop/portal/desktop", "Settings", "Read", look),
        (
            "Documents",
            "/org/freedesktop/portal/documents",
            "Documents",
            "List",
            ("-",).to_variant(),
        ),
    ];
    for (service, path, interface, method, arguments) in calls {
        let [service, interface] =
            [service, interface].map(|name| format!("org.freedesktop.portal.{name}"));
        let _ = bus.call_sync(
            Some(&service),
            path,
            &interface,
            method,
            Some(&arguments),
            None,
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
        );
    }
}

fn main() -> Result<gtk::glib::ExitCode, std::io::Error> {
    let runtime = tokio::runtime::Runtime::new()?;
    let own = msgr_gtk::given();
    let config = msgr_gtk::Config {
        single: own.is_none(),
        settings: own.as_deref().map_or_else(
            || gtk::glib::user_config_dir().join("pwnger/settings.ini"),
            |db| Path::new(db).with_added_extension("ini"),
        ),
        db: own.map_or_else(|| gtk::glib::user_data_dir().join("pwnger/pwnger.db"), Into::into),
        options: Options { nameless: msgr_words::nameless, ..Options::default() },
        runtime: runtime.handle().clone(),
        locked: || false,
        conceal: None,
        finger: Some(msgr_gtk::finger::FPRINTD),
    };
    let app = msgr_gtk::application(config);
    // GTK has started by then, and there is no window for a password yet.
    app.connect_startup(|_| {
        introduce();
        msgr_guard::harden();
    });
    Ok(app.run_with_args::<&str>(&[]))
}
