//! The connection: its state, the Tor log and "Reconnect".

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use msgr_core::client::Status;
use msgr_net::net::State;

use crate::dialogs::{dialog, main_button, note, shown};
use crate::tr::{fill, tr};
use crate::{App, icon_button};

/// The button in the corner: the icon spins while the connection is being looked for.
pub struct Corner {
    pub button: gtk::Button,
    icon: gtk::Image,
    busy: gtk::Spinner,
    face: gtk::Stack,
}

/// The open connection dialog.
pub struct Link {
    state: gtk::Label,
    done: gtk::ProgressBar,
    log: gtk::TextBuffer,
}

impl Corner {
    pub fn new() -> Self {
        let button = icon_button("connection", "network-offline-symbolic", tr("Connection"));
        button.set_action_name(Some("win.connection"));
        let icon = gtk::Image::from_icon_name("network-offline-symbolic");
        let busy = gtk::Spinner::new();
        let face = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade);
        let face = face.build();
        face.add_child(&icon);
        face.add_child(&busy);
        button.set_child(Some(&face));
        Self { button, icon, busy, face }
    }

    pub fn show(&self, s: &Status, text: &str) {
        let online = s.net == State::Ready || s.carried;
        let seeking = matches!(s.net, State::Starting(_)) && !s.carried;
        let icon =
            if online { "network-transmit-receive-symbolic" } else { "network-offline-symbolic" };
        self.icon.set_icon_name(Some(icon));
        self.busy.set_spinning(seeking);
        let face: &gtk::Widget =
            if seeking { self.busy.upcast_ref() } else { self.icon.upcast_ref() };
        self.face.set_visible_child(face);
        self.button.set_tooltip_text(Some(text));
    }
}

fn ready() -> &'static str {
    tr("Online through Tor")
}

/// There is a connection and nothing to add to that.
pub fn online(s: &Status, text: &str) -> bool {
    s.net == State::Ready && text == ready()
}

/// The state of the connection in words.
pub fn words(s: &Status) -> String {
    let mut text = match s.net {
        State::Ready => ready().to_owned(),
        _ if s.carried => tr("Through people nearby, slow").into(),
        State::Starting(done) => {
            fill(tr("Connecting to Tor: {percent} %"), &[("percent", &done.to_string())])
        }
        State::Offline => tr("No internet, waiting for it").into(),
        State::Blocked | State::Off => tr("No connection").into(),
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

impl App {
    pub(crate) fn ask_connection(self: &Rc<Self>) {
        let (dialog, body) = dialog("connection-page", tr("Connection"));
        let state = gtk::Label::builder().wrap(true).css_classes(["title-3"]).build();
        let done = gtk::ProgressBar::new();
        let again = main_button(&dialog, "reconnect", tr("Reconnect"));
        let settings = gtk::Button::builder()
            .name("connection-network")
            .label(tr("Bridges, mailbox and countries…"))
            .halign(gtk::Align::Center)
            .action_name("win.network")
            .build();
        let view = gtk::TextView::builder()
            .name("journal")
            .editable(false)
            .cursor_visible(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(8)
            .right_margin(8)
            .build();
        let label = tr("Tor log");
        view.update_property(&[gtk::accessible::Property::Label(label)]);
        let log = gtk::ScrolledWindow::builder().child(&view).min_content_height(220).build();
        log.add_css_class("card");
        body.append(&state);
        body.append(&done);
        body.append(&again);
        body.append(&settings);
        body.append(&log);
        body.append(&note(tr(
            "The log lives in memory only and is gone once you lock the app. It holds no addresses \
             or names. When the network changes, the app reconnects by itself.",
        )));
        self.link.replace(Some(Link { state, done, log: view.buffer() }));
        self.show_link_page();
        let app = self.clone();
        again.connect_clicked(move |_| {
            if let Some(client) = app.client() {
                client.reconnect();
            }
        });
        let window = dialog.clone();
        settings.connect_clicked(move |_| {
            window.close();
        });
        let app = Rc::downgrade(self);
        dialog.connect_closed(move |_| {
            if let Some(app) = app.upgrade() {
                app.link.take();
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Updates the open connection dialog: newest on top.
    pub(crate) fn show_link_page(&self) {
        let (Some(client), link) = (self.client(), self.link.borrow()) else { return };
        let Some(link) = link.as_ref() else { return };
        let s = client.status();
        link.state.set_label(&words(&s));
        link.done.set_fraction(match s.net {
            State::Ready => 1.0,
            State::Starting(done) => f64::from(done) / 100.0,
            State::Off | State::Blocked | State::Offline => 0.0,
        });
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
