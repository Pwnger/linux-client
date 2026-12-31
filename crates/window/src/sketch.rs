//! What a person does to a photo before it goes: turns it, cuts it, draws on it.

use std::f64::consts::{FRAC_PI_2, TAU};

use gtk::cairo::{self, Context, Filter, Format, ImageSurface, LineCap, LineJoin, SurfacePattern};
use msgr_core::media::Picture;

/// The core makes photos no bigger than this.
const SENT: f64 = 2048.0;
/// What is shown while the photo is being changed: all of its points would make the window stumble.
const SHOWN: f64 = 1400.0;
/// The smallest part of a side that a cut leaves.
const LEAST: f64 = 0.1;

pub type Place = (f64, f64);

/// A part of the photo. All places are shares of it as it is turned now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

pub const WHOLE: Part = Part { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 };

impl Part {
    pub fn width(&self) -> f64 {
        self.right - self.left
    }

    pub fn height(&self) -> f64 {
        self.bottom - self.top
    }

    /// What is seen on the way from one part to another.
    pub fn toward(&self, other: &Self, share: f64) -> Self {
        let mix = |a: f64, b: f64| a + (b - a) * share;
        Self {
            left: mix(self.left, other.left),
            top: mix(self.top, other.top),
            right: mix(self.right, other.right),
            bottom: mix(self.bottom, other.bottom),
        }
    }
}

/// `width` is a share of the shorter side of the photo.
pub struct Line {
    pub color: [f64; 3],
    pub width: f64,
    pub points: Vec<Place>,
}

pub struct Sketch {
    /// The photo itself, and a smaller one for the screen.
    full: ImageSurface,
    small: ImageSurface,
    /// Quarter turns clockwise.
    turns: u8,
    pub crop: Part,
    pub lines: Vec<Line>,
}

/// The colour for a place on the two strips: which one, and how far from white (0) to black (1).
pub fn shade(hue: f64, depth: f64) -> [f64; 3] {
    let (full, bright) = ((2.0 * depth).min(1.0), (2.0 - 2.0 * depth).min(1.0));
    [5.0, 3.0, 1.0].map(|n| {
        let k = (n + hue * 6.0) % 6.0;
        bright * (1.0 - full * k.min(4.0 - k).clamp(0.0, 1.0))
    })
}

/// Cairo keeps a point as one number: nothing, red, green, blue.
fn surface(photo: Picture) -> Option<ImageSurface> {
    let Picture { width, height, mut rgba } = photo;
    for point in rgba.as_chunks_mut::<4>().0 {
        let [r, g, b, a] = point.map(u32::from);
        // White paper beneath: a JPEG has nothing transparent.
        let [r, g, b] = [r, g, b].map(|c| (c * a + 255 * (255 - a)) / 255);
        *point = (r << 16 | g << 8 | b).to_ne_bytes();
    }
    let (w, h) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    ImageSurface::create_for_data(rgba, Format::Rgb24, w, h, w.checked_mul(4)?).ok()
}

fn canvas(width: f64, height: f64) -> Option<(ImageSurface, Context)> {
    let side = |v: f64| (v.round() as i32).max(1);
    let to = ImageSurface::create(Format::Rgb24, side(width), side(height)).ok()?;
    let cr = Context::new(&to).ok()?;
    Some((to, cr))
}

fn size(of: &ImageSurface) -> (f64, f64) {
    (of.width().into(), of.height().into())
}

impl Sketch {
    pub fn new(photo: Picture) -> Option<Self> {
        let full = surface(photo)?;
        let (w, h) = size(&full);
        let scale = (SHOWN / w.max(h)).min(1.0);
        let (small, cr) = canvas(w * scale, h * scale)?;
        lay(&cr, &full, size(&small)).ok()?;
        drop(cr);
        Some(Self { full, small, turns: 0, crop: WHOLE, lines: Vec::new() })
    }

    pub fn touched(&self) -> bool {
        self.turns != 0 || self.crop != WHOLE || !self.lines.is_empty()
    }

    /// The size of the whole photo as it is turned now.
    pub fn size(&self) -> (f64, f64) {
        let (w, h) = size(&self.full);
        if self.turns.is_multiple_of(2) { (w, h) } else { (h, w) }
    }

    /// Everything drawn turns together with the photo.
    pub fn turn(&mut self) {
        self.turns = (self.turns + 1) % 4;
        let Part { left, top, right, bottom } = self.crop;
        self.crop = Part { left: 1.0 - bottom, top: left, right: 1.0 - top, bottom: right };
        for (x, y) in self.lines.iter_mut().flat_map(|line| &mut line.points) {
            (*x, *y) = (1.0 - *y, *x);
        }
    }

    /// Moves one corner of the cut.
    pub fn pull(&mut self, left: bool, top: bool, (x, y): Place) {
        let c = &mut self.crop;
        let move_one = |first: bool, (from, till): (&mut f64, &mut f64), by: f64| {
            if first {
                *from = (*from + by).clamp(0.0, (*till - LEAST).max(0.0));
            } else {
                *till = (*till + by).clamp((*from + LEAST).min(1.0), 1.0);
            }
        };
        move_one(left, (&mut c.left, &mut c.right), x);
        move_one(top, (&mut c.top, &mut c.bottom), y);
    }

    /// Moves the whole cut.
    pub fn shift(&mut self, (x, y): Place) {
        let c = self.crop;
        // Rounding may leave a side a hair outside the photo.
        let x = x.clamp((-c.left).min(0.0), (1.0 - c.right).max(0.0));
        let y = y.clamp((-c.top).min(0.0), (1.0 - c.bottom).max(0.0));
        self.crop =
            Part { left: c.left + x, top: c.top + y, right: c.right + x, bottom: c.bottom + y };
    }

    /// Draws this part of the photo over a field of this size.
    pub fn paint(&self, cr: &Context, part: &Part, field: (f64, f64)) -> Result<(), cairo::Error> {
        self.put(cr, &self.small, part, field)
    }

    fn put(
        &self,
        cr: &Context,
        photo: &ImageSurface,
        part: &Part,
        (width, height): (f64, f64),
    ) -> Result<(), cairo::Error> {
        let (w, h) = (width / part.width(), height / part.height());
        cr.save()?;
        cr.translate(-part.left * w, -part.top * h);
        cr.save()?;
        let (corner, side) = match self.turns {
            0 => ((0.0, 0.0), (w, h)),
            1 => ((w, 0.0), (h, w)),
            2 => ((w, h), (w, h)),
            _ => ((0.0, h), (h, w)),
        };
        cr.translate(corner.0, corner.1);
        cr.rotate(FRAC_PI_2 * f64::from(self.turns));
        lay(cr, photo, side)?;
        cr.restore()?;
        for line in &self.lines {
            draw(cr, line, (w, h))?;
        }
        cr.restore()
    }

    /// What will be sent.
    pub fn render(&self) -> Option<Picture> {
        let (w, h) = self.size();
        let (w, h) = (w * self.crop.width(), h * self.crop.height());
        let scale = (SENT / w.max(h)).min(1.0);
        let (mut to, cr) = canvas(w * scale, h * scale)?;
        self.put(&cr, &self.full, &self.crop, size(&to)).ok()?;
        drop(cr);
        let (width, height) = (to.width().unsigned_abs(), to.height().unsigned_abs());
        let mut rgba = to.data().ok()?.to_vec();
        for point in rgba.as_chunks_mut::<4>().0 {
            let [_, r, g, b] = u32::from_ne_bytes(*point).to_be_bytes();
            *point = [r, g, b, 255];
        }
        Some(Picture { width, height, rgba })
    }
}

/// The whole photo over a field of this size.
fn lay(cr: &Context, photo: &ImageSurface, (w, h): (f64, f64)) -> Result<(), cairo::Error> {
    let (width, height) = size(photo);
    cr.scale(w / width, h / height);
    let photo = SurfacePattern::create(photo);
    photo.set_filter(Filter::Good);
    // Otherwise its edges would fade into nothing.
    photo.set_extend(cairo::Extend::Pad);
    cr.set_source(&photo)?;
    cr.rectangle(0.0, 0.0, width, height);
    cr.fill()
}

fn draw(cr: &Context, line: &Line, (w, h): (f64, f64)) -> Result<(), cairo::Error> {
    let [r, g, b] = line.color;
    cr.set_source_rgb(r, g, b);
    let pen = line.width * w.min(h);
    let mut points = line.points.iter().map(|(x, y)| (x * w, y * h));
    let Some(first) = points.next() else { return Ok(()) };
    if line.points.len() == 1 {
        cr.arc(first.0, first.1, pen / 2.0, 0.0, TAU);
        return cr.fill();
    }
    cr.set_line_width(pen);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    cr.move_to(first.0, first.1);
    // Curves through the middles: a quick hand gives few points.
    let (mut at, mut last) = (first, first);
    for next in points {
        let middle = (f64::midpoint(last.0, next.0), f64::midpoint(last.1, next.1));
        // Cairo knows only curves with two bends.
        let bend = |from: Place| {
            let share = 2.0 / 3.0;
            (from.0 + (last.0 - from.0) * share, from.1 + (last.1 - from.1) * share)
        };
        let (a, b) = (bend(at), bend(middle));
        cr.curve_to(a.0, a.1, b.0, b.1, middle.0, middle.1);
        (at, last) = (middle, next);
    }
    cr.line_to(last.0, last.1);
    cr.stroke()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 40 by 20: red on the left, blue on the right.
    fn photo() -> Picture {
        let row =
            |_| (0..40).flat_map(|x| if x < 20 { [250, 0, 0, 255] } else { [0, 0, 250, 255] });
        Picture { width: 40, height: 20, rgba: (0..20).flat_map(row).collect() }
    }

    fn at(p: &Picture, x: u32, y: u32) -> [u8; 3] {
        let from = 4 * (y * p.width + x) as usize;
        [p.rgba[from], p.rgba[from + 1], p.rgba[from + 2]]
    }

    const RED: [u8; 3] = [250, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 250];

    #[test]
    fn a_photo_turns_with_everything_on_it() {
        let mut s = Sketch::new(photo()).unwrap();
        assert!(!s.touched());
        // A white dot near the lower right corner.
        s.lines.push(Line { color: [1.0; 3], width: 0.2, points: vec![(0.9, 0.8)] });
        s.crop = Part { left: 0.5, top: 0.5, right: 1.0, bottom: 1.0 };
        let places = [(36, 16), (4, 36), (4, 4), (16, 4)];
        let sizes = [(40, 20), (20, 40), (40, 20), (20, 40)];
        let crops = [(0.5, 0.5), (0.0, 0.5), (0.0, 0.0), (0.5, 0.0)];
        for (((x, y), size), crop) in places.into_iter().zip(sizes).zip(crops) {
            assert_eq!((s.crop.left, s.crop.top), crop);
            let cut = std::mem::replace(&mut s.crop, WHOLE);
            let p = s.render().unwrap();
            assert_eq!((p.width, p.height), size);
            assert_eq!(at(&p, x, y), [255; 3], "{size:?}");
            s.crop = cut;
            s.turn();
        }
        // All the way round.
        assert_eq!((s.crop.left, s.crop.top, s.turns), (0.5, 0.5, 0));
        let p = s.render().unwrap();
        assert_eq!((p.width, p.height, at(&p, 1, 1)), (20, 10, BLUE));
    }

    #[test]
    fn a_quarter_turn_goes_clockwise() {
        let mut s = Sketch::new(photo()).unwrap();
        s.turn();
        let p = s.render().unwrap();
        assert_eq!((at(&p, 10, 5), at(&p, 10, 35)), (RED, BLUE));
        s.turn();
        let p = s.render().unwrap();
        assert_eq!((at(&p, 5, 10), at(&p, 35, 10)), (BLUE, RED));
    }

    #[test]
    fn a_cut_stays_in_the_photo_and_leaves_something() {
        let mut s = Sketch::new(photo()).unwrap();
        s.pull(true, true, (9.0, 9.0));
        assert_eq!((s.crop.left, s.crop.top), (0.9, 0.9));
        s.pull(false, false, (-9.0, -9.0));
        assert_eq!((s.crop.right, s.crop.bottom), (1.0, 1.0));
        s.shift((-9.0, -0.4));
        assert_eq!(s.crop.left, 0.0);
        assert!((s.crop.top - 0.5).abs() < 1e-9 && (s.crop.width() - 0.1).abs() < 1e-9);
        let p = s.render().unwrap();
        assert_eq!((p.width, p.height, at(&p, 1, 1)), (4, 2, RED));
        s.shift((9.0, 9.0));
        s.pull(false, false, (9.0, 9.0));
        assert!(s.crop.right <= 1.0 && s.crop.bottom <= 1.0);
        let half = WHOLE.toward(&Part { left: 0.5, top: 0.0, right: 1.0, bottom: 0.5 }, 0.5);
        assert_eq!(half, Part { left: 0.25, top: 0.0, right: 1.0, bottom: 0.75 });
    }

    #[test]
    fn a_line_goes_where_the_hand_went() {
        let mut s = Sketch::new(photo()).unwrap();
        let points = vec![(0.1, 0.5), (0.5, 0.5), (0.9, 0.5)];
        s.lines.push(Line { color: shade(1.0 / 3.0, 0.5), width: 0.3, points });
        let p = s.render().unwrap();
        for x in [6, 20, 34] {
            assert_eq!(at(&p, x, 10), [0, 255, 0]);
        }
        assert_eq!((at(&p, 6, 2), at(&p, 34, 18)), (RED, BLUE));
    }

    #[test]
    fn colours_go_from_white_to_black() {
        assert_eq!(shade(0.0, 0.5), [1.0, 0.0, 0.0]);
        assert_eq!(shade(2.0 / 3.0, 0.5), [0.0, 0.0, 1.0]);
        assert_eq!((shade(0.4, 0.0), shade(0.4, 1.0)), ([1.0; 3], [0.0; 3]));
        assert_eq!(shade(0.0, 0.25), [1.0, 0.5, 0.5]);
        assert_eq!(shade(0.0, 0.75), [0.5, 0.0, 0.0]);
    }

    #[test]
    fn what_is_clear_lies_on_white_paper() {
        let clear = Picture { width: 1, height: 1, rgba: vec![9, 9, 9, 0] };
        let p = Sketch::new(clear).unwrap().render().unwrap();
        assert_eq!(p.rgba, [255; 4]);
    }
}
