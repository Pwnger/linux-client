//! A photo before it is sent: whoever sends it can turn it, cut it, draw on it and let it be seen only once.

use std::cell::{Cell, RefCell};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::cairo::{self, Context};
use gtk::{gdk, gio, glib};
use msgr_core::client::ClientError;
use msgr_core::media::{
    MAX_PICTURE, Picture, draft_photo, prepare_photo, prepare_picture, read_most,
};

use crate::dialogs::shell;
use crate::signs::{CROP, sign};
use crate::sketch::{Line, Part, Place, Sketch, WHOLE, shade};
use crate::tr::tr;
use crate::{App, icon_button, leave_corner};

/// Free space around the photo, for the corners of the cut.
const EDGE: f64 = 24.0;
/// So near to a corner a press takes the corner.
const GRIP: f64 = 36.0;
/// One press of a key.
const STEP: f64 = 0.02;

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Look,
    Crop,
    Draw,
}

/// Everything that is on the screen.
struct Board {
    sketch: RefCell<Sketch>,
    tool: Cell<Tool>,
    /// The part of the photo that is shown: it flows from one to another.
    shown: Cell<Part>,
    /// How far the last turn still has to go.
    spin: Cell<f64>,
    hue: Cell<f64>,
    depth: Cell<f64>,
    width: Cell<f64>,
    area: glib::WeakRef<gtk::DrawingArea>,
    hand: glib::WeakRef<gtk::GestureDrag>,
}

impl Board {
    fn pen(&self) -> ([f64; 3], f64) {
        (shade(self.hue.get(), self.depth.get()), 0.004 + self.width.get() * 0.06)
    }

    /// Where the shown part lies in an area of this size.
    fn field(&self, width: f64, height: f64) -> (Place, Place) {
        let ((w, h), part) = (self.sketch.borrow().size(), self.shown.get());
        let ratio = w * part.width() / (h * part.height()).max(1e-9);
        let room = ((width - 2.0 * EDGE).max(1.0), (height - 2.0 * EDGE).max(1.0));
        let side = if room.0 / room.1 > ratio {
            (room.1 * ratio, room.1)
        } else {
            (room.0, room.0 / ratio)
        };
        (((width - side.0) / 2.0, (height - side.1) / 2.0), side)
    }

    fn draw(&self, cr: &Context, width: f64, height: f64) -> Result<(), cairo::Error> {
        let ((x, y), side) = self.field(width, height);
        let sketch = self.sketch.borrow();
        cr.translate(width / 2.0, height / 2.0);
        cr.rotate(self.spin.get());
        cr.translate(x - width / 2.0, y - height / 2.0);
        cr.save()?;
        cr.rectangle(0.0, 0.0, side.0, side.1);
        cr.clip();
        sketch.paint(cr, &self.shown.get(), side)?;
        cr.restore()?;
        // Only over the whole photo: on the way there the edges would not fit it.
        if self.tool.get() == Tool::Crop && self.shown.get() == WHOLE {
            frame(cr, &sketch.crop, side)?;
        }
        Ok(())
    }

    /// Where a point of the area lies in the photo.
    fn place(&self, point: Place) -> Option<Place> {
        let area = self.area.upgrade()?;
        let size = (f64::from(area.width()), f64::from(area.height()));
        let (x, y) = unturned(point, size, self.spin.get());
        let (at, side) = self.field(size.0, size.1);
        let part = self.shown.get();
        Some((
            part.left + (x - at.0) / side.0 * part.width(),
            part.top + (y - at.1) / side.1 * part.height(),
        ))
    }

    /// The corner of the cut under the hand: whether it is a left one, and whether an upper one.
    fn corner(&self, point: Place) -> Option<(bool, bool)> {
        let area = self.area.upgrade()?;
        let size = (f64::from(area.width()), f64::from(area.height()));
        let (x, y) = unturned(point, size, self.spin.get());
        let (at, side) = self.field(size.0, size.1);
        let crop = self.sketch.borrow().crop;
        let far = |(cx, cy): Place| (at.0 + cx * side.0 - x).hypot(at.1 + cy * side.1 - y);
        let corners = [
            ((true, true), (crop.left, crop.top)),
            ((false, true), (crop.right, crop.top)),
            ((true, false), (crop.left, crop.bottom)),
            ((false, false), (crop.right, crop.bottom)),
        ];
        let near = corners.into_iter().map(|(which, place)| (which, far(place)));
        near.min_by(|a, b| a.1.total_cmp(&b.1)).filter(|(_, far)| *far < GRIP).map(|(c, _)| c)
    }

    /// All of the photo while it is being cut, otherwise what is left of it.
    fn part(&self) -> Part {
        if self.tool.get() == Tool::Crop { WHOLE } else { self.sketch.borrow().crop }
    }

    fn show_part(self: &Rc<Self>) {
        let Some(area) = self.area.upgrade() else { return };
        let from = self.shown.get();
        let (board, weak) = (self.clone(), area.downgrade());
        let target = adw::CallbackAnimationTarget::new(move |now| {
            // The photo may be turned on the way.
            let to = board.part();
            // The end is exact: the edges are drawn only over the whole photo.
            board.shown.set(if now < 1.0 { from.toward(&to, now) } else { to });
            weak.upgrade().iter().for_each(WidgetExt::queue_draw);
        });
        adw::TimedAnimation::new(&area, 0.0, 1.0, 260, target).play();
    }

    fn turn(self: &Rc<Self>) {
        let Some(area) = self.area.upgrade() else { return };
        self.sketch.borrow_mut().turn();
        self.shown.set(self.part());
        let (board, weak) = (self.clone(), area.downgrade());
        let target = adw::CallbackAnimationTarget::new(move |now| {
            board.spin.set(now);
            weak.upgrade().iter().for_each(WidgetExt::queue_draw);
        });
        let spring = adw::SpringParams::new(0.7, 1.0, 300.0);
        adw::SpringAnimation::new(&area, -FRAC_PI_2, 0.0, spring, target).play();
    }
}

/// Where a point of an area lay before the turn around its middle that is still going on.
fn unturned((x, y): Place, (width, height): (f64, f64), spin: f64) -> Place {
    let (dx, dy, (sin, cos)) = (x - width / 2.0, y - height / 2.0, spin.sin_cos());
    (width / 2.0 + dx * cos + dy * sin, height / 2.0 + dy * cos - dx * sin)
}

/// The edges of the cut: what falls away is dark, a corner is pulled, the middle moves all of it.
fn frame(cr: &Context, crop: &Part, (w, h): (f64, f64)) -> Result<(), cairo::Error> {
    let (x, y) = (crop.left * w, crop.top * h);
    let (width, height) = (crop.width() * w, crop.height() * h);
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.rectangle(0.0, 0.0, w, h);
    cr.rectangle(x, y, width, height);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.6);
    cr.fill()?;
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.4);
    cr.set_line_width(1.0);
    for third in [1.0 / 3.0, 2.0 / 3.0] {
        cr.move_to(x + width * third, y);
        cr.line_to(x + width * third, y + height);
        cr.move_to(x, y + height * third);
        cr.line_to(x + width, y + height * third);
    }
    cr.stroke()?;
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.set_line_width(1.5);
    cr.rectangle(x, y, width, height);
    cr.stroke()?;
    for (cx, cy) in [(x, y), (x + width, y), (x, y + height), (x + width, y + height)] {
        cr.arc(cx, cy, 7.0, 0.0, TAU);
        cr.fill()?;
    }
    Ok(())
}

fn strip(name: &str, label: &str, at: &Cell<f64>) -> gtk::Scale {
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.02);
    scale.set_widget_name(name);
    scale.add_css_class(name);
    scale.set_value(at.get());
    scale.set_hexpand(true);
    // The colours of the strip run to the right everywhere.
    scale.set_direction(gtk::TextDirection::Ltr);
    scale.set_tooltip_text(Some(label));
    scale.update_property(&[Property::Label(label)]);
    scale
}

/// The colour and the thickness of the line, with a dot that shows both.
fn paints(board: &Rc<Board>) -> gtk::Box {
    let dot = gtk::DrawingArea::builder().content_width(44).content_height(44).build();
    dot.set_valign(gtk::Align::Center);
    let own = board.clone();
    dot.set_draw_func(move |_, cr, width, height| {
        let (x, y) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
        let ([r, g, b], _) = own.pen();
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.25);
        cr.arc(x, y, x, 0.0, TAU);
        let _ = cr.fill();
        cr.set_source_rgb(r, g, b);
        cr.arc(x, y, x * (0.12 + own.width.get() * 0.8), 0.0, TAU);
        let _ = cr.fill();
    });
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
    let hue = strip("hue", tr("Line colour"), &board.hue);
    let depth = strip("shade", tr("Lighter or darker"), &board.depth);
    let width = strip("thick", tr("Line thickness"), &board.width);
    // The strip goes from white through the chosen colour to black.
    let paint = gtk::CssProvider::new();
    let color = move |paint: &gtk::CssProvider, hue: f64| {
        let [r, g, b] = shade(hue, 0.5).map(|c| (c * 255.0).round());
        paint.load_from_string(&format!(
            "scale.shade > trough {{ background-image: linear-gradient(to right, white, rgb({r},{g},{b}), black); }}"
        ));
    };
    color(&paint, board.hue.get());
    let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1;
    let (display, own) = (WidgetExt::display(&dot), paint.clone());
    gtk::style_context_add_provider_for_display(&display, &paint, priority);
    dot.connect_destroy(move |_| {
        gtk::style_context_remove_provider_for_display(&display, &own);
    });
    type Turn = fn(&Board) -> &Cell<f64>;
    let all: [(&gtk::Scale, Turn); 3] =
        [(&hue, |b| &b.hue), (&depth, |b| &b.depth), (&width, |b| &b.width)];
    for (scale, which) in all {
        let (board, dot, paint) = (board.clone(), dot.downgrade(), paint.clone());
        scale.connect_value_changed(move |scale| {
            which(&board).set(scale.value());
            color(&paint, board.hue.get());
            dot.upgrade().iter().for_each(WidgetExt::queue_draw);
        });
        column.append(scale);
    }
    let row = gtk::Box::builder().spacing(12).margin_start(18).margin_end(18).build();
    row.append(&dot);
    row.append(&column);
    row
}

/// The photo with everything drawn on it.
fn area_of(board: &Rc<Board>, changed: impl Fn() + Clone + 'static) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().name("sketch").vexpand(true).hexpand(true);
    let area = area.focusable(true).accessible_role(gtk::AccessibleRole::Img).build();
    area.update_property(&[
        Property::Label(tr("Photo")),
        Property::Description(tr(
            "While cropping, arrows move the frame, with Shift they move its lower right corner",
        )),
    ]);
    board.area.set(Some(&area));
    let own = board.clone();
    area.set_draw_func(move |_, cr, width, height| {
        let _ = own.draw(cr, width.into(), height.into());
    });
    let hand = gtk::GestureDrag::new();
    board.hand.set(Some(&hand));
    // The corner that is held, and how far the hand has come.
    let (held, came) = (Rc::new(Cell::new(None)), Rc::new(Cell::new((0.0, 0.0))));
    let (own, corner, last, told) = (board.clone(), held.clone(), came.clone(), changed.clone());
    hand.connect_drag_begin(move |hand, x, y| {
        last.set((0.0, 0.0));
        corner.set(own.corner((x, y)));
        if own.tool.get() == Tool::Draw
            && let Some(place) = own.place((x, y))
        {
            let (color, width) = own.pen();
            own.sketch.borrow_mut().lines.push(Line { color, width, points: vec![place] });
            told();
        }
        if own.tool.get() != Tool::Look {
            hand.set_state(gtk::EventSequenceState::Claimed);
        }
        own.area.upgrade().iter().for_each(WidgetExt::queue_draw);
    });
    let (own, told) = (board.clone(), changed.clone());
    hand.connect_drag_update(move |hand, dx, dy| {
        let Some((x, y)) = hand.start_point() else { return };
        let before = came.replace((dx, dy));
        let place = |(dx, dy): Place| own.place((x + dx, y + dy));
        let (Some(now), Some(old)) = (place((dx, dy)), place(before)) else { return };
        let by = (now.0 - old.0, now.1 - old.1);
        match own.tool.get() {
            Tool::Look => return,
            Tool::Draw => {
                if let Some(line) = own.sketch.borrow_mut().lines.last_mut() {
                    line.points.push(now);
                }
            }
            Tool::Crop => match held.get() {
                Some((left, top)) => own.sketch.borrow_mut().pull(left, top, by),
                None => own.sketch.borrow_mut().shift(by),
            },
        }
        told();
        own.area.upgrade().iter().for_each(WidgetExt::queue_draw);
    });
    area.add_controller(hand);
    let keys = gtk::EventControllerKey::new();
    let own = board.clone();
    keys.connect_key_pressed(move |keys, key, _, held| {
        let by = match key {
            gdk::Key::Left => (-STEP, 0.0),
            gdk::Key::Right => (STEP, 0.0),
            gdk::Key::Up => (0.0, -STEP),
            gdk::Key::Down => (0.0, STEP),
            _ => return glib::Propagation::Proceed,
        };
        if own.tool.get() != Tool::Crop {
            return glib::Propagation::Proceed;
        }
        if held.contains(gdk::ModifierType::SHIFT_MASK) {
            own.sketch.borrow_mut().pull(false, false, by);
        } else {
            own.sketch.borrow_mut().shift(by);
        }
        changed();
        keys.widget().iter().for_each(WidgetExt::queue_draw);
        glib::Propagation::Stop
    });
    area.add_controller(keys);
    area
}

/// The chat a photo is for, and the letter it answers.
struct Aimed {
    id: u32,
    to: Option<u64>,
    /// How often the field had been changed when the photo was meant for this chat. `None`: that is long ago.
    typed: Option<u32>,
    /// The visit to the chat it belongs to.
    visit: u32,
}

/// A photo that is to be looked over before it goes.
pub(crate) struct Waiting {
    read: Box<dyn FnOnce() -> Result<Vec<u8>, ClientError> + Send>,
    aim: Aimed,
}

impl App {
    pub(crate) fn choose_photo(self: &Rc<Self>) {
        let dialog = crate::stories::photos(tr("Send a photo"));
        let Some(id) = self.current.get() else { return };
        self.pick(&dialog, false, move |app, file| {
            // A hidden chat closes when the window loses focus: the photo was not for the next one.
            if app.current.get() == Some(id) {
                app.send_photo(file, id, app.quoted.get());
            }
        });
    }

    /// Opens the photo to be looked over before it goes to this chat.
    pub(crate) fn send_photo(self: &Rc<Self>, file: &gio::File, id: u32, to: Option<u64>) {
        let Some(path) = file.path() else { return };
        self.look_over(move || read_most(&path, MAX_PICTURE), id, to, self.chat.edits.get());
    }

    /// Photos open one after another. `typed`: how often the field had been changed when this one was meant for the chat.
    pub(crate) fn look_over(
        self: &Rc<Self>,
        read: impl FnOnce() -> Result<Vec<u8>, ClientError> + Send + 'static,
        id: u32,
        to: Option<u64>,
        typed: u32,
    ) {
        // The chat was left while the file was being found.
        if !self.looks_at(id) {
            return;
        }
        let aim = Aimed { id, to, typed: Some(typed), visit: self.chat.visit.get() };
        self.chat.photos.borrow_mut().push_back(Waiting { read: Box::new(read), aim });
        self.next_photo();
    }

    /// Reads the next photo that waits to be looked over.
    fn next_photo(self: &Rc<Self>) {
        let over = self.top_dialog().is_some_and(|d| d.widget_name() == "photo");
        if over || self.chat.opening.get() {
            return;
        }
        let next = self.chat.photos.borrow_mut().pop_front();
        let Some(Waiting { read, aim }) = next else { return };
        self.chat.opening.set(true);
        let work = move || {
            let raw = read()?;
            draft_photo(&raw).map(|photo| (raw, photo))
        };
        self.background(work, move |app, read| app.open_photo(read, aim));
    }

    fn open_photo(self: &Rc<Self>, read: Result<(Vec<u8>, Picture), ClientError>, mut aim: Aimed) {
        // Another visit is on by now, perhaps with photos of its own.
        if aim.visit != self.chat.visit.get() {
            return;
        }
        // A microphone must not go on behind it either.
        if read.is_ok() && (self.records() || !self.bare()) {
            // By then the next key may be meant for anything.
            aim.typed = None;
            let app = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(300), move || {
                if let Some(app) = app.upgrade() {
                    app.open_photo(read, aim);
                }
            });
            return;
        }
        self.chat.opening.set(false);
        match read.map(|(raw, photo)| Some((raw, Sketch::new(photo)?))) {
            Ok(Some((raw, sketch))) => {
                self.edit_photo(Arc::new(raw), sketch, aim.id, aim.to);
                // Somebody is in the middle of a word: a space or Enter meant for it must not send the photo.
                let typed = aim.typed != Some(self.chat.edits.get());
                let page = self.top_dialog().filter(|_| typed);
                page.iter().for_each(|page| {
                    page.set_default_widget(gtk::Widget::NONE);
                    page.set_focus(gtk::Widget::NONE);
                });
            }
            // Damaged, or of a kind that we cannot read: a drawing, a photo of iPhone, a raw one.
            Ok(None) | Err(ClientError::BadInput) => {
                self.toast(tr("This picture cannot be opened. It can be sent as a file"));
            }
            Err(e) => {
                self.check(Err::<(), _>(e));
            }
        }
        // Nothing has opened, and the others still wait.
        self.next_photo();
    }

    fn edit_photo(self: &Rc<Self>, raw: Arc<Vec<u8>>, sketch: Sketch, id: u32, to: Option<u64>) {
        // Deleted or hidden meanwhile: the photo was for nobody else.
        let Some(name) = self.name_of(id) else { return };
        let board = Rc::new(Board {
            sketch: RefCell::new(sketch),
            tool: Cell::new(Tool::Look),
            shown: Cell::new(WHOLE),
            spin: Cell::default(),
            hue: Cell::default(),
            depth: Cell::new(0.5),
            width: Cell::new(0.25),
            area: glib::WeakRef::new(),
            hand: glib::WeakRef::new(),
        });
        let header = adw::HeaderBar::new();
        leave_corner(&header);
        let undo = icon_button("sketch-undo", "edit-undo-symbolic", tr("Undo the last line"));
        undo.set_visible(false);
        let turn = icon_button("sketch-turn", "object-rotate-right-symbolic", tr("Rotate"));
        let choice = |name: &str, label: &str| {
            let button = gtk::ToggleButton::builder().name(name).tooltip_text(label).build();
            button.update_property(&[Property::Label(label)]);
            button
        };
        let crop = choice("sketch-crop", tr("Crop"));
        crop.set_child(Some(&sign(CROP, "")));
        let draw = choice("sketch-draw", tr("Draw"));
        draw.set_icon_name("document-edit-symbolic");
        header.pack_start(&undo);
        [draw.upcast_ref::<gtk::Widget>(), crop.upcast_ref(), turn.upcast_ref()]
            .iter()
            .for_each(|button| header.pack_end(*button));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        let window = shell("photo", &name, &view);
        window.set_content_width(960);
        window.set_content_height(720);
        window.add_css_class("studio");

        let changed = {
            let (board, undo, window) = (board.clone(), undo.downgrade(), window.downgrade());
            move || {
                let (Some(undo), Some(window)) = (undo.upgrade(), window.upgrade()) else { return };
                undo.set_visible(!board.sketch.borrow().lines.is_empty());
                window.set_can_close(!board.sketch.borrow().touched());
            }
        };
        let area = area_of(&board, changed.clone());
        let paints = gtk::Revealer::builder().child(&paints(&board)).build();
        paints.set_transition_type(gtk::RevealerTransitionType::SlideUp);
        let once =
            gtk::ToggleButton::builder().name("photo-once").label("1").valign(gtk::Align::Center);
        let once = once.css_classes(["circular", "once"]).tooltip_text(tr("View once"));
        // Everything in a channel stays for its readers.
        let feeds = self.client().and_then(|client| client.channels().ok()).unwrap_or_default();
        let once = once.visible(feeds.iter().all(|feed| feed.id != id)).build();
        once.update_property(&[Property::Label(tr("View once"))]);
        let send = gtk::Button::builder().name("photo-send").label(tr("Send")).hexpand(true);
        let send = send.halign(gtk::Align::End).css_classes(["pill", "suggested-action"]).build();
        let foot = gtk::Box::builder().spacing(12).margin_start(18).margin_end(18).build();
        foot.append(&once);
        foot.append(&send);
        let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12);
        let body = body.margin_bottom(6).build();
        body.append(&area);
        body.append(&paints);
        body.append(&foot);
        view.set_content(Some(&body));

        for (button, tool) in [(&crop, Tool::Crop), (&draw, Tool::Draw)] {
            let other = if tool == Tool::Crop { &draw } else { &crop }.downgrade();
            let (board, paints) = (board.clone(), paints.downgrade());
            button.connect_toggled(move |button| {
                if button.is_active() {
                    board.tool.set(tool);
                    other.upgrade().iter().for_each(|other| other.set_active(false));
                } else if board.tool.get() == tool {
                    board.tool.set(Tool::Look);
                }
                let draws = board.tool.get() == Tool::Draw;
                paints.upgrade().iter().for_each(|paints| paints.set_reveal_child(draws));
                board.show_part();
            });
        }
        let (own, told) = (board.clone(), changed.clone());
        turn.connect_clicked(move |_| {
            own.turn();
            told();
        });
        let (own, told) = (board.clone(), changed.clone());
        let back = move || {
            // The line that is being drawn is not over yet, or all of it is on its way already.
            if own.hand.upgrade().is_some_and(|hand| hand.is_active())
                || own.area.upgrade().is_some_and(|area| !area.is_sensitive())
            {
                return;
            }
            own.sketch.borrow_mut().lines.pop();
            own.area.upgrade().iter().for_each(WidgetExt::queue_draw);
            told();
        };
        let press = back.clone();
        undo.connect_clicked(move |_| press());
        // Whatever the layout of the keyboard is.
        let keys = gtk::ShortcutController::new();
        let (deeds, act) = (gio::SimpleActionGroup::new(), gio::SimpleAction::new("undo", None));
        act.connect_activate(move |_, _| back());
        deeds.add_action(&act);
        window.insert_action_group("sketch", Some(&deeds));
        let trigger = gtk::ShortcutTrigger::parse_string("<Control>z|<Meta>z");
        let act = gtk::NamedAction::new("sketch.undo");
        keys.add_shortcut(gtk::Shortcut::new(trigger, Some(act)));
        window.add_controller(keys);

        let (app, whole) = (Rc::downgrade(self), view.downgrade());
        window.connect_close_attempt(move |window| {
            // On its way already: it is too late to close without sending.
            if whole.upgrade().is_some_and(|whole| !whole.is_sensitive()) {
                return;
            }
            let (Some(app), window) = (app.upgrade(), window.downgrade()) else { return };
            let text = tr("The changes to the photo will be lost.");
            app.sure(tr("Close without sending?"), text, tr("Close"), move |_, _| {
                window.upgrade().iter().for_each(AdwDialogExt::force_close);
            });
        });
        let (app, page, whole) = (Rc::downgrade(self), window.downgrade(), view.downgrade());
        send.connect_clicked(move |_| {
            let (Some(app), Some(page)) = (app.upgrade(), page.upgrade()) else { return };
            let Some(whole) = whole.upgrade() else { return };
            let Some(client) = app.client() else { return };
            // The file itself keeps more of its quality than what was drawn anew.
            let touched = board.sketch.borrow().touched();
            let drawn = touched.then(|| board.sketch.borrow().render());
            if drawn.as_ref().is_some_and(Option::is_none) {
                return app.toast(tr("Damaged photo"));
            }
            let (raw, once) = (raw.clone(), once.is_active());
            let work = move || {
                let (photo, kind) = match drawn.flatten() {
                    Some(photo) => prepare_picture(photo)?,
                    None => prepare_photo(&raw)?,
                };
                client.answer_media(id, to, photo, kind, once)
            };
            // Nothing is lost if it cannot go: the page stays and says why.
            page.set_can_close(false);
            let told = changed.clone();
            whole.set_sensitive(false);
            let whole = whole.downgrade();
            app.sends(work, move |app, done| {
                // Gone, it stays deaf: the second press of a double one would send the photo again while the page is closing.
                if done.is_ok() {
                    page.force_close();
                } else {
                    whole.upgrade().iter().for_each(|whole| whole.set_sensitive(true));
                    told();
                }
                app.answered(done, id, to);
            });
        });
        let next = self.act(App::next_photo);
        window.connect_closed(move |_| next());
        window.set_default_widget(Some(&send));
        window.set_focus(Some(&send));
        window.present(Some(&self.window));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_goes_along_with_the_turn() {
        // A quarter clockwise: what is seen on the right was above.
        let (x, y) = unturned((70.0, 50.0), (100.0, 100.0), FRAC_PI_2);
        assert!((x - 50.0).abs() < 1e-9 && (y - 30.0).abs() < 1e-9, "{x} {y}");
        assert_eq!(unturned((7.0, 9.0), (100.0, 40.0), 0.0), (7.0, 9.0));
    }
}
