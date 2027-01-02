//! Hidden words of a letter. They take their places as usual, so nothing moves when they are uncovered, and until then sand
//! drifts where they would stand.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk, pango};
use msgr_core::styled::{HIDDEN, Styled};

use crate::chat::within;

/// The side of the piece of sand that is laid out like tiles.
const TILE: i32 = 96;
/// Where each of the three layers of sand goes, in points a second.
const WINDS: [(f32, f32); 3] = [(9.0, 4.0), (-7.0, 6.0), (3.0, -8.0)];
/// Slower than the screen: sand needs no more, and a laptop lives longer.
const STEP: Duration = Duration::from_millis(40);

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Veil {
        pub label: OnceCell<gtk::Label>,
        /// The hidden parts, in bytes of the text.
        pub parts: RefCell<Vec<(i32, i32)>>,
        /// One while the words are covered, nothing once they are seen.
        pub cover: Cell<f64>,
        pub time: Cell<f32>,
        pub ticking: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Veil {
        const NAME: &'static str = "PwngerVeil";
        type Type = super::Veil;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for Veil {
        fn dispose(&self) {
            self.label.get().iter().for_each(|label| label.unparent());
        }
    }

    impl WidgetImpl for Veil {
        fn unmap(&self) {
            if let Some(ticking) = self.ticking.take() {
                ticking.remove();
            }
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let (places, cover) = (self.obj().places(), self.cover.get());
            if places.is_empty() || cover <= 0.0 {
                return self.parent_snapshot(snapshot);
            }
            // Cut out of the picture, not painted over: an emoji has colours of its own.
            snapshot.push_mask(gsk::MaskMode::InvertedAlpha);
            let shade = gdk::RGBA::BLACK.with_alpha(cover as f32);
            places.iter().for_each(|place| snapshot.append_color(&shade, place));
            snapshot.pop();
            self.parent_snapshot(snapshot);
            snapshot.pop();
            self.sand(snapshot, &places, cover);
        }
    }

    impl Veil {
        fn sand(&self, snapshot: &gtk::Snapshot, places: &[graphene::Rect], cover: f64) {
            let time = self.time.get();
            // Blown away faster and faster while the words come out.
            let blown = 1.0 + 40.0 * (1.0 - cover as f32).powi(2);
            snapshot.push_mask(gsk::MaskMode::Alpha);
            for (n, (sand, (dx, dy))) in grains().iter().zip(WINDS).enumerate() {
                let glow = 0.7 + 0.3 * (time * 1.7 + n as f32 * 2.1).sin();
                snapshot.push_opacity(f64::from(glow) * cover);
                let at = |speed: f32| (speed * time + speed.signum() * blown) % TILE as f32;
                let tile = graphene::Rect::new(at(dx), at(dy), TILE as f32, TILE as f32);
                for place in places {
                    snapshot.push_repeat(place, Some(&tile));
                    snapshot.append_texture(sand, &tile);
                    snapshot.pop();
                }
                snapshot.pop();
            }
            snapshot.pop();
            let (width, height) = (self.obj().width() as f32, self.obj().height() as f32);
            let whole = graphene::Rect::new(-2.0, 0.0, width + 4.0, height);
            snapshot.append_color(&self.obj().color(), &whole);
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct Veil(ObjectSubclass<imp::Veil>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Veil {
    /// Covers what is hidden in `text`, which `label` shows.
    pub fn over(label: &gtk::Label, text: &Styled) -> Self {
        // GTK leaves out the words given to a paragraph: it is to be read by what stands in it.
        let role = gtk::AccessibleRole::Group;
        let this: Self = glib::Object::builder().property("accessible-role", role).build();
        let inner = this.imp();
        inner.cover.set(1.0);
        let hidden = text.runs().into_iter().filter(|run| run.style & HIDDEN != 0);
        let place = |at: usize| i32::try_from(at).unwrap_or(i32::MAX);
        inner.parts.replace(hidden.map(|run| (place(run.start), place(run.end))).collect());
        // Selected, the words could be copied, and a screen reader would read them out.
        label.set_selectable(false);
        // The label would give out its words as they are, whatever it is called: only the veil speaks.
        label.set_accessible_role(gtk::AccessibleRole::Presentation);
        this.update_property(&[gtk::accessible::Property::Label(&text.veiled())]);
        label.set_parent(&this);
        let _ = inner.label.set(label.clone());
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(|motion, x, y| {
            let Some(veil) = motion.widget().and_downcast::<Self>() else { return };
            veil.set_cursor_from_name(veil.covers(x, y).then_some("pointer"));
        });
        this.add_controller(motion);
        this
    }

    /// Whether something hidden lies there.
    pub fn covers(&self, x: f64, y: f64) -> bool {
        let point = graphene::Point::new(x as f32, y as f32);
        self.imp().cover.get() > 0.0
            && self.places().iter().any(|place| place.contains_point(&point))
    }

    /// Where the hidden words stand, line by line.
    fn places(&self) -> Vec<graphene::Rect> {
        let inner = self.imp();
        let Some(label) = inner.label.get() else { return Vec::new() };
        let (left, top) = label.layout_offsets();
        let points = |units: i32| units as f32 / pango::SCALE as f32;
        let (mut out, mut lines) = (Vec::new(), label.layout().iter());
        loop {
            let (above, below) = lines.line_yrange();
            if let Some(line) = lines.line_readonly() {
                let (first, last) = (line.start_index(), line.start_index() + line.length());
                for (from, to) in inner.parts.borrow().iter() {
                    let (from, to) = ((*from).max(first), (*to).min(last));
                    if from >= to {
                        continue;
                    }
                    for &[start, end] in line.x_ranges(from, to).as_chunks().0 {
                        // Slanted letters lean out of their places.
                        let x = left as f32 + points(start) - 1.0;
                        let y = top as f32 + points(above);
                        let (width, height) = (points(end - start) + 2.0, points(below - above));
                        out.push(graphene::Rect::new(x, y, width, height));
                    }
                }
            }
            if !lines.next_line() {
                return out;
            }
        }
    }

    /// Whether somebody can see it now.
    fn seen(&self) -> bool {
        let window = self.root().and_downcast::<gtk::Window>();
        let frame = self.ancestor(gtk::ScrolledWindow::static_type());
        self.is_mapped()
            && window.is_some_and(|window| window.is_active())
            && frame.is_none_or(|frame| within(self, &frame))
    }

    /// Lets the sand go while it is seen. The chat says when that may have begun anew.
    pub fn drift(&self) {
        // Where animations are switched off the sand lies still.
        if self.imp().ticking.borrow().is_some()
            || !adw::is_animations_enabled(self)
            || !self.seen()
        {
            return;
        }
        let veil = self.downgrade();
        let ticking = glib::timeout_add_local(STEP, move || {
            let Some(veil) = veil.upgrade() else { return glib::ControlFlow::Break };
            if !veil.seen() {
                veil.imp().ticking.take();
                return glib::ControlFlow::Break;
            }
            veil.imp().time.set(veil.imp().time.get() + STEP.as_secs_f32());
            veil.queue_draw();
            glib::ControlFlow::Continue
        });
        self.imp().ticking.replace(Some(ticking));
    }

    /// Uncovers the words, and says when they are seen.
    pub fn lift(&self, done: impl Fn() + 'static) {
        let veil = self.downgrade();
        let target = adw::CallbackAnimationTarget::new(move |now| {
            let Some(veil) = veil.upgrade() else { return };
            veil.imp().cover.set(now);
            veil.queue_draw();
        });
        let way = adw::TimedAnimation::new(self, 1.0, 0.0, 420, target);
        // Not at once: it ends as well when the letter is being taken off the window, and nothing may be drawn anew then.
        let done = Rc::new(done);
        way.connect_done(move |_| {
            let done = done.clone();
            glib::idle_add_local_once(move || done());
        });
        way.play();
    }
}

/// Three handfuls of sand. White: the colour comes from the text around.
fn grains() -> [gdk::Texture; 3] {
    thread_local! {
        static SAND: [gdk::Texture; 3] = [1, 2, 3].map(handful);
    }
    SAND.with(Clone::clone)
}

fn handful(seed: u32) -> gdk::Texture {
    let side = TILE as usize;
    let mut pixels = vec![0u8; side * side * 4];
    // Any numbers will do as long as they do not lie in rows.
    let mut last = seed.wrapping_mul(0x9e37_79b9);
    let mut next = || {
        last ^= last << 13;
        last ^= last >> 17;
        last ^= last << 5;
        last as usize
    };
    for _ in 0..side * side / 11 {
        let (at, light) = (next() % (side * side), 110 + next() % 146);
        let light = u8::try_from(light).unwrap_or(u8::MAX);
        if let Some(pixel) = pixels.get_mut(at * 4..at * 4 + 4) {
            pixel.copy_from_slice(&[u8::MAX, u8::MAX, u8::MAX, light]);
        }
    }
    let bytes = glib::Bytes::from_owned(pixels);
    let format = gdk::MemoryFormat::R8g8b8a8;
    gdk::MemoryTexture::new(TILE, TILE, format, &bytes, side * 4).upcast()
}
