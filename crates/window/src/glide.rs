//! Scrolling that flows: a step of a wheel is not a jump. On macOS the content also stays under the fingers: GTK moves it two
//! and a half times as far as they go.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

/// How quickly the rest of the way is covered: a third of it is left after 1/RATE seconds.
const WHEEL: f64 = 15.0;
/// The same after the fingers have let go.
const LOOSE: f64 = 3.2;

/// One view on its way, up and down or sideways.
struct Glide {
    view: glib::WeakRef<gtk::ScrolledWindow>,
    place: gtk::Adjustment,
    to: Cell<f64>,
    rate: Cell<f64>,
    /// Where it was put last. Found elsewhere, somebody else is moving it by now.
    at: Cell<f64>,
    runs: Cell<bool>,
}

impl Glide {
    fn new(view: &gtk::ScrolledWindow, place: gtk::Adjustment) -> Rc<Self> {
        let at = place.value();
        let (to, rate, at) = (Cell::new(at), Cell::new(WHEEL), Cell::new(at));
        Rc::new(Self { view: view.downgrade(), place, to, rate, at, runs: Cell::default() })
    }

    /// Under the fingers.
    fn put(&self, by: f64) {
        self.runs.set(false);
        self.place.set_value(inside(&self.place, self.place.value() + by));
    }

    fn go(self: &Rc<Self>, to: f64, rate: f64) {
        let Some(view) = self.view.upgrade() else { return };
        self.to.set(inside(&self.place, to));
        self.rate.set(rate);
        self.at.set(self.place.value());
        if self.runs.replace(true) {
            return;
        }
        let (own, before) = (self.clone(), Cell::new(None));
        view.add_tick_callback(move |_, clock| {
            let now = clock.frame_time() as f64 / 1e6;
            // The first frame comes at once, and after a long pause it does not leap.
            let past = before.replace(Some(now)).map_or(1.0 / 60.0, |then| now - then).min(0.05);
            // The content may have become shorter meanwhile.
            let (to, at) = (inside(&own.place, own.to.get()), own.place.value());
            let left = (at - to) * (-own.rate.get() * past).exp();
            let there = left.abs() < 0.5;
            if own.runs.get() && (at - own.at.get()).abs() < 1.0 {
                own.place.set_value(if there { to } else { to + left });
                own.at.set(own.place.value());
                if !there {
                    return glib::ControlFlow::Continue;
                }
            }
            own.runs.set(false);
            glib::ControlFlow::Break
        });
    }

    /// Where it will stand, or stands already.
    fn end(&self) -> f64 {
        let now = self.place.value();
        let own = self.runs.get() && (now - self.at.get()).abs() < 1.0;
        if own { self.to.get() } else { now }
    }
}

fn inside(height: &gtk::Adjustment, to: f64) -> f64 {
    to.clamp(height.lower(), (height.upper() - height.page_size()).max(height.lower()))
}

/// The view under the pointer that can still move this way, or else the inner one. Sliders have their own use for a wheel.
fn view_at(
    window: &adw::ApplicationWindow,
    (x, y): (f64, f64),
    step: f64,
) -> Option<gtk::ScrolledWindow> {
    let under = window.pick(x, y, gtk::PickFlags::DEFAULT);
    let mut inner = None;
    for widget in std::iter::successors(under, WidgetExt::parent) {
        if widget.is::<gtk::Range>() || widget.is::<gtk::SpinButton>() {
            return None;
        }
        if let Ok(view) = widget.downcast::<gtk::ScrolledWindow>() {
            let height = view.vadjustment();
            // A fine wheel turns by an eighth of a step.
            if (inside(&height, height.value() + step.signum()) - height.value()).abs() > 0.5 {
                return Some(view);
            }
            if height.upper() > height.page_size() {
                inner = inner.or(Some(view));
            }
        }
    }
    inner
}

/// For everything that scrolls in the window, its dialogs included.
pub fn connect(window: &adw::ApplicationWindow) {
    let mut flags = gtk::EventControllerScrollFlags::VERTICAL;
    if cfg!(target_os = "macos") {
        flags =
            gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::KINETIC;
    }
    let wheel = gtk::EventControllerScroll::new(flags);
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    // From dialogs too.
    wheel.set_propagation_limit(gtk::PropagationLimit::None);
    // A turn of the wheel does not say where the pointer is, and X11 may end the program when it is asked.
    let (pointer, at) = (gtk::EventControllerMotion::new(), Rc::new(Cell::new((0.0, 0.0))));
    pointer.set_propagation_phase(gtk::PropagationPhase::Capture);
    pointer.set_propagation_limit(gtk::PropagationLimit::None);
    let place = at.clone();
    pointer.connect_enter(move |_, x, y| place.set((x, y)));
    let place = at.clone();
    pointer.connect_motion(move |_, x, y| place.set((x, y)));
    window.add_controller(pointer);
    // What is being moved: up and down, and sideways.
    let now: Rc<RefCell<Option<[Rc<Glide>; 2]>>> = Rc::default();
    let (last, weak) = (now.clone(), window.downgrade());
    wheel.connect_scroll(move |wheel, aside, step| {
        let steps = wheel.unit() == gdk::ScrollUnit::Wheel;
        // With a key held a wheel means something else.
        let keys = gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::META_MASK;
        let event = wheel.current_event().filter(|e| !e.modifier_state().intersects(keys));
        let (Some(window), Some(event)) = (weak.upgrade(), event) else {
            return glib::Propagation::Proceed;
        };
        // Elsewhere fingers are followed by GTK and the system.
        let ours =
            if steps { adw::is_animations_enabled(&window) } else { cfg!(target_os = "macos") };
        // What opens over the window has its own surface.
        if !ours || event.surface() != window.surface() {
            return glib::Propagation::Proceed;
        }
        let moved = last.borrow().clone();
        // Fingers stay with the view they have begun with.
        let held = moved.as_ref().filter(|_| !steps).and_then(|[down, _]| down.view.upgrade());
        // Sideways fingers may also mean going back: that is not ours where nothing moves so.
        let wide = |view: &gtk::ScrolledWindow| {
            let wide = view.hadjustment();
            !steps && aside != 0.0 && wide.upper() > wide.page_size()
        };
        let found = held.or_else(|| view_at(&window, at.get(), step));
        let Some(view) = found.filter(|view| step != 0.0 || wide(view)) else {
            return glib::Propagation::Proceed;
        };
        let moved = moved.filter(|[down, _]| down.view.upgrade().as_ref() == Some(&view));
        let [down, side] = moved.unwrap_or_else(|| {
            [Glide::new(&view, view.vadjustment()), Glide::new(&view, view.hadjustment())]
        });
        last.replace(Some([down.clone(), side.clone()]));
        if steps {
            // As far as GTK goes with one.
            down.go(down.end() + step * down.place.page_size().powf(2.0 / 3.0), WHEEL);
        } else {
            down.put(step);
            side.put(aside);
        }
        glib::Propagation::Stop
    });
    let last = now.clone();
    // Fingers are down again: what was moving stops, and it is not known yet what they will move.
    wheel.connect_scroll_begin(move |_| {
        last.take().iter().flatten().for_each(|glide| glide.runs.set(false));
    });
    wheel.connect_decelerate(move |_, aside, down| {
        for (glide, speed) in now.borrow().iter().flatten().zip([down, aside]) {
            glide.go(glide.place.value() + speed / LOOSE, LOOSE);
        }
    });
    window.add_controller(wheel);
}
