//! The connection: its state in words, and its page in the settings with the Tor log.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use msgr_core::client::Status;
use msgr_net::net::State;

use crate::App;
use crate::dialogs::shown;
use crate::prefs::leads;
use crate::signs::Beacon;
use crate::tr::{fill, tr};

/// The open connection page.
pub struct Link {
    pub state: gtk::Label,
    beacon: Beacon,
    log: gtk::TextBuffer,
}

/// Tor is there: outside the settings nothing speaks of it any more.
pub fn online(s: &Status) -> bool {
    s.net == State::Ready
}

/// In two or three words, for the sign over the list of chats.
pub fn short(s: &Status) -> &'static str {
    match s.net {
        State::Ready => tr("Online through Tor"),
        _ if s.carried => tr("Through people nearby, slow"),
        State::Starting(_) => tr("Connecting…"),
        State::Offline => tr("No internet"),
        State::Blocked | State::Off => tr("No connection"),
    }
}

/// The state of the connection with everything there is to say.
pub fn words(s: &Status) -> String {
    let mut text = match s.net {
        State::Starting(done) if !s.carried => {
            fill(tr("Connecting to Tor: {percent} %"), &[("percent", &done.to_string())])
        }
        State::Offline if !s.carried => tr("No internet, waiting for it").into(),
        _ => short(s).to_owned(),
    };
    if s.mailbox == Some(false) {
        text += " · ";
        text += tr("the mailbox does not answer");
    }
    if s.offline {
        text += " · ";
        text += &fill(tr("nearby: {count}"), &[("count", &s.nearby.to_string())]);
    }
    if s.waiting > 0 {
        text += " · ";
        let count = s.waiting.to_string();
        text += &fill(tr("waiting to send: {count}"), &[("count", &count)]);
    }
    text
}

/// How much of the way to Tor is behind, while it is being looked for.
pub fn seeking(s: &Status) -> Option<f64> {
    match s.net {
        State::Starting(done) if !s.carried => Some(f64::from(done) / 100.0),
        _ => None,
    }
}

impl App {
    /// The page lives as long as the settings are open.
    pub(crate) fn link_page(self: &Rc<Self>, page: &adw::PreferencesPage) {
        let beacon = Beacon::new(112);
        let state = gtk::Label::builder().name("link-state").wrap(true).css_classes(["title-3"]);
        let state = state.justify(gtk::Justification::Center);
        let state = state.accessible_role(gtk::AccessibleRole::Status).build();
        let again = gtk::Button::builder().name("reconnect").label(tr("Reconnect"));
        let again = again.halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]);
        let again = again.build();
        let act = self.act(|app| app.client().iter().for_each(|client| client.reconnect()));
        again.connect_clicked(move |_| act());
        let top = gtk::Box::new(gtk::Orientation::Vertical, 14);
        top.append(&beacon.area);
        top.append(&state);
        top.append(&again);
        let group = adw::PreferencesGroup::new();
        group.add(&top);
        page.add(&group);

        let ways = adw::PreferencesGroup::new();
        for (action, icon, title) in [
            ("win.network", "network-server-symbolic", tr("Bridges, mailbox and countries…")),
            ("win.offline", "network-wireless-symbolic", tr("Without internet…")),
        ] {
            ways.add(&leads(action, icon, title));
        }
        page.add(&ways);

        let label = tr("Tor log");
        let view = gtk::TextView::builder().name("journal").editable(false).cursor_visible(false);
        let view = view.wrap_mode(gtk::WrapMode::WordChar).top_margin(8).bottom_margin(8);
        let view = view.left_margin(8).right_margin(8).build();
        view.update_property(&[gtk::accessible::Property::Label(label)]);
        let log = gtk::ScrolledWindow::builder().child(&view).min_content_height(200);
        let log = log.css_classes(["card"]).overflow(gtk::Overflow::Hidden).build();
        let about = tr(
            "The log lives in memory only and is gone once you lock the app. It holds no addresses \
             or names. When the network changes, the app reconnects by itself.",
        );
        let group = adw::PreferencesGroup::builder().title(label).description(about).build();
        group.add(&log);
        page.add(&group);
        self.link.replace(Some(Link { state, beacon, log: view.buffer() }));
        self.show_link_page();
    }

    /// Updates the open page: newest on top.
    pub(crate) fn show_link_page(&self) {
        let (Some(client), link) = (self.client(), self.link.borrow()) else { return };
        let Some(link) = link.as_ref() else { return };
        let s = client.status();
        link.state.set_label(&words(&s));
        link.beacon.show(seeking(&s), online(&s));
        let time = |ms: u64| {
            let at = glib::DateTime::from_unix_local((ms / 1000).try_into().unwrap_or_default());
            at.and_then(|t| t.format("%H:%M:%S")).unwrap_or_default()
        };
        let lines = client.journal().into_iter().rev();
        let lines: Vec<String> =
            lines.map(|(ms, step)| format!("{}  {}", time(ms), tr(step.text()))).collect();
        let lines = lines.join("\n");
        // Unchanged text is not replaced: that would lose the selection.
        if shown(&link.log) != lines {
            link.log.set_text(&lines);
        }
    }
}
