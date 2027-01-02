//! Keys that are held down, and the shortcuts on a Mac with a layout that is not Latin. GTK knows there only the letters of the layout that is chosen: with a
//! Russian one Cmd+C is "Cmd+с" and does nothing. Elsewhere it knows them all.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

/// The place of a key on a Mac, whether Shift is held, and what it means where the keyboard is: a signal of a field or an
/// action.
const KEYS: [(u32, bool, &[&str]); 12] = [
    (0, false, &["select-all"]),
    (6, false, &["text.undo", "sketch.undo"]),
    (6, true, &["text.redo"]),
    (7, false, &["cut-clipboard"]),
    (7, true, &["style.strike"]),
    (8, false, &["copy-clipboard"]),
    (9, false, &["paste-clipboard"]),
    (11, false, &["style.bold"]),
    (12, false, &["app.quit"]),
    (32, false, &["style.underline"]),
    (34, false, &["style.italic"]),
    (35, true, &["style.hidden"]),
];

pub fn connect(window: &adw::ApplicationWindow) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    // Inside a dialog too.
    keys.set_propagation_limit(gtk::PropagationLimit::None);
    let window_of = window.downgrade();
    keys.connect_key_pressed(move |_, key, code, held| {
        let latin = key.to_unicode().is_none_or(|c| c.is_ascii());
        let orders = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK;
        let Some(window) = window_of.upgrade().filter(|_| !latin && held.intersects(orders)) else {
            return glib::Propagation::Proceed;
        };
        if press(&window, code, held.contains(gdk::ModifierType::SHIFT_MASK)) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.add_controller(keys);
}

/// A key that is held down repeats itself, and the field it was meant for may have given way to another one: what waits there
/// would be sent too. So to confirm something it is pressed anew.
pub fn once(window: &adw::ApplicationWindow) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.set_propagation_limit(gtk::PropagationLimit::None);
    let down = Rc::new(Cell::new(false));
    let confirms = |key| matches!(key, gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter);
    let held = down.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if confirms(key) && held.replace(true) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    let held = down.clone();
    keys.connect_key_released(move |_, key, _, _| {
        if confirms(key) {
            held.set(false);
        }
    });
    // Let go in another window, it is not heard here.
    window.connect_is_active_notify(move |_| down.set(false));
    window.add_controller(keys);
}

/// Does what the key means, if anything there understands it.
pub fn press(window: &adw::ApplicationWindow, code: u32, shift: bool) -> bool {
    let meant = KEYS.iter().find(|(place, with, _)| (*place, *with) == (code, shift));
    let focus = gtk::prelude::GtkWindowExt::focus(window);
    let (Some((_, _, meant)), Some(focus)) = (meant, focus) else { return false };
    meant.iter().any(|name| tell(&focus, name))
}

/// GTK has actions for the clipboard too, but it switches them on only when a menu is about to open.
fn tell(focus: &gtk::Widget, name: &str) -> bool {
    if name.contains('.') {
        return focus.activate_action(name, None).is_ok();
    }
    if name == "select-all" {
        if let Some(text) = focus.downcast_ref::<gtk::Text>() {
            text.select_region(0, -1);
        } else if let Some(label) = focus.downcast_ref::<gtk::Label>() {
            label.select_region(0, -1);
        } else if let Some(view) = focus.downcast_ref::<gtk::TextView>() {
            view.emit_select_all(true);
        } else {
            return false;
        }
        return true;
    }
    let known = glib::subclass::SignalId::lookup(name, focus.type_()).is_some();
    if known {
        focus.emit_by_name::<()>(name, &[]);
    }
    known
}
