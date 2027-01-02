//! Small drawings: the ticks of a letter, the ring of a file on its way and the emblem that shows the connection.

use std::cell::Cell;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::cairo::{Context, LineCap, LineJoin};
use gtk::{glib, gsk};

pub const WAITING: &str = "M8,2.5A5.5,5.5 0 1 1 7.99,2.5ZM8,5V8.2L10.2,9.6";
pub const SENT: &str = "M3,8.5L6.5,12L13,4.5";
pub const DELIVERED: &str = "M0.8,8.5L4.3,12L10.8,4.5M8.2,11L9.2,12L15.7,4.5";
pub const FAILED: &str = "M8,2.5A5.5,5.5 0 1 1 7.99,2.5ZM8,5V8.6M8,10.8V10.9";
/// Letters that disappear: a clock whose last quarter is falling apart.
pub const FADING: &str =
    "M8,2.2A5.8,5.8 0 1 1 2.2,8M2.98,5.1V5.11M5.1,2.98V2.99M8,4.8V8.2L10.3,9.7";
/// How many have seen a post.
pub const SEEN: &str = "M1.2,8Q8,-0.4 14.8,8Q8,16.4 1.2,8ZM8,5.9A2.1,2.1 0 1 1 7.99,5.9Z";
/// The theme has none.
pub const CROP: &str = "M4.5,1V11.5H15M1,4.5H11.5V15";

/// A ball of dry twigs in a field of 32 by 32.
const WEED: &str = "M28.7,19.9C27.9,22.7 25.8,25.6 23.4,27.2C20.9,28.9 17.1,30.2 14.3,29.8C11.5,29.4 8.2,27.1 6.3,24.9C4.3,22.7 2.8,19.4 2.6,16.6C2.4,13.8 3.4,10.0 5.2,7.9C6.9,5.7 10.3,4.2 13.1,3.6C15.9,3.0 19.5,3.0 22.1,4.3C24.6,5.5 27.4,8.2 28.5,10.8C29.6,13.5 29.6,17.2 28.7,19.9ZM29.1,19.3C28.8,20.5 24.8,21.2 22.0,21.3C19.2,21.4 14.9,21.0 12.2,20.0C9.5,19.0 6.8,17.0 5.6,15.4C4.3,13.9 3.3,11.5 4.8,10.6C6.3,9.8 11.3,9.5 14.5,10.1C17.6,10.7 21.2,12.7 23.7,14.2C26.1,15.8 29.4,18.2 29.1,19.3ZM23.2,28.1C21.8,29.1 18.2,28.1 15.9,26.2C13.6,24.3 10.6,19.8 9.2,16.6C7.8,13.5 7.1,9.2 7.7,7.4C8.3,5.5 10.8,5.2 12.8,5.8C14.7,6.4 17.4,8.8 19.3,11.2C21.2,13.6 23.5,17.5 24.2,20.4C24.8,23.2 24.6,27.1 23.2,28.1ZM13.2,26.9C11.5,26.3 9.8,24.3 9.3,21.8C8.8,19.3 9.3,14.6 10.4,11.9C11.5,9.2 14.0,6.6 15.9,5.6C17.8,4.6 20.5,4.3 21.7,5.8C22.9,7.4 23.5,11.7 23.2,15.0C22.9,18.3 21.3,23.7 19.6,25.7C18.0,27.7 14.9,27.6 13.2,26.9ZM5.1,22.5C4.1,20.5 4.2,17.1 5.8,14.7C7.3,12.2 11.4,9.2 14.5,7.9C17.6,6.7 22.2,6.0 24.3,6.9C26.5,7.8 27.8,10.9 27.4,13.2C27.0,15.5 24.6,18.7 22.0,20.9C19.4,23.1 14.8,26.2 12.0,26.4C9.1,26.7 6.1,24.4 5.1,22.5ZM24.6,13.3C25.3,13.9 27.5,15.7 28.6,16.6C29.7,17.6 30.8,18.7 31.3,19.1M23.7,20.6C23.8,21.4 24.0,24.3 24.0,25.7C24.0,27.2 24.0,28.8 24.0,29.4M17.7,24.8C17.1,25.4 15.1,27.4 14.0,28.4C12.9,29.4 11.7,30.5 11.3,30.9M11.3,23.7C10.4,23.7 7.6,23.8 6.1,23.9C4.7,23.9 3.1,23.8 2.5,23.8M7.1,17.4C6.5,16.8 4.6,14.7 3.6,13.6C2.7,12.5 1.7,11.3 1.3,10.8M9.5,9.8C9.6,8.9 10.1,6.1 10.4,4.7C10.7,3.3 11.1,1.7 11.3,1.1M16.0,7.0C16.7,6.5 19.1,4.9 20.3,4.2C21.6,3.4 23.0,2.6 23.5,2.3";

/// The emblem of the app, 72 points wide: three figures, one in another.
const EMBLEM: [(&str, [f64; 3]); 3] = [
    (
        "M31.26,6.48Q36,3 40.74,6.48Q45.48,9.95 51.35,10.34Q57.21,10.72 58.61,16.43Q60.01,22.14 64.25,26.2Q68.5,30.27 65.9,35.54Q63.3,40.81 63.94,46.66Q64.58,52.5 59.2,54.87Q53.82,57.23 50.55,62.12Q47.29,67.01 41.64,65.36Q36,63.72 30.36,65.36Q24.71,67.01 21.45,62.12Q18.18,57.23 12.8,54.87Q7.42,52.5 8.06,46.66Q8.7,40.81 6.1,35.54Q3.5,30.27 7.75,26.2Q11.99,22.14 13.39,16.43Q14.79,10.72 20.65,10.34Q26.52,9.95 31.26,6.48Z",
        [0.749, 0.922, 0.867],
    ),
    (
        "M31.51,17.01Q36,13.56 40.49,17.01Q44.98,20.45 50.2,22.62Q55.43,24.78 54.69,30.39Q53.95,36 54.69,41.61Q55.43,47.22 50.2,49.38Q44.98,51.55 40.49,54.99Q36,58.44 31.51,54.99Q27.02,51.55 21.8,49.38Q16.57,47.22 17.31,41.61Q18.05,36 17.31,30.39Q16.57,24.78 21.8,22.62Q27.02,20.45 31.51,17.01Z",
        [0.055, 0.353, 0.322],
    ),
    (
        "M33.39,28.11Q36,25.44 38.61,28.11Q41.23,30.77 43.89,33.39Q46.56,36 43.89,38.61Q41.23,41.23 38.61,43.89Q36,46.56 33.39,43.89Q30.77,41.23 28.11,38.61Q25.44,36 28.11,33.39Q30.77,30.77 33.39,28.11Z",
        [1.0, 0.541, 0.357],
    ),
];

/// Draws the emblem into a field of 72 by 72. The figures turn against one another.
pub fn emblem() -> impl Fn(&Context, f64, f64) {
    let figures = EMBLEM.map(|(path, color)| (gsk::Path::parse(path), color));
    move |cr, angle, size| {
        // Cairo refuses to go on after a size of nothing.
        let size = size.max(0.01);
        for ((path, [red, green, blue]), way) in figures.iter().zip([1.0, -2.0, 3.0]) {
            let (Ok(path), Ok(())) = (path, cr.save()) else { continue };
            cr.translate(36.0, 36.0);
            cr.rotate(way * angle);
            cr.scale(size, size);
            cr.translate(-36.0, -36.0);
            path.to_cairo(cr);
            cr.set_source_rgb(*red, *green, *blue);
            let _ = cr.fill();
            let _ = cr.restore();
        }
    }
}

pub fn ink(area: &gtk::DrawingArea, cr: &Context, alpha: f64) {
    let c = area.color();
    let part = |value: f32| f64::from(value);
    cr.set_source_rgba(part(c.red()), part(c.green()), part(c.blue()), part(c.alpha()) * alpha);
}

/// A sign of thin lines in the colour of the text around it.
pub fn sign(path: &str, spoken: &str) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(16).content_height(16);
    let area = area.valign(gtk::Align::Center).halign(gtk::Align::Center);
    let area = area.accessible_role(gtk::AccessibleRole::Img).tooltip_text(spoken).build();
    area.update_property(&[Property::Label(spoken)]);
    let path = gsk::Path::parse(path);
    area.set_draw_func(move |area, cr, _, _| {
        let Ok(path) = &path else { return };
        path.to_cairo(cr);
        ink(area, cr, 1.0);
        cr.set_line_width(1.6);
        cr.set_line_cap(LineCap::Round);
        cr.set_line_join(LineJoin::Round);
        let _ = cr.stroke();
    });
    area
}

/// An icon of the theme by its name, or a sign of ours where the theme has none.
pub fn picture(icon: &str) -> gtk::Widget {
    if icon.ends_with("-symbolic") {
        return gtk::Image::from_icon_name(icon).upcast();
    }
    sign(icon, "").upcast()
}

/// "Once": a one in a circle. Of the circle of a spent one only dashes are left.
pub fn once(spent: bool) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(32).content_height(32);
    let area = area.valign(gtk::Align::Center).accessible_role(gtk::AccessibleRole::Presentation);
    let area = area.css_classes([if spent { "dim-label" } else { "accent" }]).build();
    area.set_draw_func(move |area, cr, _, _| {
        ink(area, cr, 1.0);
        cr.set_line_width(2.0);
        cr.set_line_cap(LineCap::Round);
        cr.set_line_join(LineJoin::Round);
        cr.move_to(13.4, 12.6);
        cr.line_to(16.6, 10.4);
        cr.line_to(16.6, 21.6);
        let _ = cr.stroke();
        if spent {
            // Twelve dashes on the way round.
            let step = TAU * 13.0 / 12.0;
            cr.set_dash(&[step * 0.35, step * 0.65], 0.0);
        }
        cr.arc(16.0, 16.0, 13.0, 0.0, TAU);
        let _ = cr.stroke();
    });
    area
}

/// Draws the area in every frame while `moving` says so. Not at all where animations are switched off. What comes back wakes
/// it after a rest: a clock that is asked for frames never sleeps.
fn live(area: &gtk::DrawingArea, moving: impl Fn(f64) -> bool + 'static) -> Rc<dyn Fn()> {
    let (moving, runs, weak) = (Rc::new(moving), Rc::new(Cell::new(false)), area.downgrade());
    let wake: Rc<dyn Fn()> = Rc::new(move || {
        let Some(area) = weak.upgrade().filter(WidgetExt::is_mapped) else { return };
        if runs.replace(true) {
            return;
        }
        let (moving, runs, before) = (moving.clone(), runs.clone(), Cell::new(None));
        area.add_tick_callback(move |area, clock| {
            let now = clock.frame_time() as f64 / 1e6;
            let past = now - before.replace(Some(now)).unwrap_or(now);
            if area.is_mapped() && adw::is_animations_enabled(area) && moving(past) {
                area.queue_draw();
                return glib::ControlFlow::Continue;
            }
            runs.set(false);
            glib::ControlFlow::Break
        });
    });
    let mapped = wake.clone();
    area.connect_map(move |_| mapped());
    wake
}

/// A value that flows to where it is sent. It says so to the area.
fn flowing(area: &gtk::DrawingArea, value: &Rc<Cell<f64>>, ms: u32) -> adw::TimedAnimation {
    let (weak, value, now) = (area.downgrade(), value.clone(), value.get());
    let target = adw::CallbackAnimationTarget::new(move |now| {
        value.set(now);
        weak.upgrade().iter().for_each(WidgetExt::queue_draw);
    });
    adw::TimedAnimation::new(area, now, now, ms, target)
}

pub fn flow(way: &adw::TimedAnimation, to: f64) {
    if way.value_to() != to {
        way.set_value_from(way.value());
        way.set_value_to(to);
        way.play();
    }
}

/// Seconds without a step after which a ring rests: the other side may be away for days.
const REST: f64 = 20.0;

/// How much of a file has gone: the ring turns, so it is seen to live between two steps as well. The second value takes it
/// to the next one, see `flow`.
pub fn ring(part: f64) -> (gtk::DrawingArea, adw::TimedAnimation) {
    let area = gtk::DrawingArea::builder().content_width(44).content_height(44);
    let area = area.accessible_role(gtk::AccessibleRole::Presentation).build();
    let (part, turn) = (Rc::new(Cell::new(part)), Rc::new(Cell::new(0.0)));
    let way = flowing(&area, &part, 400);
    let angle = turn.clone();
    area.set_draw_func(move |area, cr, width, height| {
        lap(area, cr, f64::from(width.min(height)), part.get(), angle.get());
    });
    let (steps, still) = (way.downgrade(), Cell::new(0.0));
    let wake = live(&area, move |past| {
        let step = steps.upgrade().is_some_and(|w| w.state() == adw::AnimationState::Playing);
        still.set(if step { 0.0 } else { still.get() + past });
        turn.set((turn.get() + past * 2.4) % TAU);
        still.get() < REST
    });
    way.connect_state_notify(move |_| wake());
    (area, way)
}

/// A part of a circle, and a pale whole one under it. Something of it is always seen.
fn lap(area: &gtk::DrawingArea, cr: &Context, side: f64, part: f64, angle: f64) {
    let (middle, width) = (side / 2.0, (side / 14.0).max(2.0));
    let round = middle - width / 2.0;
    cr.set_line_width(width);
    cr.set_line_cap(LineCap::Round);
    cr.arc(middle, middle, round, 0.0, TAU);
    ink(area, cr, 0.25);
    let _ = cr.stroke();
    let from = angle - PI / 2.0;
    cr.arc(middle, middle, round, from, from + TAU * part.clamp(0.04, 1.0));
    ink(area, cr, 1.0);
    let _ = cr.stroke();
}

/// How long a tumbleweed is on its way, and how long nothing but the wind is there after it, in seconds.
const ROLLS: (f64, f64) = (3.6, 1.6);

/// Nobody is here: a tumbleweed rolls by. All of it grows with the width it is given. `spoken` is said in its place.
pub fn tumbleweed(spoken: &str) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().name("tumbleweed").hexpand(true).content_height(96);
    let area = area.accessible_role(gtk::AccessibleRole::Img).tooltip_text(spoken).build();
    area.update_property(&[Property::Label(spoken)]);
    // Where nothing moves it lies in the middle.
    let time = Rc::new(Cell::new(ROLLS.0 / 2.0));
    let (now, weed) = (time.clone(), gsk::Path::parse(WEED));
    area.set_draw_func(move |area, cr, width, height| {
        let Ok(weed) = &weed else { return };
        let (width, height) = (f64::from(width), f64::from(height));
        let side = (width * 0.36).min(height * 0.6);
        let (ground, way) = (height * 0.86, now.get() / ROLLS.0);
        cr.set_line_cap(LineCap::Round);
        cr.set_line_join(LineJoin::Round);
        // From where one begins to read.
        if area.direction() == gtk::TextDirection::Rtl {
            cr.translate(width, 0.0);
            cr.scale(-1.0, 1.0);
        }
        cr.set_line_width(side / 24.0);
        ink(area, cr, 0.3);
        cr.move_to(width * 0.08, ground);
        cr.line_to(width * 0.92, ground);
        // The wind goes ahead of it and is there without it too.
        for (row, lag) in [(0.2, 0.0), (0.34, 0.45), (0.5, 0.8)] {
            let at = (way * 1.3 + lag).fract() * 1.5 - 0.3;
            let (from, till) = (at.clamp(0.06, 0.94), (at + 0.2).clamp(0.06, 0.94));
            if till > from {
                cr.move_to(width * from, height * row);
                cr.line_to(width * till, height * row);
            }
        }
        let _ = cr.stroke();
        if way >= 1.0 {
            return;
        }
        // Three leaps, each lower than the one before.
        let x = (width + side) * way - side / 2.0;
        let leap = (way * PI * 3.0).sin().abs() * (1.0 - way * 0.6) * height * 0.24;
        let ball = ground - side / 2.0 - leap;
        cr.translate(x, ball);
        // It rolls as far as it goes.
        cr.rotate(x / (side / 2.0));
        cr.scale(side / 32.0, side / 32.0);
        cr.translate(-16.0, -16.0);
        weed.to_cairo(cr);
        cr.set_source_rgb(0.725, 0.541, 0.294);
        cr.set_line_width(1.3);
        let _ = cr.stroke();
    });
    live(&area, move |past| {
        time.set((time.get() + past) % (ROLLS.0 + ROLLS.1));
        true
    });
    area
}

/// The emblem as the state of the connection: it turns inside a ring while Tor is being looked for, and rests once found.
pub struct Beacon {
    pub area: gtk::DrawingArea,
    part: adw::TimedAnimation,
    calm: adw::TimedAnimation,
    seeking: Rc<Cell<bool>>,
    wake: Rc<dyn Fn()>,
}

impl Beacon {
    pub fn new(side: i32) -> Self {
        let area = gtk::DrawingArea::builder().content_width(side).content_height(side);
        let area = area.halign(gtk::Align::Center).valign(gtk::Align::Center);
        let area = area.css_classes(["beacon"]);
        let area = area.accessible_role(gtk::AccessibleRole::Presentation).build();
        let (part, calm) = (Rc::new(Cell::new(0.0)), Rc::new(Cell::new(0.0)));
        let (turn, seeking) = (Rc::new(Cell::new(0.0)), Rc::new(Cell::new(false)));
        let ways = (flowing(&area, &part, 900), flowing(&area, &calm, 900));
        let (angle, seeks, rests, figures) =
            (turn.clone(), seeking.clone(), calm.clone(), emblem());
        area.set_draw_func(move |area, cr, width, height| {
            let side = f64::from(width.min(height));
            let calm = rests.get();
            if seeks.get() {
                lap(area, cr, side, part.get(), angle.get() * 1.6);
            }
            // Found: it grows into the place of the ring with a little leap.
            let size = 0.74 + 0.22 * calm + 0.1 * (calm * PI).sin();
            let _ = cr.save();
            cr.scale(side / 72.0, side / 72.0);
            cr.push_group();
            figures(cr, angle.get(), size);
            let _ = cr.pop_group_to_source();
            // Pale while there is nothing to connect to.
            let _ = cr.paint_with_alpha(if seeks.get() { 1.0 } else { 0.4 + 0.6 * calm });
            let _ = cr.restore();
        });
        let (seeks, rests, flows) = (seeking.clone(), calm, ways.1.downgrade());
        let wake = live(&area, move |past| {
            let speed = if seeks.get() { 1.0 } else { rests.get() * (1.0 - rests.get()) };
            turn.set((turn.get() + past * speed) % TAU);
            let flows = flows.upgrade().map(|way| way.state());
            seeks.get() || flows == Some(adw::AnimationState::Playing)
        });
        Self { area, part: ways.0, calm: ways.1, seeking, wake }
    }

    /// `part` — how much of the way to Tor is behind, while it is being looked for.
    pub fn show(&self, part: Option<f64>, found: bool) {
        self.seeking.set(part.is_some());
        flow(&self.part, part.unwrap_or(0.0));
        flow(&self.calm, if found { 1.0 } else { 0.0 });
        self.area.queue_draw();
        (self.wake)();
    }
}
