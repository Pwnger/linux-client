//! Channels: the owner writes, everyone who has the link reads.

use std::rc::Rc;

use adw::prelude::*;
use msgr_core::channels::ChannelView;

use crate::App;
use crate::dialogs::{dialog, main_button, note, rows};
use crate::tr::tr;

/// Until at least one post has been read, we do not know the name.
pub fn title(c: &ChannelView) -> &str {
    if c.name.is_empty() { tr("Channel") } else { &c.name }
}

pub fn standing(c: &ChannelView) -> &'static str {
    if c.broken {
        tr("Reading has stopped")
    } else if c.mine {
        tr("Your channel")
    } else if c.name.is_empty() {
        tr("Looking for the owner")
    } else if c.online {
        tr("You read this channel")
    } else {
        tr("No connection to the owner")
    }
}

/// What a reader sees instead of the input field.
pub fn silence(c: &ChannelView) -> &'static str {
    if c.broken {
        tr("The channel does not continue what you have already read: the owner restored an old \
             copy or shows different things to different people. New posts are not loaded. Ask the \
             owner what happened. To start over, delete the channel and open the link again.")
    } else {
        tr("Only the owner of the channel can write here")
    }
}

impl App {
    /// The channel of the open chat.
    pub(crate) fn channel(&self) -> Option<ChannelView> {
        let id = self.current.get()?;
        self.client()?.channels().ok()?.into_iter().find(|c| c.id == id)
    }

    /// Nobody complains of themselves.
    pub(crate) fn own_channel(&self, id: u32) -> bool {
        let all = self.client().and_then(|client| client.channels().ok()).unwrap_or_default();
        all.iter().any(|c| c.id == id && c.mine)
    }

    /// The owner decides whether the readers may react.
    pub(crate) fn reaction_choice(self: &Rc<Self>, id: u32) -> adw::SwitchRow {
        let row = adw::SwitchRow::builder().name("channel-reactions").use_markup(false);
        let row = row.title(tr("Let readers react"));
        let row = row.subtitle(tr("Nobody sees who it was, not even you")).build();
        row.set_active(self.channel().is_some_and(|c| c.reactions));
        row.add_prefix(&gtk::Image::from_icon_name("face-smile-symbolic"));
        self.obey(&row, move |client, on| client.set_channel_reactions(id, on));
        row
    }

    pub(crate) fn ask_channel(self: &Rc<Self>) {
        let (dialog, body) = dialog("channel", tr("New channel"));
        body.append(&note(tr(
            "Only you can write, and only from this device; everyone with the link can read. This \
             device hands out the posts itself: while the program is closed, new readers get \
             nothing.",
        )));
        if self.client().and_then(|c| c.addresses().ok()).is_some_and(|(_, direct)| !direct) {
            body.append(&note(tr(
                "You turned your own service off for letters. The program will keep one for the \
                 channel.",
            )));
        }
        let name = adw::EntryRow::builder().name("channel-name");
        let name = name.title(tr("Title")).build();
        let create = main_button(&dialog, "channel-create", tr("Create"));
        body.append(&rows(&[&name]));
        body.append(&create);
        let (app, window) = (self.clone(), dialog.clone());
        create.connect_clicked(move |_| {
            let Some(client) = app.client().filter(|_| app.named(&name)) else { return };
            if let Some(id) = app.check(client.create_channel(&name.text())) {
                window.close();
                app.select(Some(id));
                // The draft of the chat before it could not be saved: that one is open still.
                if app.current.get() == Some(id) {
                    app.show_link();
                }
            }
        });
        dialog.present(Some(&self.window));
    }

    pub(crate) fn show_link(self: &Rc<Self>) {
        let Some(c) = self.channel() else { return };
        let about = tr(
            "Whoever gets this link can read the channel and pass the link on. It cannot be revoked.",
        );
        self.show_code_for(tr("Channel link"), about, &c.link, None);
    }
}
