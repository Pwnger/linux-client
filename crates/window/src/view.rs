//! A photo of the chat over the whole window, and closer.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, glib};
use msgr_core::client::ClientError;
use msgr_core::media::open_photo;
use msgr_core::model::Message;

use crate::audio::Recorder;
use crate::tr::tr;
use crate::{App, focus_in_place, icon_button};

/// The closest look, in sizes of the window.
const MOST: f64 = 8.0;
/// What a double press comes to.
const NEAR: f64 = 2.5;

struct Zoom {
    view: gtk::ScrolledWindow,
    picture: gtk::Picture,
    now: Cell<f64>,
    way: RefCell<Option<adw::TimedAnimation>>,
}

impl Zoom {
    /// `at` — the point of the view that stays under the pointer.
    fn set(&self, to: f64, at: (f64, f64)) {
        let to = to.clamp(1.0, MOST);
        let times = to / self.now.replace(to);
        let (width, height) = (f64::from(self.view.width()), f64::from(self.view.height()));
        let side = |side: f64| if to > 1.0 { (side * to) as i32 } else { -1 };
        self.picture.set_size_request(side(width), side(height));
        // Told at once: after the layout it would be late, and the photo would tremble.
        for (place, at, page) in
            [(self.view.hadjustment(), at.0, width), (self.view.vadjustment(), at.1, height)]
        {
            let value = ((place.value() + at) * times - at).clamp(0.0, page * (to - 1.0));
            place.configure(value, 0.0, page * to, page / 10.0, page * 0.9, page);
        }
    }

    fn glide(self: &Rc<Self>, to: f64, at: (f64, f64)) {
        let zoom = Rc::downgrade(self);
        let target = adw::CallbackAnimationTarget::new(move |now| {
            zoom.upgrade().iter().for_each(|zoom| zoom.set(now, at));
        });
        let to = to.clamp(1.0, MOST);
        let way = adw::TimedAnimation::new(&self.view, self.now.get(), to, 220, target);
        way.play();
        if let Some(before) = self.way.replace(Some(way)) {
            before.pause();
        }
    }

    /// Whether the point lies on the photo and not beside it.
    fn holds(&self, (x, y): (f64, f64)) -> bool {
        let Some(photo) = self.picture.paintable() else { return false };
        let (width, height) = (f64::from(self.view.width()), f64::from(self.view.height()));
        let ratio = photo.intrinsic_aspect_ratio();
        let (w, h) = (width.min(height * ratio), height.min(width / ratio));
        self.now.get() > 1.0
            || (x - width / 2.0).abs() <= w / 2.0 && (y - height / 2.0).abs() <= h / 2.0
    }

    fn connect(self: &Rc<Self>, page: &adw::ToolbarView, close: impl Fn() + Clone + 'static) {
        let view = &self.view;
        let click = gtk::GestureClick::new();
        let (zoom, beside) = (Rc::downgrade(self), Rc::new(Cell::new(false)));
        let (own, begun, shut) = (zoom.clone(), beside.clone(), close.clone());
        click.connect_pressed(move |_, _, x, y| {
            begun.set(own.upgrade().is_some_and(|zoom| !zoom.holds((x, y))));
        });
        let born = Instant::now();
        click.connect_released(move |_, times, x, y| {
            let Some(zoom) = zoom.upgrade() else { return };
            // The second press of a double one that has opened the photo closes nothing.
            let late = born.elapsed() > Duration::from_millis(400);
            if times == 1 && late && beside.get() && !zoom.holds((x, y)) {
                shut();
            } else if times == 2 {
                zoom.glide(if zoom.now.get() > 1.0 { 1.0 } else { NEAR }, (x, y));
            }
        });
        view.add_controller(click);

        let pinch = gtk::GestureZoom::new();
        let (zoom, before) = (Rc::downgrade(self), Rc::new(Cell::new(1.0)));
        let (own, start) = (zoom.clone(), before.clone());
        pinch.connect_begin(move |_, _| {
            own.upgrade().iter().for_each(|zoom| start.set(zoom.now.get()));
        });
        pinch.connect_scale_changed(move |pinch, scale| {
            let at = pinch.bounding_box_center().unwrap_or_default();
            zoom.upgrade().iter().for_each(|zoom| zoom.set(before.get() * scale, at));
        });
        view.add_controller(pinch);

        // The photo is moved by the hand like a sheet of paper.
        let drag = gtk::GestureDrag::new();
        let places = [view.hadjustment(), view.vadjustment()];
        let before = Rc::new(Cell::new([0.0; 2]));
        let (start, own) = (before.clone(), places.clone());
        drag.connect_drag_begin(move |_, _, _| start.set(own.clone().map(|place| place.value())));
        drag.connect_drag_update(move |_, dx, dy| {
            for ((place, from), by) in places.iter().zip(before.get()).zip([dx, dy]) {
                place.set_value(from - by);
            }
        });
        view.add_controller(drag);

        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        let zoom = Rc::downgrade(self);
        wheel.connect_scroll(move |wheel, _, step| {
            let held = wheel.current_event_state();
            let Some(zoom) = zoom.upgrade().filter(|_| {
                held.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK)
            }) else {
                return glib::Propagation::Proceed;
            };
            let middle = (f64::from(zoom.view.width()) / 2.0, f64::from(zoom.view.height()) / 2.0);
            // Fingers count points and not steps.
            let step = if wheel.unit() == gdk::ScrollUnit::Surface { step / 50.0 } else { step };
            let to = zoom.now.get() * 1.25f64.powf(-step);
            if step.abs() < 1.0 {
                // Fingers and fine wheels tell something with every frame: the photo follows them itself.
                zoom.way.take().iter().for_each(AnimationExt::pause);
                zoom.set(to, middle);
            } else {
                zoom.glide(to, middle);
            }
            glib::Propagation::Stop
        });
        view.add_controller(wheel);

        let keys = gtk::EventControllerKey::new();
        let zoom = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(zoom) = zoom.upgrade() else { return glib::Propagation::Proceed };
            let to = match key {
                gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => zoom.now.get() * 1.5,
                gdk::Key::minus | gdk::Key::KP_Subtract => zoom.now.get() / 1.5,
                gdk::Key::_0 | gdk::Key::KP_0 => 1.0,
                gdk::Key::Escape => {
                    close();
                    return glib::Propagation::Stop;
                }
                _ => return glib::Propagation::Proceed,
            };
            let middle = (f64::from(zoom.view.width()) / 2.0, f64::from(zoom.view.height()) / 2.0);
            zoom.glide(to, middle);
            glib::Propagation::Stop
        });
        page.add_controller(keys);
    }
}

impl App {
    /// `small` — what stands in the chat: it is there at once, the whole photo a moment later.
    pub(crate) fn view_photo(self: &Rc<Self>, m: &Message, blob: u64, small: &gdk::Texture) {
        let Some(client) = self.client() else { return };
        // Behind the photo nobody would see that the microphone listens.
        if self.recorder.borrow().as_ref().is_some_and(Recorder::live) {
            return self.toast(tr("Send or discard your recording first"));
        }
        let label = tr("Photo");
        let picture = gtk::Picture::builder().name("whole").alternative_text(label);
        let picture = picture.paintable(small).build();
        let view = gtk::ScrolledWindow::builder().child(&picture).focusable(true).build();
        let save = icon_button("view-save", "document-save-symbolic", tr("Save to the device"));
        let (app, letter) = (Rc::downgrade(self), m.clone());
        save.connect_clicked(move |_| {
            app.upgrade().iter().for_each(|app| app.ask_save(&letter));
        });
        let shut = icon_button("view-close", "window-close-symbolic", tr("Close"));
        // The buttons of the window would close the whole program where one expects to close the photo.
        let header = adw::HeaderBar::builder().show_start_title_buttons(false);
        let header = header.show_end_title_buttons(false);
        let header = header.title_widget(&adw::WindowTitle::new(label, "")).build();
        header.pack_start(&save);
        header.pack_end(&shut);
        let page = adw::ToolbarView::builder().name("view").content(&view);
        let page = page.css_classes(["studio"]).build();
        page.add_top_bar(&header);
        let zoom = Zoom { view, picture, now: Cell::new(1.0), way: RefCell::default() };
        let zoom = Rc::new(zoom);
        let close = self.act(|app| app.close_photo());
        let close = Rc::new(close);
        let leave = close.clone();
        shut.connect_clicked(move |_| leave());
        zoom.connect(&page, move || close());
        self.bind(m.seq, &page);
        self.pages.add_child(&page);
        self.pages.set_visible_child(&page);
        zoom.view.grab_focus();
        // Gone from the screen it goes from memory too.
        let pages = self.pages.downgrade();
        page.connect_unmap(move |page| {
            let (pages, page) = (pages.clone(), page.clone());
            glib::idle_add_local_once(move || {
                // A window that changes its shape takes everything off the screen for a moment.
                let left =
                    |pages: &gtk::Stack| pages.visible_child().as_ref() != Some(page.upcast_ref());
                if let Some(pages) =
                    pages.upgrade().filter(left).filter(|_| page.parent().is_some())
                {
                    pages.remove(&page);
                }
            });
        });
        let open = Rc::downgrade(&zoom);
        // The page keeps it as long as it stands there.
        page.connect_parent_notify(move |page| {
            if page.parent().is_none() {
                zoom.picture.set_paintable(gdk::Paintable::NONE);
            }
        });
        let work = move || {
            let p = open_photo(&client.media(blob)?.ok_or(ClientError::NotFound)?)?;
            let (w, h) = (p.width as i32, p.height as i32);
            let bytes = glib::Bytes::from_owned(p.rgba);
            let format = gdk::MemoryFormat::R8g8b8a8;
            Ok(gdk::MemoryTexture::new(w, h, format, &bytes, p.width as usize * 4))
        };
        self.background(work, move |app, photo| {
            // Closed meanwhile, or the letter is gone.
            let zoom = open.upgrade().filter(|zoom| zoom.picture.paintable().is_some());
            if let (Some(zoom), Some(photo)) = (zoom, app.check(photo)) {
                zoom.picture.set_paintable(Some(&photo));
            }
        });
    }
    fn close_photo(self: &Rc<Self>) {
        if self.shown().is_some_and(|page| page.widget_name() == "view") {
            let seq = self.showing.take().map(|(seq, _)| seq);
            self.pages.set_visible_child_name("main");
            // The button that had the keyboard may have been drawn anew under the photo.
            let focus = gtk::prelude::GtkWindowExt::focus(&self.window);
            if !focus.is_some_and(|f| f.is_ancestor(&self.chat.list)) {
                let first = self.chat.list.first_child();
                let mut letters = std::iter::successors(first, WidgetExt::next_sibling);
                let name = format!("letter-{}", seq.unwrap_or_default());
                letters.find(|l| l.widget_name() == name).iter().for_each(focus_in_place);
            }
            // What has come meanwhile is seen now.
            self.saw();
        }
    }
}
