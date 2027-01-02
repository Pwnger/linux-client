//! Several accounts on one computer. Each has a database and a password of its own, and nothing connects them but the
//! folder they lie in.
//! shortcut: one is open at a time, and the others receive nothing meanwhile; opening several needs a window that holds them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::gio;

use crate::menu::{Choice, choices, offer};
use crate::tr::tr;
use crate::{App, News};

const MOST: u32 = 9999;

/// The database of a profile. The first one keeps the name that the program was started with.
pub(crate) fn place(first: &Path, number: u32) -> PathBuf {
    let (Some(stem), 2..) = (first.file_stem(), number) else { return first.into() };
    let mut name = stem.to_owned();
    name.push(number.to_string());
    first.with_file_name(name).with_added_extension(first.extension().unwrap_or_default())
}

/// The profiles that have a database, in order.
pub(crate) fn all(first: &Path) -> Vec<u32> {
    // A name without a folder is one in the current folder.
    let dir = first.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let near = dir.read_dir().ok().into_iter().flatten().flatten();
    let number = |file: PathBuf| {
        // The name given at the start need not be text, only the number behind it.
        let stem = file.file_stem()?.as_encoded_bytes();
        let stem = stem.strip_prefix(first.file_stem()?.as_encoded_bytes())?;
        let stem = std::str::from_utf8(stem).ok()?;
        let number = if stem.is_empty() { 1 } else { stem.parse().ok()? };
        // "02" and "+2" name nobody.
        ((1..=MOST).contains(&number) && place(first, number).file_name() == file.file_name())
            .then_some(number)
    };
    let mut all: Vec<_> = near.filter_map(|file| number(file.file_name().into())).collect();
    all.sort_unstable();
    all
}

fn free(taken: &[u32]) -> Option<u32> {
    (1..=MOST).find(|number| !taken.contains(number))
}

pub(crate) fn title(number: u32) -> String {
    format!("Profile{number}")
}

/// With words where it must be seen whose password is asked for.
pub(crate) fn button(name: &str, words: Option<&gtk::Label>) -> gtk::MenuButton {
    let row = gtk::Box::builder().spacing(8).halign(gtk::Align::Center).build();
    row.append(&gtk::Image::from_icon_name("system-switch-user-symbolic"));
    words.iter().for_each(|words| row.append(*words));
    let button = gtk::MenuButton::builder().name(name).child(&row).popover(&choices());
    button.css_classes(["flat"]).build()
}

impl App {
    pub(crate) fn connect_profiles(self: &Rc<Self>, button: &gtk::MenuButton) {
        let label = format!("{}: {}", tr("Switch the profile"), title(self.profile));
        button.set_tooltip_text(Some(&label));
        button.update_property(&[Property::Label(&label)]);
        let app = Rc::downgrade(self);
        // Anew every time: a profile may have come or gone.
        button.set_create_popup_func(move |button| {
            app.upgrade().iter().for_each(|app| app.offer_profiles(button));
        });
    }

    fn offer_profiles(self: &Rc<Self>, button: &gtk::MenuButton) {
        let Some(menu) = button.popover() else { return };
        let mut all = all(&self.config.db);
        let new = free(&all);
        // Not made yet, but it is the one on the screen.
        if !all.contains(&self.profile) {
            all.push(self.profile);
            all.sort_unstable();
        }
        let actions = gio::SimpleActionGroup::new();
        let mut lines = Vec::new();
        let mut add = |name: String, icon, words, to| {
            let action = gio::SimpleAction::new(&name, None);
            let act = self.act(move |app| drop(app.switch_profile(to)));
            action.connect_activate(move |_, _| act());
            actions.add_action(&action);
            lines.push((format!("profile.{name}"), icon, words));
        };
        for number in all {
            let here = number == self.profile;
            let icon = if here { "object-select-symbolic" } else { "avatar-default-symbolic" };
            add(number.to_string(), icon, title(number), number);
        }
        // The one that has just been offered need not be offered twice.
        if let Some(new) = new.filter(|new| *new != self.profile) {
            add("new".into(), "list-add-symbolic", tr("New profile").into(), new);
        }
        let lines: Vec<Choice> = lines.iter().map(|(a, i, w)| (&**a, *i, w.as_str())).collect();
        offer(&menu, &lines);
        // There may be more of them than the screen is high.
        let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never);
        let scroll = scroll.propagate_natural_height(true).propagate_natural_width(true);
        let (scroll, column) = (scroll.max_content_height(300).build(), menu.child());
        menu.set_child(Some(&scroll));
        scroll.set_child(column.as_ref());
        button.insert_action_group("profile", Some(&actions));
    }

    /// The keys of this one leave the memory, and the other asks for its password.
    pub(crate) fn switch_profile(self: &Rc<Self>, number: u32) -> Option<Rc<Self>> {
        if number == self.profile { None } else { self.give_way(number) }
    }

    /// Another window takes the place of this one. What ours still has to tell waits for the next one of our profile.
    pub(crate) fn give_way(self: &Rc<Self>, profile: u32) -> Option<Rc<Self>> {
        thread_local!(static WAITS: RefCell<HashMap<u32, (bool, News)>> = RefCell::default());
        let program = self.window.application().and_downcast::<adw::Application>()?;
        let ours = (self.start.untold.get(), self.news.borrow().clone());
        WAITS.with_borrow_mut(|all| all.insert(self.profile, ours));
        let next = Self::open_profile(&program, self.config.clone(), Some(profile));
        let theirs = WAITS.with_borrow_mut(|all| all.remove(&profile)).unwrap_or_default();
        next.start.untold.set(theirs.0);
        next.news.replace(theirs.1);
        self.leave();
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_are_told_by_the_names_of_their_files() {
        let dir = std::env::temp_dir().join(format!("msgr-profiles-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = dir.join("pwnger.db");
        assert_eq!(place(&first, 1), first);
        assert_eq!(place(&first, 12), dir.join("pwnger12.db"));
        assert_eq!(place(Path::new("own"), 2), Path::new("own2"));
        assert_eq!((all(&first), free(&[])), (vec![], Some(1)));
        for name in ["pwnger.db", "pwnger3.db", "pwnger03.db", "pwnger2.db.old1", "pwnger10000.db"]
        {
            std::fs::write(dir.join(name), "").unwrap();
        }
        assert_eq!(all(&first), [1, 3]);
        assert_eq!(free(&all(&first)), Some(2));
        std::fs::remove_dir_all(&dir).unwrap();
        // Beside the sources, where the tests run.
        assert_eq!(all(Path::new("Cargo.toml")), [1]);
    }
}
