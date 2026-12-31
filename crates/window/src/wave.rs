//! The picture of a voice: bars as high as it is loud. What has been heard is bright, a press goes to that place, and a
//! recording of our own can be cut at both ends.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::cairo::LineCap;
use gtk::{gdk, glib};

use crate::signs::ink;

use crate::tr::tr;

/// So many bars show a whole voice.
pub const BARS: usize = 48;
/// So near to the edge of the chosen part a press takes the edge.
const GRIP: f64 = 14.0;
/// One press of a key.
const STEP: f64 = 0.05;

/// How loud a piece is, from 0 to 1. The square root makes quiet speech visible too.
pub fn loudness(sound: &[i16]) -> f32 {
    let top = sound.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    (f32::from(top) / 32768.0).sqrt()
}

pub fn bars(sound: &[i16]) -> Vec<f32> {
    let step = sound.len().div_ceil(BARS).max(1);
    let mut all: Vec<f32> = sound.chunks(step).map(loudness).collect();
    all.resize(BARS, 0.0);
    all
}

/// The chosen part after one of its edges was pulled to `to`: never shorter than `least`.
fn pulled((from, till): (f64, f64), first: bool, to: f64, least: f64) -> (f64, f64) {
    if first {
        (to.clamp(0.0, (till - least).max(0.0)), till)
    } else {
        (from, to.clamp((from + least).min(1.0), 1.0))
    }
}

type Seek = Rc<dyn Fn(f64)>;

#[derive(Default)]
struct State {
    bars: RefCell<Vec<f32>>,
    /// How far the bars have grown.
    grown: Cell<f64>,
    /// What has been heard.
    at: Cell<f64>,
    /// The part to be sent, and how short it may become. `None`: nothing to cut here.
    cut: Cell<Option<((f64, f64), f64)>>,
    /// The microphone is on: the bars come from the right.
    live: Cell<bool>,
    sought: RefCell<Option<Seek>>,
    cutting: RefCell<Option<Rc<dyn Fn()>>>,
}

#[derive(Clone)]
pub struct Wave {
    pub area: gtk::DrawingArea,
    state: Rc<State>,
}

impl Wave {
    pub fn new(label: &str) -> Self {
        let area = gtk::DrawingArea::builder().content_width(190).content_height(32);
        let area = area.css_classes(["wave"]).valign(gtk::Align::Center).focusable(true);
        let area = area.accessible_role(gtk::AccessibleRole::Slider).build();
        area.update_property(&[
            Property::Label(label),
            Property::ValueMin(0.0),
            Property::ValueMax(100.0),
            Property::ValueNow(0.0),
        ]);
        let wave = Self { area, state: Rc::default() };
        wave.state.bars.replace(vec![0.0; BARS]);
        let state = wave.state.clone();
        wave.area.set_draw_func(move |area, cr, width, height| {
            draw(area, cr, (f64::from(width), f64::from(height)), &state);
        });
        wave.connect_hand();
        wave.connect_keys();
        wave
    }

    /// `grow` — the bars grow out of a line.
    pub fn set_bars(&self, mut bars: Vec<f32>, grow: bool) {
        bars.resize(BARS, 0.0);
        self.state.live.set(false);
        self.state.bars.replace(bars);
        if !grow {
            self.state.grown.set(1.0);
            return self.area.queue_draw();
        }
        let (state, area) = (self.state.clone(), self.area.downgrade());
        let target = adw::CallbackAnimationTarget::new(move |now| {
            state.grown.set(now);
            area.upgrade().iter().for_each(WidgetExt::queue_draw);
        });
        let spring = adw::SpringParams::new(0.6, 1.0, 120.0);
        adw::SpringAnimation::new(&self.area, 0.0, 1.0, spring, target).play();
    }

    /// The next moment of a voice that is being spoken.
    pub fn hear(&self, level: f32) {
        self.state.live.set(true);
        self.state.grown.set(1.0);
        let mut bars = self.state.bars.borrow_mut();
        bars.push(level);
        let old = bars.len().saturating_sub(BARS);
        bars.drain(..old);
        self.area.queue_draw();
    }

    pub fn reset(&self) {
        self.state.live.set(false);
        self.state.bars.replace(vec![0.0; BARS]);
        self.state.cut.set(None);
        self.area.reset_property(gtk::AccessibleProperty::Description);
        self.set_at(0.0);
    }

    pub fn at(&self) -> f64 {
        self.state.at.get()
    }

    pub fn set_at(&self, at: f64) {
        let percent = |at: f64| (at * 100.0).round();
        if percent(self.state.at.replace(at)) != percent(at) {
            self.area.update_property(&[Property::ValueNow(percent(at))]);
        }
        self.area.queue_draw();
    }

    /// What is called when somebody goes to another place of the voice.
    pub fn connect_sought(&self, sought: impl Fn(f64) + 'static) {
        self.state.sought.replace(Some(Rc::new(sought)));
    }

    pub fn connect_cutting(&self, cutting: impl Fn() + 'static) {
        self.state.cutting.replace(Some(Rc::new(cutting)));
    }

    /// From now on both ends can be pulled. `least` is the shortest part that may be left.
    pub fn let_cut(&self, least: f64, part: Option<(f64, f64)>) {
        self.state.cut.set(Some((part.unwrap_or((0.0, 1.0)), least.min(1.0))));
        let keys = tr(
            "Arrows move through it, with Shift they cut the beginning, with Ctrl or Alt the end",
        );
        self.area.update_property(&[Property::Description(keys)]);
        self.area.queue_draw();
    }

    /// The part that is left.
    pub fn part(&self) -> (f64, f64) {
        self.state.cut.get().map_or((0.0, 1.0), |(part, _)| part)
    }

    fn connect_hand(&self) {
        let hand = gtk::GestureDrag::new();
        // Which edge is held. `None`: the place in the voice.
        let held = Rc::new(Cell::new(None));
        let (state, hold) = (self.state.clone(), held.clone());
        hand.connect_drag_begin(move |hand, x, _| {
            let Some(width) = hand.widget().map(|w| f64::from(w.width().max(1))) else { return };
            if state.live.get() {
                return;
            }
            // Otherwise the letter would be pulled, or the chat scrolled.
            hand.set_state(gtk::EventSequenceState::Claimed);
            let edge = state.cut.get().and_then(|((from, till), _)| {
                let (first, last) = ((x - from * width).abs(), (x - till * width).abs());
                (first.min(last) < GRIP).then_some(first <= last)
            });
            hold.set(edge);
            if edge.is_none() {
                state.seek(x / width);
            }
        });
        let state = self.state.clone();
        hand.connect_drag_update(move |hand, dx, _| {
            let (Some(area), Some((x, _))) = (hand.widget(), hand.start_point()) else { return };
            if state.live.get() {
                return;
            }
            let at = (x + dx) / f64::from(area.width().max(1));
            match held.get() {
                Some(first) => state.pull(first, at),
                None => state.seek(at),
            }
            area.queue_draw();
        });
        self.area.add_controller(hand);
    }

    fn connect_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        let state = self.state.clone();
        keys.connect_key_pressed(move |keys, key, _, held| {
            // It would sound into the microphone.
            if state.live.get() {
                return glib::Propagation::Proceed;
            }
            let way = match key {
                gdk::Key::Left | gdk::Key::KP_Left => -STEP,
                gdk::Key::Right | gdk::Key::KP_Right => STEP,
                _ => return glib::Propagation::Proceed,
            };
            let ((from, till), _) = state.cut.get().unwrap_or_default();
            if held.contains(gdk::ModifierType::SHIFT_MASK) {
                state.pull(true, from + way);
            } else if held.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK)
            {
                state.pull(false, till + way);
            } else {
                state.seek(state.at.get() + way);
            }
            keys.widget().iter().for_each(WidgetExt::queue_draw);
            glib::Propagation::Stop
        });
        self.area.add_controller(keys);
    }
}

impl State {
    fn seek(&self, to: f64) {
        let ((from, till), _) = self.cut.get().unwrap_or(((0.0, 1.0), 0.0));
        let sought = self.sought.borrow().clone();
        if let Some(sought) = sought {
            sought(to.clamp(from, till));
        }
    }

    fn pull(&self, first: bool, to: f64) {
        let Some((part, least)) = self.cut.get() else { return };
        let part = pulled(part, first, to, least);
        self.cut.set(Some((part, least)));
        let cutting = self.cutting.borrow().clone();
        if let Some(cutting) = cutting {
            cutting();
        }
    }
}

fn draw(area: &gtk::DrawingArea, cr: &gtk::cairo::Context, (width, height): (f64, f64), s: &State) {
    let bars = s.bars.borrow();
    let step = width / bars.len().max(1) as f64;
    let ((from, till), _) = s.cut.get().unwrap_or(((0.0, 1.0), 0.0));
    let heard = if s.live.get() { till } else { s.at.get() };
    cr.set_line_width(step * 0.55);
    cr.set_line_cap(LineCap::Round);
    let paint = |left: f64, right: f64, alpha: f64| {
        let _ = cr.save();
        cr.rectangle(left * width, 0.0, (right - left).max(0.0) * width, height);
        cr.clip();
        for (i, level) in bars.iter().enumerate() {
            let half = (f64::from(*level) * s.grown.get() * (height / 2.0 - 2.0)).max(1.0);
            let x = step * (i as f64 + 0.5);
            cr.move_to(x, height / 2.0 - half);
            cr.line_to(x, height / 2.0 + half);
        }
        ink(area, cr, alpha);
        let _ = cr.stroke();
        let _ = cr.restore();
    };
    paint(from, heard, 1.0);
    paint(heard.max(from), till, 0.4);
    if s.cut.get().is_none() {
        return;
    }
    // What is cut off, and the two edges to pull.
    paint(0.0, from, 0.15);
    paint(till, 1.0, 0.15);
    for at in [from, till] {
        let x = (at * width).clamp(2.0, width - 2.0);
        cr.set_line_width(3.0);
        cr.move_to(x, 2.0);
        cr.line_to(x, height - 2.0);
        ink(area, cr, 1.0);
        let _ = cr.stroke();
        cr.arc(x, height / 2.0, 4.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_follows_the_voice() {
        let mut sound = vec![0; 24_000];
        sound.extend(vec![i16::MIN; 24_000]);
        let all = bars(&sound);
        assert_eq!(all.len(), BARS);
        let (quiet, loud) = all.split_at(BARS / 2);
        assert!(quiet.iter().all(|b| *b == 0.0) && loud.iter().all(|b| *b == 1.0), "{all:?}");
        for few in [&[][..], &[8192][..], &[8192; 50][..]] {
            assert_eq!(bars(few).len(), BARS);
        }
        assert_eq!(bars(&[8192])[0], 0.5);
    }

    #[test]
    fn a_cut_leaves_something() {
        let (whole, least) = ((0.0, 1.0), 0.2);
        assert_eq!(pulled(whole, true, 0.5, least), (0.5, 1.0));
        assert_eq!(pulled(whole, true, -3.0, least), whole);
        assert_eq!(pulled(whole, true, 0.95, least), (0.8, 1.0));
        assert_eq!(pulled((0.5, 1.0), false, 0.1, least), (0.5, 0.7));
        assert_eq!(pulled((0.5, 1.0), false, 7.0, least), (0.5, 1.0));
        // Too short to be cut at all.
        assert_eq!(pulled(whole, true, 0.5, 1.0), whole);
        assert_eq!(pulled(whole, false, 0.5, 1.0), whole);
    }
}
