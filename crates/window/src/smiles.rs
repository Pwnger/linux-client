//! The panel of emoji: those used most, all of them by groups, and a search in the language of the window.

use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::{gdk, glib};
use msgr_core::reactions::USUAL;
use msgr_emoji::{Emoji, find, groups, search};

use crate::App;
use crate::tr::tr;

impl App {
    /// The panel with what is used most first.
    pub(crate) fn board(&self, marked: Vec<String>, choose: impl Fn(&str) + 'static) -> gtk::Box {
        board(self.settings.borrow().language, &USUAL, marked, choose)
    }

    /// Only the usual ones.
    pub(crate) fn few(&self, marked: &[String], choose: impl Fn(&str) + 'static) -> gtk::Grid {
        let (choose, others): (Choose, Others) = (Rc::new(choose), Rc::new(|_, _| None));
        let grid = gtk::Grid::builder().halign(gtk::Align::Center).css_classes(["smiles"]).build();
        for (emoji, at) in USUAL.iter().zip(0..) {
            let button = cell(&choose, &others);
            show(&button, emoji, self.settings.borrow().language, marked);
            grid.attach(&button, at % WIDE as i32, at / WIDE as i32, 1, 1);
        }
        grid
    }

    /// A press shows the emoji, holding or the right button the stickers. Another press closes the panel, and the keyboard
    /// is back at the words.
    pub(crate) fn connect_smiles(self: &Rc<Self>) {
        let panel = gtk::Popover::builder().name("panel").build();
        let smiles = &self.chat.smiles;
        smiles.set_popover(Some(&panel));
        let (app, inside) = (Rc::downgrade(self), panel.downgrade());
        // Before it is shown: a panel that grows from nothing on the screen is sometimes closed at once by X11.
        smiles.set_create_popup_func(move |_| {
            let (Some(app), Some(panel)) = (app.upgrade(), inside.upgrade()) else { return };
            if panel.child().is_none() {
                panel.set_child(Some(&app.pages(&panel)));
            }
        });
        let entry = self.chat.entry.downgrade();
        panel.connect_closed(move |panel| {
            entry.upgrade().iter().for_each(|entry| {
                entry.grab_focus_without_selecting();
            });
            turn(panel, "page-emoji");
        });
        let hold = gtk::GestureLongPress::new();
        let click = gtk::GestureClick::builder().button(gtk::gdk::BUTTON_SECONDARY).build();
        // Before the button in it, which would open the other page when it is let go.
        hold.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (button, on) = (smiles.downgrade(), panel.downgrade());
        let open = move || {
            let (Some(button), Some(panel)) = (button.upgrade(), on.upgrade()) else { return };
            button.popup();
            turn(&panel, "page-stickers");
        };
        let also = open.clone();
        click.connect_pressed(move |_, _, _, _| also());
        hold.connect_pressed(move |hold, _, _| {
            hold.set_state(gtk::EventSequenceState::Claimed);
            open();
        });
        smiles.add_controller(click);
        smiles.add_controller(hold);
    }

    /// The emoji and the stickers, one behind the other.
    fn pages(self: &Rc<Self>, panel: &gtk::Popover) -> gtk::Box {
        let entry = self.chat.entry.downgrade();
        let emoji = self.board(Vec::new(), move |emoji| {
            let Some(entry) = entry.upgrade() else { return };
            entry.delete_selection();
            let mut at = entry.position();
            entry.insert_text(emoji, &mut at);
            entry.set_position(at);
        });
        let pages = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade);
        let pages = pages.build();
        let choice = gtk::Box::builder().homogeneous(true).css_classes(["linked", "pages"]).build();
        let panel = panel.downgrade();
        let sent = move || panel.upgrade().iter().for_each(gtk::Popover::popdown);
        let stickers = self.sticker_board(sent);
        let mut first: Option<gtk::ToggleButton> = None;
        for (name, label, page) in [
            ("page-emoji", tr("Emoji"), emoji.upcast_ref::<gtk::Widget>()),
            ("page-stickers", tr("Stickers"), stickers.upcast_ref()),
        ] {
            pages.add_named(page, Some(name));
            let button = gtk::ToggleButton::builder().name(name).label(label).build();
            button.set_group(first.as_ref());
            let pages = pages.downgrade();
            button.connect_toggled(move |button| {
                if let Some(pages) = pages.upgrade().filter(|_| button.is_active()) {
                    pages.set_visible_child_name(name);
                }
            });
            choice.append(&button);
            first.get_or_insert(button);
        }
        first.iter().for_each(|first| first.set_active(true));
        let whole = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
        whole.append(&choice);
        whole.append(&pages);
        whole
    }
}

/// Opens one of the pages of the panel, if it has been filled.
fn turn(panel: &gtk::Popover, page: &str) {
    let choice = panel.child().and_then(|whole| whole.first_child());
    let mut buttons =
        std::iter::successors(choice.and_then(|c| c.first_child()), WidgetExt::next_sibling);
    let button = buttons.find(|button| button.widget_name() == page);
    button.and_downcast::<gtk::ToggleButton>().iter().for_each(|button| button.set_active(true));
}

/// Emoji in a row.
const WIDE: usize = 8;

type Choose = Rc<dyn Fn(&str)>;
/// Shows the same emoji with other colours of the skin to whoever is at this button. Gives the first of them.
type Others = Rc<dyn Fn(&'static Emoji, &gtk::Button) -> Option<gtk::Widget>>;

/// Calls `choose` with every emoji that is pressed. `usual` stand first, `marked` are ours already.
fn board(
    language: &'static str,
    usual: &[&'static str],
    marked: Vec<String>,
    choose: impl Fn(&str) + 'static,
) -> gtk::Box {
    let choose: Choose = Rc::new(choose);
    let strip = gtk::Revealer::builder().name("others").valign(gtk::Align::End);
    let strip = strip.transition_type(gtk::RevealerTransitionType::SlideUp).build();
    let others = others(&strip, language, &choose);
    // Every kind begins a row of its own: empty places come before it.
    let mut all: Vec<&str> = usual.to_vec();
    let mut starts = vec![(0, tr("Often used"))];
    for group in groups() {
        all.resize(all.len().next_multiple_of(WIDE), "");
        starts.push((all.len() / WIDE, group.name(language)));
        all.extend(group.all.iter().map(|e| e.text));
    }
    let model = gtk::StringList::new(&all);

    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        item.set_child(Some(&cell(&choose, &others)));
        // The button in it is what is pressed.
        item.set_activatable(false);
        item.set_focusable(false);
    });
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let text = item.item().and_downcast::<gtk::StringObject>().map(|t| t.string());
        let button = item.child().and_downcast::<gtk::Button>();
        if let (Some(text), Some(button)) = (text, button) {
            show(&button, &text, language, &marked);
        }
    });

    let wide = WIDE as u32;
    let list = gtk::GridView::builder().min_columns(wide).max_columns(wide).factory(&factory);
    let list = list.model(&gtk::NoSelection::new(Some(model.clone())));
    let list = list.css_classes(["smiles"]).build();
    let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true);
    let scroll = scroll.hscrollbar_policy(gtk::PolicyType::Never).min_content_height(90).build();
    // Both pages have its height, whatever has been found, and give it up on a phone that lies on its side.
    let nothing = gtk::Label::builder().label(tr("Nothing found")).css_classes(["dim-label"]);
    let nothing = nothing.height_request(280).build();
    let nothing = gtk::ScrolledWindow::builder().child(&nothing).propagate_natural_height(true);
    let nothing = nothing.hscrollbar_policy(gtk::PolicyType::Never);
    let body = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
    body.add_named(&scroll, Some("all"));
    body.add_named(&nothing.build(), Some("nothing"));

    let bar = gtk::Box::builder().homogeneous(true).css_classes(["groups"]).build();
    let seek = gtk::SearchEntry::builder().name("seek-emoji").placeholder_text(tr("Search"));
    let seek = seek.margin_start(6).margin_end(6).build();
    seek.update_property(&[Property::Label(tr("Search"))]);
    let name = gtk::Label::builder().xalign(0.0).css_classes(["caption-heading", "dim-label"]);
    let name = name.margin_start(8).label(tr("Often used")).build();
    let rows = all.len().div_ceil(WIDE) as f64;
    for (group, (start, _)) in groups().iter().zip(starts.iter().skip(1)) {
        let button =
            gtk::Button::builder().label(group.sign).css_classes(["flat", "emoji", "small"]);
        let button = button.tooltip_text(group.name(language)).build();
        button.update_property(&[Property::Label(group.name(language))]);
        let (scroll, seek, part) = (scroll.downgrade(), seek.downgrade(), *start as f64 / rows);
        button.connect_clicked(move |_| {
            let (Some(scroll), Some(seek)) = (scroll.upgrade(), seek.upgrade()) else { return };
            // The search is over a moment after its words are gone.
            let wait = if seek.text().is_empty() { 0 } else { 200 };
            seek.set_text("");
            glib::timeout_add_local_once(Duration::from_millis(wait), move || {
                // All rows are of one height. `scroll_to` would stop with this one at the lower edge.
                let place = scroll.vadjustment();
                place.set_value(part * place.upper());
            });
        });
        bar.append(&button);
    }
    // It lies over the list, so that nothing moves away from under the hand.
    let over = gtk::Overlay::builder().child(&body).build();
    over.add_overlay(&strip);
    let (away, title, sought) = (strip.downgrade(), name.downgrade(), seek.downgrade());
    scroll.vadjustment().connect_value_changed(move |place| {
        away.upgrade().iter().for_each(|strip| strip.set_reveal_child(false));
        let (Some(title), Some(seek)) = (title.upgrade(), sought.upgrade()) else { return };
        // The kind at the upper edge.
        let row = (place.value() / place.upper() * rows).round() as usize;
        let now = starts.iter().rev().find(|(start, _)| *start <= row);
        if let Some((_, words)) = now.filter(|_| seek.text().is_empty()) {
            title.set_label(words);
        }
    });
    let (stack, title) = (body.clone(), name.clone());
    seek.connect_search_changed(move |seek| {
        strip.set_reveal_child(false);
        let text = seek.text();
        let found: Vec<_> = search(&text).iter().map(|e| e.text).collect();
        let free = text.trim().is_empty();
        let next = if free { &all } else { &found };
        stack.set_visible_child_name(if next.is_empty() { "nothing" } else { "all" });
        title.set_label(if free { tr("Often used") } else { "" });
        model.splice(0, model.n_items(), next);
    });
    let whole = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    whole.append(&seek);
    whole.append(&name);
    whole.append(&over);
    whole.append(&bar);
    whole
}

/// One place for an emoji. It says what is in it when it is pressed: the places are used again as the list is scrolled.
fn cell(choose: &Choose, others: &Others) -> gtk::Button {
    let button = gtk::Button::builder().css_classes(["flat", "emoji"]).build();
    let chosen = choose.clone();
    button.connect_clicked(move |button| {
        if let Some(emoji) = button.label().filter(|e| !e.is_empty()) {
            chosen(&emoji);
        }
    });
    let click = gtk::GestureClick::builder().button(gtk::gdk::BUTTON_SECONDARY).build();
    let hold = gtk::GestureLongPress::new();
    hold.set_propagation_phase(gtk::PropagationPhase::Capture);
    let open = {
        let (button, others) = (button.downgrade(), others.clone());
        move || {
            let button = button.upgrade()?;
            let emoji = find(&button.label()?).filter(|e| !e.others.is_empty())?;
            others(emoji, &button)
        }
    };
    let (also, by_key) = (open.clone(), open.clone());
    click.connect_pressed(move |_, _, _, _| {
        also();
    });
    hold.connect_pressed(move |hold, _, _| {
        if open().is_some() {
            hold.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    button.add_controller(click);
    button.add_controller(hold);
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, held| {
        let menu = key == gdk::Key::Menu
            || key == gdk::Key::F10 && held.contains(gdk::ModifierType::SHIFT_MASK);
        let Some(first) = menu.then(&by_key).flatten() else { return glib::Propagation::Proceed };
        first.grab_focus();
        glib::Propagation::Stop
    });
    button.add_controller(keys);
    button
}

fn show(button: &gtk::Button, emoji: &str, language: &str, marked: &[String]) {
    button.set_label(emoji);
    button.set_widget_name(&format!("emoji-{emoji}"));
    // The last row is shorter, and its empty places keep the others in their columns.
    button.set_opacity(if emoji.is_empty() { 0.0 } else { 1.0 });
    button.set_sensitive(!emoji.is_empty());
    let name = find(emoji).map_or(emoji, |e| e.name(language));
    button.set_tooltip_text(Some(name).filter(|name| !name.is_empty()));
    button.update_property(&[Property::Label(name)]);
    if marked.iter().any(|m| m == emoji) {
        button.add_css_class("suggested-action");
    } else {
        button.remove_css_class("suggested-action");
    }
}

/// Fills the strip with one emoji in all its colours. A menu of its own would leave the panel without the keyboard and the
/// pointer when it is closed.
fn others(strip: &gtk::Revealer, language: &'static str, choose: &Choose) -> Others {
    let (strip, choose) = (strip.downgrade(), choose.clone());
    Rc::new(move |emoji, from| {
        let strip = strip.upgrade()?;
        // Not a flow box: there the keyboard stops at the places and not at the buttons in them.
        let grid = gtk::Grid::builder().column_homogeneous(true).css_classes(["others"]).build();
        for (text, at) in std::iter::once(&emoji.text).chain(&emoji.others).zip(0..) {
            let one = gtk::Button::builder().css_classes(["flat", "emoji"]).build();
            show(&one, text, language, &[]);
            let (strip, choose, from) = (strip.downgrade(), choose.clone(), from.downgrade());
            one.connect_clicked(move |_| {
                strip.upgrade().iter().for_each(|strip| strip.set_reveal_child(false));
                // The keyboard must not stay on what goes away.
                from.upgrade().iter().for_each(|from| _ = from.grab_focus());
                choose(text);
            });
            grid.attach(&one, at % WIDE as i32, at / WIDE as i32, 1, 1);
        }
        strip.set_child(Some(&grid));
        strip.set_reveal_child(true);
        grid.child_at(0, 0)
    })
}
