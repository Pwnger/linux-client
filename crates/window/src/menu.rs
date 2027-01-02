//! Menus with an icon before every line: the ones GTK makes of a model show only words.

use adw::prelude::*;
use gtk::accessible::Property;

use crate::signs;

/// The action, the icon and the words of a line.
pub type Choice<'a> = (&'a str, &'a str, &'a str);

/// An empty menu that opens at the place it is pointed to.
pub fn choices() -> gtk::Popover {
    let menu = gtk::Popover::builder().has_arrow(false).halign(gtk::Align::Start);
    menu.css_classes(["menu", "choices"]).accessible_role(gtk::AccessibleRole::Menu).build()
}

pub fn offer(menu: &gtk::Popover, all: &[Choice]) {
    // With the line that has the keyboard gone from an open one, GTK would carry the chat to its first letter.
    menu.popdown();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for (action, icon, words) in all {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        line.append(&signs::picture(icon));
        line.append(&gtk::Label::builder().label(*words).xalign(0.0).hexpand(true).build());
        let button = gtk::Button::builder().name(*action).child(&line).css_classes(["flat"]);
        let button = button.accessible_role(gtk::AccessibleRole::MenuItem).build();
        button.update_property(&[Property::Label(words)]);
        if ["letter.erase", "chat.delete"].contains(action) {
            button.add_css_class("error");
        }
        let (menu, action) = (menu.downgrade(), (*action).to_owned());
        button.connect_clicked(move |button| {
            // First: whatever it opens keeps the keyboard then.
            menu.upgrade().iter().for_each(PopoverExt::popdown);
            // It says no only if there is no such action, and then there is nothing to do.
            let _ = button.activate_action(&action, None);
        });
        column.append(&button);
    }
    menu.set_child(Some(&column));
}

pub fn choices_button(icon: &str, label: &str, all: &[Choice]) -> gtk::MenuButton {
    let menu = choices();
    offer(&menu, all);
    menu.set_halign(gtk::Align::Fill);
    let button = gtk::MenuButton::builder().icon_name(icon).tooltip_text(label).popover(&menu);
    let button = button.build();
    button.update_property(&[Property::Label(label)]);
    button
}
