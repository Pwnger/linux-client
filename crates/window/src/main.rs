//! The Linux client. The optional argument is the database file: with it windows do not get in each other's way,
//! and the settings lie beside it.

use std::path::Path;

use gtk::prelude::*;
use msgr_core::client::Options;
use rustix::process::{Resource, Rlimit, setrlimit};

fn main() -> Result<gtk::glib::ExitCode, std::io::Error> {
    // A crash must not leave a memory dump with keys on the disk.
    setrlimit(Resource::Core, Rlimit { current: Some(0), maximum: Some(0) })?;
    let runtime = tokio::runtime::Runtime::new()?;
    let own = std::env::args_os().nth(1);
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
    Ok(msgr_gtk::application(config).run_with_args::<&str>(&[]))
}
