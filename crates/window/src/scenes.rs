//! The little films of the first start, the same as on the phone, and the screen they are shown on. A film goes from 0 to 1,
//! and its last frame says the same as the whole. The field is 100 by 100.

use std::cell::{Cell, RefCell};
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

use adw::prelude::*;
use gtk::cairo::{Context, LineCap, LineJoin};

type Spot = (f64, f64);

struct Colors {
    primary: u32,
    on_primary: u32,
    good: u32,
    on_good: u32,
    secondary: u32,
    tertiary: u32,
    on_tertiary: u32,
    bad: u32,
    on_bad: u32,
    error: u32,
    surface: u32,
}

/// The colours of the app on the phone.
const LIGHT: Colors = Colors {
    primary: 0x0E_5A52,
    on_primary: 0xFF_FFFF,
    good: 0xBF_EBDD,
    on_good: 0x05_302B,
    secondary: 0xB2_3C0B,
    tertiary: 0x73_5600,
    on_tertiary: 0xFF_FFFF,
    bad: 0xFF_E08A,
    on_bad: 0x26_1B00,
    error: 0xB3_261E,
    surface: 0xF4_F6F3,
};
const DARK: Colors = Colors {
    primary: 0x7F_E0C3,
    on_primary: 0x00_382F,
    good: 0x0F_5148,
    on_good: 0xBF_F3E3,
    secondary: 0xFF_B08A,
    tertiary: 0xF2_CC5B,
    on_tertiary: 0x3D_2F00,
    bad: 0x57_4400,
    on_bad: 0xFF_E49A,
    error: 0xF2_B8B5,
    surface: 0x0D_1211,
};

/// How much of the way between two moments is behind, soft at both ends.
fn part(t: f64, from: f64, to: f64) -> f64 {
    let x = ((t - from) / (to - from)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The same with a leap over the end and back.
fn pop(t: f64, from: f64, to: f64) -> f64 {
    let x = ((t - from) / (to - from)).clamp(0.0, 1.0) - 1.0;
    1.0 + 2.7 * x * x * x + 1.7 * x * x
}

fn between(from: Spot, to: Spot, way: f64) -> Spot {
    (from.0 + (to.0 - from.0) * way, from.1 + (to.1 - from.1) * way)
}

fn channels(color: u32) -> [f64; 3] {
    [16, 8, 0].map(|shift| f64::from(color >> shift & 0xFF) / 255.0)
}

struct Field<'a> {
    cr: &'a Context,
    c: &'a Colors,
}

impl Field<'_> {
    fn ink(&self, color: u32, alpha: f64) {
        let [red, green, blue] = channels(color);
        self.cr.set_source_rgba(red, green, blue, alpha);
    }

    fn fill(&self, color: u32) {
        self.ink(color, 1.0);
        let _ = self.cr.fill();
    }

    fn stroke(&self, color: u32, alpha: f64, width: f64) {
        self.ink(color, alpha);
        self.cr.set_line_width(width);
        let _ = self.cr.stroke();
    }

    /// Lines from one spot to the next.
    fn line(&self, spots: &[Spot]) {
        self.cr.new_path();
        spots.iter().for_each(|(x, y)| self.cr.line_to(*x, *y));
    }

    fn bar(&self, color: u32, alpha: f64, from: Spot, to: Spot, width: f64) {
        self.line(&[from, to]);
        self.stroke(color, alpha, width);
    }

    /// Left, top, right, bottom.
    fn frame(&self, [left, top, right, bottom]: [f64; 4], round: f64) {
        self.cr.new_path();
        let corners = [(right, top), (right, bottom), (left, bottom), (left, top)];
        for ((x, y), turn) in corners.into_iter().zip([-0.25, 0.0, 0.25, 0.5]) {
            let (dx, dy) =
                (if x > left { -round } else { round }, if y > top { -round } else { round });
            self.cr.arc(x + dx, y + dy, round, turn * TAU, (turn + 0.25) * TAU);
        }
        self.cr.close_path();
    }

    fn card(&self, color: u32, at: [f64; 4], round: f64) {
        self.frame(at, round);
        self.fill(color);
    }

    fn dot(&self, color: u32, alpha: f64, radius: f64, (x, y): Spot) {
        self.cr.new_path();
        self.cr.arc(x, y, radius.max(0.0), 0.0, TAU);
        self.ink(color, alpha);
        let _ = self.cr.fill();
    }

    /// Two bent lines from the left corner of an eye to the right one and back.
    fn lids(&self, upper: f64) {
        self.cr.new_path();
        self.cr.move_to(12.0, 52.0);
        self.bend((12.0, 52.0), (50.0, upper), (88.0, 52.0));
        self.bend((88.0, 52.0), (50.0, 92.0), (12.0, 52.0));
        self.cr.close_path();
    }

    fn bend(&self, from: Spot, over: Spot, to: Spot) {
        let ((ax, ay), (bx, by)) = (between(from, over, 2.0 / 3.0), between(to, over, 2.0 / 3.0));
        self.cr.curve_to(ax, ay, bx, by, to.0, to.1);
    }

    /// Draws something larger or smaller and turned about a spot. Cairo refuses to go on after a size of nothing.
    fn sized(&self, (wide, high): Spot, turn: f64, (x, y): Spot, draw: impl FnOnce()) {
        if wide < 0.01 || high < 0.01 || self.cr.save().is_err() {
            return;
        }
        self.cr.translate(x, y);
        self.cr.rotate(turn * PI / 180.0);
        self.cr.scale(wide, high);
        self.cr.translate(-x, -y);
        draw();
        let _ = self.cr.restore();
    }
}

const MIDDLE: Spot = (50.0, 50.0);

fn around(angle: f64, far: f64) -> Spot {
    let (sin, cos) = (angle * PI / 180.0).sin_cos();
    (50.0 + far * cos, 50.0 + far * sin)
}

/// Something bright falls over a conversation, is struck out and drops away.
fn no_ads(f: &Field, t: f64) {
    let c = f.c;
    let said = [[14.0, 24.0, 62.0, 40.0], [36.0, 46.0, 86.0, 62.0], [14.0, 68.0, 50.0, 82.0]];
    for (i, at) in said.into_iter().enumerate() {
        let late = i as f64 * 0.07;
        let grown = pop(t, late, 0.25 + late);
        let (color, side) = if i == 1 { (c.secondary, at[2]) } else { (c.primary, at[0]) };
        f.sized((grown, grown), 0.0, (side, at[3]), || f.card(color, at, 8.0));
    }
    let (falls, struck, gone) = (pop(t, 0.25, 0.45), part(t, 0.5, 0.62), part(t, 0.68, 1.0));
    if falls < 0.01 || f.cr.save().is_err() {
        return;
    }
    f.cr.translate(0.0, -90.0 * (1.0 - falls) + 80.0 * gone);
    f.sized((1.0 - gone, 1.0 - gone), -6.0 + 40.0 * gone, MIDDLE, || {
        f.card(c.tertiary, [16.0, 24.0, 84.0, 74.0], 7.0);
        f.card(c.on_tertiary, [24.0, 32.0, 44.0, 52.0], 4.0);
        for (y, right) in [(35.0, 74.0), (43.0, 68.0), (51.0, 76.0)] {
            f.bar(c.on_tertiary, 1.0, (52.0, y), (right, y), 3.0);
        }
        f.card(c.on_tertiary, [24.0, 60.0, 60.0, 67.0], 3.5);
        if struck > 0.0 {
            let from = (12.0, 80.0);
            f.bar(c.error, 1.0, from, between(from, (88.0, 18.0), struck), 6.0);
        }
    });
    let _ = f.cr.restore();
}

/// An eye looks about and closes.
fn no_eyes(f: &Field, t: f64) {
    let c = f.c;
    let open = pop(t, 0.0, 0.2).min(1.0) * (1.0 - part(t, 0.6, 0.82));
    if open > 0.02 {
        // The lower lid stays where it is, the upper one comes down to it.
        let upper = 52.0 - 52.0 * open;
        f.lids(upper);
        f.fill(c.surface);
        let look = part(t, 0.18, 0.32) - 2.0 * part(t, 0.36, 0.5) + part(t, 0.52, 0.62);
        let at = (50.0 + 11.0 * look, 52.0);
        f.sized((1.0, open), 0.0, (50.0, 56.0), || {
            f.dot(c.primary, 1.0, 14.0, at);
            f.dot(c.secondary, 1.0, 6.0, at);
        });
        f.lids(upper);
        return f.stroke(c.primary, 1.0, 5.0);
    }
    f.cr.new_path();
    f.cr.move_to(12.0, 52.0);
    f.bend((12.0, 52.0), (50.0, 92.0), (88.0, 52.0));
    f.stroke(c.primary, 1.0, 6.0);
    let long = pop(t, 0.8, 1.0);
    for (x, y, way) in
        [(24.0, 63.0, -7.0), (41.0, 71.0, -3.0), (59.0, 71.0, 3.0), (76.0, 63.0, 7.0)]
    {
        f.bar(c.primary, 1.0, (x, y), (x + way * long, y + 12.0 * long), 5.0);
    }
}

/// The lines of a questionnaire shrink to nothing, and a key is left.
fn no_forms(f: &Field, t: f64) {
    let c = f.c;
    for i in 0..3 {
        let i = f64::from(i);
        let gone = part(t, 0.36 + i * 0.09, 0.52 + i * 0.09);
        let here = pop(t, i * 0.06, 0.2 + i * 0.06) * (1.0 - gone);
        if here > 0.01 {
            let y = 28.0 + i * 22.0;
            f.dot(c.secondary, 1.0, 7.0 * here, (20.0, y));
            let right = 34.0 + (52.0 - i * 9.0) * here;
            f.bar(c.primary, 1.0, (34.0, y), (right, y), 8.0 * here.min(1.0));
        }
    }
    let key = pop(t, 0.68, 0.95);
    f.sized((key, key), -35.0 * key, MIDDLE, || {
        f.cr.new_path();
        f.cr.arc(30.0, 50.0, 13.0, 0.0, TAU);
        f.stroke(c.primary, 1.0, 8.0);
        for (from, to) in [
            ((44.0, 50.0), (84.0, 50.0)),
            ((70.0, 50.0), (70.0, 62.0)),
            ((83.0, 50.0), (83.0, 60.0)),
        ] {
            f.bar(c.primary, 1.0, from, to, 8.0);
        }
        f.dot(c.secondary, 1.0, 4.0, (30.0, 50.0));
    });
}

/// Everybody hangs on one middle; it goes, and they hold on to each other.
fn no_centre(f: &Field, t: f64) {
    let c = f.c;
    let all: [Spot; 6] = std::array::from_fn(|i| around(i as f64 * 60.0 - 90.0, 36.0));
    let (left, joined) = (1.0 - part(t, 0.38, 0.56), part(t, 0.5, 0.85));
    for (i, one) in all.into_iter().enumerate() {
        let late = i as f64 * 0.03;
        let near = part(t, 0.1 + late, 0.3 + late) * left;
        if near > 0.01 {
            f.bar(c.on_good, 0.6 * left, MIDDLE, between(MIDDLE, one, near), 2.5);
        }
    }
    for (step, alpha, width) in [(1, 1.0, 3.0), (2, 0.45, 2.0)] {
        let others = all.iter().cycle().skip(step);
        for (one, other) in all.into_iter().zip(others).filter(|_| joined > 0.01) {
            f.bar(c.primary, alpha, one, between(one, *other, joined), width);
        }
    }
    f.dot(c.error, 1.0, 13.0 * pop(t, 0.0, 0.18) * left, MIDDLE);
    for (i, one) in all.into_iter().enumerate() {
        let (late, color) = (i as f64 * 0.03, if i % 3 == 0 { c.secondary } else { c.primary });
        f.dot(color, 1.0, 7.5 * pop(t, 0.08 + late, 0.3 + late), one);
    }
}

/// A lock snaps shut, and two rings close around it: the classical cipher and the one that withstands a quantum computer.
fn strong(f: &Field, t: f64) {
    let c = f.c;
    let (here, shut) = (pop(t, 0.0, 0.22), pop(t, 0.3, 0.48));
    f.sized((here, here), 0.0, (50.0, 55.0), || {
        let up = 44.0 - 11.0 * (1.0 - shut);
        f.line(&[(38.0, up + 6.0), (38.0, up - 6.0)]);
        f.cr.curve_to(38.0, up - 23.0, 62.0, up - 23.0, 62.0, up - 6.0);
        f.cr.line_to(62.0, if shut > 0.6 { up + 6.0 } else { up });
        f.stroke(c.primary, 1.0, 6.0);
        f.card(c.primary, [29.0, 46.0, 71.0, 77.0], 8.0);
        f.dot(c.good, 1.0, 4.5, (50.0, 59.0));
        f.bar(c.good, 1.0, (50.0, 61.0), (50.0, 67.0), 3.5);
    });
    let rings = [(44.0, c.secondary, -0.25, 0.48, 0.85), (50.0, c.primary, 0.25, 0.6, 1.0)];
    for (far, color, turn, from, to) in rings {
        let round = part(t, from, to);
        if round > 0.01 {
            f.cr.new_path();
            f.cr.arc(50.0, 54.0, far, turn * TAU, (turn + round) * TAU);
            f.stroke(color, 1.0, 3.0);
        }
    }
}

/// A letter goes from one stop to another and rests at each.
fn slow(f: &Field, t: f64) {
    let c = f.c;
    let stops = [(8.0, 66.0), (29.0, 32.0), (50.0, 66.0), (71.0, 32.0), (92.0, 66.0)];
    f.line(&stops);
    f.cr.set_dash(&[1.0, 6.0], 0.0);
    f.stroke(c.on_bad, 0.35, 2.5);
    f.cr.set_dash(&[], 0.0);
    let legs: [f64; 4] = std::array::from_fn(|i| {
        let late = i as f64 * 0.21;
        part(t, 0.12 + late, 0.28 + late)
    });
    let [mut at, ..] = stops;
    for ([from, to], done) in stops.array_windows().zip(legs).filter(|(_, done)| *done > 0.0) {
        at = between(*from, *to, done);
        f.bar(c.secondary, 1.0, *from, at, 3.5);
    }
    for (i, (stop, [come, left])) in (1..).zip(stops.iter().skip(1).zip(legs.array_windows())) {
        let late = f64::from(i) * 0.02;
        let here = pop(t, late, 0.14 + late);
        // It swells when the letter is in it.
        let rests = come * (1.0 - left);
        for (radius, color) in [(9.5, c.tertiary), (6.5, c.bad), (3.5, c.tertiary)] {
            f.dot(color, 1.0, (radius + rests * 1.5) * here, *stop);
        }
    }
    let (x, y) = at;
    f.card(c.primary, [x - 9.0, y - 6.5, x + 9.0, y + 6.5], 2.5);
    f.line(&[(x - 7.0, y - 4.0), (x, y + 1.5), (x + 7.0, y - 4.0)]);
    f.stroke(c.on_primary, 1.0, 1.8);
}

/// The device stays in touch by itself, wave after wave, and its charge runs down.
fn hungry(f: &Field, t: f64) {
    let c = f.c;
    let here = pop(t, 0.0, 0.18);
    let left = 1.0 - 0.78 * part(t, 0.2, 0.9);
    f.sized((here, here), 0.0, (50.0, 62.0), || {
        f.frame([14.0, 44.0, 80.0, 80.0], 9.0);
        f.stroke(c.primary, 1.0, 5.0);
        f.card(c.primary, [84.0, 55.0, 90.0, 69.0], 3.0);
        let color = if left > 0.35 { c.primary } else { c.error };
        f.card(color, [21.0, 51.0, 21.0 + 52.0 * left, 73.0], 4.0);
    });
    for i in 0..3 {
        let i = f64::from(i);
        // Three times over; the last wave stays.
        let out = if t > 0.85 { 1.0 } else { (t * 3.5 - i * 0.22).rem_euclid(1.0) };
        f.cr.new_path();
        f.cr.arc(47.0, 34.0, 8.0 + i * 8.0, 0.625 * TAU, 0.875 * TAU);
        f.stroke(c.secondary, here.clamp(0.0, 1.0) * out, 3.5);
    }
}

/// A small letter gets one wrapping after another, and all of it goes up and down the wire.
fn heavy(f: &Field, t: f64) {
    let c = f.c;
    // The innermost has the colour of the ground: it is the gap inside the first wrapping.
    for (i, from, color) in [(2.0, 0.48, c.tertiary), (1.0, 0.26, c.secondary), (0.0, 0.26, c.bad)]
    {
        let (on, w, h) = (pop(t, from, from + 0.18), 16.0 + i * 7.5, 12.0 + i * 7.5);
        let at = [50.0 - w, 50.0 - h, 50.0 + w, 50.0 + h];
        f.sized((on, on), 0.0, MIDDLE, || f.card(color, at, 5.0 + i * 2.0));
    }
    let here = pop(t, 0.02, 0.2);
    f.sized((here, here), 0.0, MIDDLE, || {
        f.card(c.primary, [39.0, 42.0, 61.0, 58.0], 3.0);
        f.line(&[(41.5, 45.0), (50.0, 52.0), (58.5, 45.0)]);
        f.stroke(c.on_primary, 1.0, 2.0);
    });
    let long = 40.0 * part(t, 0.6, 0.9);
    if long < 1.0 {
        return;
    }
    for (x, tail, tip, back) in [(6.0, 70.0, 70.0 - long, 8.0), (94.0, 30.0, 30.0 + long, -8.0)] {
        f.bar(c.primary, 1.0, (x, tail), (x, tip), 4.5);
        f.line(&[(x - 6.0, tip + back), (x, tip), (x + 6.0, tip + back)]);
        f.stroke(c.primary, 1.0, 4.5);
    }
}

/// A field of empty places, and a few of them light up around us.
fn few(f: &Field, t: f64) {
    let c = f.c;
    let place = |i: u32| (14.0 + f64::from(i % 5) * 18.0, 14.0 + f64::from(i / 5) * 18.0);
    for i in 0..25 {
        let late = f64::from(i) * 0.008;
        f.dot(c.on_bad, 0.22, 3.0 * pop(t, late, 0.15 + late), place(i));
    }
    for (late, one) in [(0.0, 6), (0.1, 8), (0.2, 16), (0.3, 19)] {
        let found = part(t, 0.35 + late, 0.55 + late);
        if found > 0.01 {
            f.bar(c.primary, 0.5, place(12), between(place(12), place(one), found), 2.0);
            f.dot(c.primary, 1.0, 6.5 * pop(t, 0.45 + late, 0.65 + late), place(one));
        }
    }
    f.dot(c.secondary, 1.0, 9.0 * pop(t, 0.18, 0.38), place(12));
}

type Scene = fn(&Field, f64);

/// In the order of `facts()`: the film, whether it is a good thing, and the shape of the screen, so many waves of such a depth.
const FILMS: [(Scene, bool, f64, f64); 9] = [
    (no_ads, true, 9.0, 0.07),
    (no_eyes, true, 6.0, 0.08),
    (no_forms, true, 12.0, 0.05),
    (no_centre, true, 4.0, 0.16),
    (strong, true, 7.0, 0.07),
    (slow, false, 4.0, 0.1),
    (hungry, false, 9.0, 0.07),
    (heavy, false, 6.0, 0.08),
    (few, false, 8.0, 0.12),
];

/// One frame: film `at` at the moment `t`, while the screen has come so far from the shape and the colour of `before`.
fn frame(cr: &Context, side: f64, dark: bool, (before, at): (usize, usize), t: f64, turned: f64) {
    let (Some(from), Some(to)) = (FILMS.get(before), FILMS.get(at)) else { return };
    let c = if dark { &DARK } else { &LIGHT };
    cr.scale(side / 100.0, side / 100.0);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    for step in 0..180 {
        let angle = f64::from(step) * TAU / 180.0;
        let far = |(_, _, waves, deep): &(Scene, bool, f64, f64)| {
            0.98 - deep * (1.0 - (angle * waves).cos())
        };
        let far = far(from) + (far(to) - far(from)) * turned;
        let (sin, cos) = angle.sin_cos();
        cr.line_to(50.0 + 50.0 * far * sin, 50.0 - 50.0 * far * cos);
    }
    cr.close_path();
    let (field, ground) = (Field { cr, c }, |good| if good { c.good } else { c.bad });
    field.ink(ground(from.1), 1.0);
    let _ = cr.fill_preserve();
    field.ink(ground(to.1), turned.clamp(0.0, 1.0));
    let _ = cr.fill();
    cr.translate(21.0, 21.0);
    cr.scale(0.58, 0.58);
    to.0(&field, t);
}

/// How long a film is, and the pause after it, in milliseconds.
const FILM: f64 = 2600.0;
const PAUSE: f64 = 1400.0;

/// Where the films are shown: with every new one the screen itself takes another shape.
pub struct Screen {
    pub area: gtk::DrawingArea,
    /// The film before and the one now.
    at: Cell<(usize, usize)>,
    film: Cell<f64>,
    turned: Cell<f64>,
    playing: RefCell<Vec<adw::Animation>>,
}

impl Screen {
    pub fn new() -> Rc<Self> {
        let area = gtk::DrawingArea::builder().content_width(220).content_height(220);
        let area = area.halign(gtk::Align::Center).valign(gtk::Align::Center);
        let area = area.accessible_role(gtk::AccessibleRole::Presentation).build();
        let screen = Rc::new(Self {
            area,
            at: Cell::default(),
            film: Cell::default(),
            turned: Cell::new(1.0),
            playing: RefCell::default(),
        });
        let weak = Rc::downgrade(&screen);
        screen.area.set_draw_func(move |_, cr, width, height| {
            let Some(screen) = weak.upgrade() else { return };
            let side = f64::from(width.min(height));
            cr.translate((f64::from(width) - side) / 2.0, (f64::from(height) - side) / 2.0);
            let dark = adw::StyleManager::default().is_dark();
            frame(cr, side, dark, screen.at.get(), screen.film.get(), screen.turned.get());
        });
        screen
    }

    /// Shows a film from its beginning. Where animations are switched off, its last frame at once. `then` comes after a pause,
    /// and only where something moved at all.
    pub fn show(self: &Rc<Self>, at: usize, then: impl Fn() + 'static) {
        // Paused and not skipped: one skipped says that it has ended.
        self.playing.take().iter().for_each(adw::Animation::pause);
        self.at.set((self.at.get().1, at));
        // The animations set this only in the next frame, and this one would show the end.
        self.film.set(0.0);
        self.turned.set(0.0);
        let sets = |set: fn(&Self, f64)| {
            let weak = Rc::downgrade(self);
            adw::CallbackAnimationTarget::new(move |value| {
                if let Some(screen) = weak.upgrade() {
                    set(&screen, value);
                    screen.area.queue_draw();
                }
            })
        };
        let length = FILM + PAUSE;
        let film = sets(|screen, value| screen.film.set(value.min(1.0)));
        let film = adw::TimedAnimation::new(&self.area, 0.0, length / FILM, length as u32, film);
        film.set_easing(adw::Easing::Linear);
        let weak = self.area.downgrade();
        film.connect_done(move |_| {
            // Hidden, it is over at once as well.
            let moved =
                |area: &gtk::DrawingArea| area.is_mapped() && adw::is_animations_enabled(area);
            if weak.upgrade().is_some_and(|area| moved(&area)) {
                then();
            }
        });
        let turn = sets(|screen, value| screen.turned.set(value));
        let spring = adw::SpringParams::new(0.6, 1.0, 120.0);
        let turn = adw::SpringAnimation::new(&self.area, 0.0, 1.0, spring, turn);
        let playing = [film.upcast::<adw::Animation>(), turn.upcast()];
        playing.iter().for_each(adw::Animation::play);
        self.playing.replace(playing.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::cairo::{Format, ImageSurface};

    /// Every film moves, ends with a picture and never brings the canvas into a state in which nothing is drawn any more.
    #[test]
    fn films() {
        let shot = |at: usize, t: f64, dark: bool| {
            let mut surface = ImageSurface::create(Format::ARgb32, 200, 200).unwrap();
            let cr = Context::new(&surface).unwrap();
            frame(&cr, 200.0, dark, (at.saturating_sub(1), at), t, 1.0);
            cr.status().unwrap();
            drop(cr);
            let data = surface.data().unwrap().to_vec();
            if let Ok(dir) = std::env::var("MSGR_FILMS") {
                let name = format!("{dir}/{at}-{:03.0}-{dark}.png", t * 100.0);
                let dot = |x, y| {
                    let i = (y * 200 + x) as usize * 4;
                    image::Rgba([data[i + 2], data[i + 1], data[i], data[i + 3]])
                };
                image::RgbaImage::from_fn(200, 200, dot).save(name).unwrap();
            }
            data
        };
        for at in 0..FILMS.len() {
            for dark in [false, true] {
                let frames: Vec<_> =
                    (0..=20).map(|i| shot(at, f64::from(i) / 20.0, dark)).collect();
                let moves = frames.windows(2).filter(|pair| pair[0] != pair[1]).count();
                assert!(moves > 12, "film {at} stands still: {moves}");
                assert!(frames[0] != frames[20], "film {at} ends as it began");
            }
        }
    }
}
