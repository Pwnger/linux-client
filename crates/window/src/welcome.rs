//! The first start: what Pwnger is, what awaits a person here, who they are. The password comes after that.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::{gdk, gio, glib};
use msgr_core::client::{Client, ClientError};
use msgr_core::content::{ABOUT, OWN_NAME};
use msgr_core::media::{MAX_PICTURE, prepare_face, read_most};
use msgr_core::styled::links;
use msgr_words::first::{Paper, consent, facts, slogan};

use crate::dialogs::{dialog, note, notice, rows};
use crate::emphasis::markup;
use crate::scenes::Screen;
use crate::stories::{limited, photos, picture};
use crate::tr::{fill, tr};
use crate::{App, signs};

pub const HELLO: usize = 0;
pub const TRUTH: usize = 1;
pub const PROFILE: usize = 2;
/// The page with the password belongs to the login.
pub const PASSWORD: usize = 3;
/// The last one shows the 24 words.
const STEPS: usize = 5;
const NAMES: [&str; 4] = ["hello", "truth", "me", "form"];

pub struct Welcome {
    /// The page of the login is the last of them.
    pub pages: gtk::Stack,
    pub bar: gtk::ProgressBar,
    pub back: gtk::Button,
    step: Cell<usize>,
    /// "Continue", "I have 24 words", "Accept", "Create the profile".
    buttons: [gtk::Button; 4],
    photo: gtk::Button,
    remove: gtk::Button,
    pub look: adw::Avatar,
    /// Already cut and cleaned.
    face: RefCell<Option<Vec<u8>>>,
    name: adw::EntryRow,
    about: adw::EntryRow,
    /// What went wrong with the photo.
    pub notice: gtk::Label,
    /// The film and the list next to it: one over the other in a narrow window.
    pub truth: gtk::Box,
    pub film: gtk::DrawingArea,
    /// The pages with their buttons below. In a flat window those stand beside.
    pub frames: [gtk::Box; 3],
    pub emblem: gtk::DrawingArea,
}

/// What a person has said about themselves before there was a database for it.
pub struct Me {
    name: String,
    about: String,
    face: Option<Vec<u8>>,
}

impl Me {
    pub fn tell(&self, client: &Client) -> Result<(), ClientError> {
        client.set_name(&self.name)?;
        client.set_about(&self.about)?;
        self.face.as_ref().map_or(Ok(()), |face| client.set_photo(Some(face)))
    }
}

/// Comes up a little after the one before it, each time its page is opened.
fn arrives<W: IsA<gtk::Widget>>(widget: W, order: usize) -> W {
    widget.add_css_class("arrives");
    widget.add_css_class(&format!("late-{order}"));
    widget
}

/// The rules for `arrives`: the style sheet has no loops.
pub fn delays() -> String {
    let late = |i: usize| format!(".late-{i} {{ animation-delay: {}ms; }}\n", i * 80);
    (0..12).map(late).collect()
}

fn headline(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::builder().label(text).wrap(true).justify(gtk::Justification::Center);
    label.css_classes([class]).accessible_role(gtk::AccessibleRole::Heading).build()
}

fn pill(name: &str, label: &str, main: bool) -> gtk::Button {
    let classes = if main { vec!["pill", "suggested-action"] } else { vec!["flat"] };
    let button = gtk::Button::builder().name(name).label(label).css_classes(classes);
    button.halign(gtk::Align::Center).build()
}

/// The buttons stay in sight however long the page is.
fn page(content: &gtk::Box, width: i32, below: &[&gtk::Widget]) -> gtk::Box {
    let clamp = adw::Clamp::builder()
        .maximum_size(width)
        .tightening_threshold(width)
        .child(content)
        .margin_start(18);
    let clamp = clamp.margin_end(18).margin_top(12).margin_bottom(12).build();
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never);
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.append(&scroll.vexpand(true).child(&clamp).build());
    let foot = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6);
    let foot = foot.margin_start(18).margin_end(18).margin_top(6).margin_bottom(18);
    let foot = foot.valign(gtk::Align::Center).build();
    below.iter().for_each(|widget| foot.append(*widget));
    page.append(&foot);
    page
}

/// What going on means, and the two texts to read.
pub fn agreement() -> gtk::Box {
    let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let words = gtk::Label::builder().label(consent()).wrap(true).css_classes(["caption"]);
    all.append(&words.justify(gtk::Justification::Center).max_width_chars(70).build());
    // In a narrow window one goes under the other.
    let papers = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None);
    let papers = papers.halign(gtk::Align::Center).max_children_per_line(2).build();
    for (paper, action) in [(Paper::Terms, "win.terms"), (Paper::Privacy, "win.privacy")] {
        let open = gtk::Button::builder().label(paper.title()).action_name(action);
        let open = open.css_classes(["flat", "caption"]).build();
        papers.append(&gtk::FlowBoxChild::builder().child(&open).focusable(false).build());
    }
    all.append(&papers);
    all
}

/// The figures fly in, each turning its own way, and go on turning slowly against one another while the page is looked at.
pub fn emblem(side: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().width_request(side).height_request(side);
    let area = area.halign(gtk::Align::Center);
    let area = area.accessible_role(gtk::AccessibleRole::Presentation).build();
    let (here, turn) = (Rc::new(Cell::new(1.0_f64)), Rc::new(Cell::new(0.0)));
    let (size, angle) = (here.clone(), turn.clone());
    let figures = signs::emblem();
    area.set_draw_func(move |_, cr, width, height| {
        cr.scale(f64::from(width) / 72.0, f64::from(height) / 72.0);
        figures(cr, angle.get() - (1.0 - size.get()) * 2.8, size.get());
    });
    let sets = |value: Rc<Cell<f64>>| {
        let area = area.downgrade();
        adw::CallbackAnimationTarget::new(move |now| {
            value.set(now);
            area.upgrade().iter().for_each(WidgetExt::queue_draw);
        })
    };
    let spring = adw::SpringParams::new(0.55, 1.0, 45.0);
    let lands = adw::SpringAnimation::new(&area, 0.0, 1.0, spring, sets(here));
    let turns = adw::TimedAnimation::new(&area, 0.0, std::f64::consts::TAU, 60_000, sets(turn));
    turns.set_easing(adw::Easing::Linear);
    turns.set_repeat_count(0);
    // Hidden, both end by themselves; where animations are switched off, they do not begin.
    area.connect_map(move |_| {
        lands.play();
        turns.play();
    });
    area
}

/// One thing to know. The one that is told now is unfolded.
fn told((good, title, about): (bool, &str, &str)) -> (gtk::ToggleButton, gtk::Revealer) {
    let row = gtk::Box::builder().spacing(12).build();
    let sign = if good { "object-select-symbolic" } else { "dialog-warning-symbolic" };
    row.append(&gtk::Image::builder().icon_name(sign).valign(gtk::Align::Start).build());
    let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
    let label = gtk::Label::builder().label(title).wrap(true).xalign(0.0);
    words.append(&label.css_classes(["heading"]).build());
    let more = gtk::Label::builder().label(about).wrap(true).xalign(0.0).margin_top(2);
    let more = gtk::Revealer::builder().child(&more.css_classes(["about"]).build()).build();
    words.append(&more);
    row.append(&words);
    let classes = ["flat", "fact", if good { "good" } else { "bad" }];
    let fact = gtk::ToggleButton::builder().child(&row).css_classes(classes).build();
    // Folded, it is still read out.
    let (title, about) = (Property::Label(title), Property::Description(about));
    fact.update_property(&[title, about]);
    fact.bind_property("active", &more, "reveal-child").build();
    (fact, more)
}

/// Shows the whole of it. The place of a widget is known only after the layout, that is from the second frame on.
fn into_sight(widget: &impl IsA<gtk::Widget>) {
    let frames = Cell::new(0);
    widget.add_tick_callback(move |widget, _| {
        if frames.replace(frames.get() + 1) < 2 {
            return glib::ControlFlow::Continue;
        }
        let view = widget.ancestor(gtk::Viewport::static_type()).and_downcast::<gtk::Viewport>();
        view.iter().for_each(|view| view.scroll_to(widget, None));
        glib::ControlFlow::Break
    });
}

/// The films go by one after another, with the words to each. Whoever has pressed anything looks at them at their own pace.
fn truth() -> (gtk::Box, gtk::DrawingArea) {
    let screen = Screen::new();
    let left = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18);
    let left = left.valign(gtk::Align::Center).hexpand(true).build();
    left.append(&arrives(headline(tr("What awaits you"), "title-1"), 0));
    left.append(&arrives(screen.area.clone(), 1));
    let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3);
    let list = list.valign(gtk::Align::Center).hexpand(true).build();
    let facts = facts().map(told);
    let alone = Rc::new(Cell::new(true));
    for (i, (fact, more)) in facts.iter().enumerate() {
        fact.set_widget_name(&format!("fact-{i}"));
        fact.set_group(facts.first().map(|(first, _)| first).filter(|_| i > 0));
        let touched = alone.clone();
        fact.connect_clicked(move |_| touched.set(false));
        // Only for whoever has pressed something: the run by itself would take the page out of their hands.
        let (row, by_itself) = (fact.downgrade(), alone.clone());
        more.connect_child_revealed_notify(move |more| {
            let open = more.is_child_revealed() && !by_itself.get();
            row.upgrade().filter(|_| open).iter().for_each(into_sight);
        });
        let (screen, alone) = (screen.clone(), alone.clone());
        let next = facts.get(i + 1).map(|(next, _)| next.downgrade());
        fact.connect_toggled(move |fact| {
            if fact.is_active() {
                let (next, alone) = (next.clone(), alone.clone());
                screen.show(i, move || {
                    let next =
                        next.as_ref().filter(|_| alone.get()).and_then(glib::WeakRef::upgrade);
                    next.iter().for_each(|next| next.set_active(true));
                });
            }
        });
        list.append(&arrives(fact.clone(), i + 2));
    }
    let both = gtk::Box::builder().spacing(24).homogeneous(true).build();
    both.append(&left);
    both.append(&list);
    let facts = facts.map(|(fact, _)| fact.downgrade());
    // From the beginning, or from where it was: a window that becomes narrow hides everything for a moment.
    both.connect_map(move |_| {
        let mut all = facts.iter().filter_map(glib::WeakRef::upgrade);
        let now = all.clone().find(ToggleButtonExt::is_active).or_else(|| all.next());
        if let Some(now) = now.filter(|_| alone.get()) {
            now.set_active(false);
            now.set_active(true);
        }
    });
    (both, screen.area.clone())
}

impl Welcome {
    pub fn new(form: &impl IsA<gtk::Widget>) -> Self {
        let buttons = [
            pill("hello-next", tr("Continue"), true),
            pill("hello-words", tr("I have 24 words"), false),
            pill("truth-accept", tr("Accept and continue"), true),
            pill("me-next", tr("Create the profile"), true),
        ];
        let [next, words, accept, create] = &buttons;

        let hello = gtk::Box::new(gtk::Orientation::Vertical, 12);
        hello.set_valign(gtk::Align::Center);
        let beta = gtk::Label::builder().label("Beta").css_classes(["beta", "caption-heading"]);
        let beta = beta.halign(gtk::Align::End).valign(gtk::Align::Start).build();
        let emblem = emblem(176);
        let logo = gtk::Overlay::builder().child(&emblem).halign(gtk::Align::Center).build();
        logo.add_overlay(&arrives(beta, 4));
        hello.append(&logo);
        hello.append(&arrives(headline("Pwnger", "title-4"), 2));
        hello.append(&arrives(headline(slogan(), "title-1"), 3));
        let about =
            headline(tr("No phone, no e-mail. Keys are created here and stay here"), "body");
        hello.append(&arrives(about, 4));
        let hello = page(&hello, 480, &[next.upcast_ref(), words.upcast_ref()]);

        let (facts, film) = truth();
        let agreement = agreement();
        let truth = page(&facts, 860, &[agreement.upcast_ref(), accept.upcast_ref()]);

        let me = gtk::Box::new(gtk::Orientation::Vertical, 12);
        me.set_valign(gtk::Align::Center);
        me.append(&arrives(headline(tr("Tell about yourself"), "title-1"), 0));
        let look = adw::Avatar::new(128, None, false);
        look.set_icon_name(Some("camera-photo-symbolic"));
        let label = tr("Choose a photo");
        let photo = gtk::Button::builder().name("me-photo").child(&look).tooltip_text(label);
        let photo = photo.css_classes(["flat", "circular"]).halign(gtk::Align::Center).build();
        photo.update_property(&[Property::Label(label)]);
        me.append(&arrives(photo.clone(), 1));
        let remove = pill("me-remove", tr("Remove the photo"), false);
        remove.set_visible(false);
        me.append(&remove);
        let name = limited("me-name", tr("Your name: {count} of {most}"), OWN_NAME);
        let words = tr("A line about yourself: {count} of {most}");
        let about = limited("me-about", words, ABOUT);
        me.append(&arrives(rows(&[&name, &about]), 2));
        let words = tr(
            "Only your contacts see this. Every field may stay empty, and all of it can be changed later.",
        );
        me.append(&arrives(note(words), 3));
        let notice = notice();
        me.append(&notice);
        let me = page(&me, 420, &[create.upcast_ref()]);

        let pages = gtk::Stack::builder().vhomogeneous(false).hhomogeneous(false).build();
        let all = [hello.upcast_ref(), truth.upcast_ref(), me.upcast_ref(), form.upcast_ref()];
        for (name, page) in NAMES.into_iter().zip::<[&gtk::Widget; 4]>(all) {
            pages.add_named(page, Some(name));
        }
        let frames = [hello, truth, me];
        Self {
            pages,
            bar: progress(0),
            back: crate::icon_button("back", "go-previous-symbolic", tr("Back")),
            step: Cell::new(PASSWORD),
            buttons,
            photo,
            remove,
            look,
            face: RefCell::default(),
            name,
            about,
            notice,
            truth: facts,
            film,
            frames,
            emblem,
        }
    }

    pub fn step(&self) -> usize {
        self.step.get()
    }

    /// `alone` — the page of the login is not a step of anything.
    pub fn show(&self, step: usize, alone: bool) {
        let before = self.step.replace(step);
        self.pages.set_transition_type(if step > before {
            gtk::StackTransitionType::SlideLeft
        } else {
            gtk::StackTransitionType::SlideRight
        });
        self.back.set_visible(!alone && step > HELLO);
        self.bar.set_visible(!alone);
        advance(&self.bar, step);
        for (i, name) in NAMES.into_iter().enumerate() {
            let Some(page) = self.pages.child_by_name(name) else { continue };
            if i == step {
                page.add_css_class("here");
                self.pages.set_visible_child(&page);
            } else {
                page.remove_css_class("here");
            }
        }
        let [next, _, accept, _] = &self.buttons;
        match step {
            HELLO => next.grab_focus(),
            TRUTH => accept.grab_focus(),
            PROFILE => self.name.grab_focus(),
            _ => false,
        };
    }

    pub fn me(&self) -> Me {
        let (name, about) = (self.name.text().into(), self.about.text().into());
        Me { name, about, face: self.face.borrow().clone() }
    }

    pub fn clear(&self) {
        self.name.set_text("");
        self.about.set_text("");
        self.put_face(None, None);
        self.busy(false);
    }

    /// A photo is being prepared.
    fn busy(&self, on: bool) {
        let [.., create] = &self.buttons;
        [&self.photo, &self.remove, create].iter().for_each(|button| button.set_sensitive(!on));
    }

    fn put_face(&self, face: Option<Vec<u8>>, look: Option<&gdk::Texture>) {
        self.notice.set_label("");
        self.remove.set_visible(face.is_some());
        self.look.set_custom_image(look);
        self.face.replace(face);
    }
}

/// How far the way of the first start has gone.
pub fn progress(step: usize) -> gtk::ProgressBar {
    let bar = gtk::ProgressBar::builder().name("steps").margin_start(18).margin_end(18);
    let bar = bar.margin_bottom(6).build();
    advance(&bar, step);
    bar
}

fn advance(bar: &gtk::ProgressBar, step: usize) {
    let to = (step + 1) as f64 / STEPS as f64;
    let target = adw::PropertyAnimationTarget::new(bar, "fraction");
    adw::TimedAnimation::new(bar, bar.fraction(), to, 400, target).play();
    let (now, most) = ((step + 1).to_string(), STEPS.to_string());
    let words = fill(tr("Step {count} of {most}"), &[("count", &now), ("most", &most)]);
    bar.update_property(&[Property::Label(&words)]);
}

impl App {
    pub(crate) fn connect_welcome(self: &Rc<Self>) {
        let welcome = &self.start.welcome;
        type Action = fn(&Rc<App>);
        let [next, words, accept, create] = &welcome.buttons;
        let buttons: [(&gtk::Button, Action); 7] = [
            (next, |app| app.start.go(TRUTH)),
            (words, |app| app.start.restore()),
            (accept, |app| app.start.go(PROFILE)),
            (create, |app| app.start.go(PASSWORD)),
            (&welcome.back, |app| app.start.back()),
            (&welcome.photo, |app| {
                app.pick(&photos(tr("Choose a photo")), false, App::new_face);
            }),
            (&welcome.remove, |app| app.start.welcome.put_face(None, None)),
        ];
        for (button, run) in buttons {
            let act = self.act(run);
            button.connect_clicked(move |_| act());
        }
        // Through the button: it waits for the photo.
        let create = create.clone();
        welcome.about.connect_entry_activated(move |_| {
            if create.is_sensitive() {
                create.emit_clicked();
            }
        });
        type Read = fn(&Rc<App>);
        let papers: [(&str, Read); 2] = [
            ("terms", |app| app.read_paper(Paper::Terms)),
            ("privacy", |app| app.read_paper(Paper::Privacy)),
        ];
        for (name, run) in papers {
            let (act, action) = (self.act(run), gio::SimpleAction::new(name, None));
            action.connect_activate(move |_, _| act());
            self.window.add_action(&action);
        }
    }

    /// The photo is cut and cleaned at once: a damaged one is better refused here than after the password.
    pub(crate) fn new_face(self: &Rc<Self>, file: &gio::File) {
        let Some(path) = file.path() else { return };
        let work = move || {
            let face = prepare_face(&read_most(&path, MAX_PICTURE)?)?;
            let look = picture(&face, 256).ok_or(ClientError::BadInput)?;
            Ok::<_, ClientError>((face, look))
        };
        self.start.welcome.busy(true);
        self.background(work, |app, result| {
            let welcome = &app.start.welcome;
            welcome.busy(false);
            if let Some((face, look)) = app.check(result) {
                welcome.put_face(Some(face), Some(&look));
            }
        });
    }

    /// The text lies in the program: no page on the net is asked for it.
    pub(crate) fn read_paper(self: &Rc<Self>, paper: Paper) {
        let (dialog, body) = dialog("paper", paper.title());
        dialog.set_content_width(640);
        for line in paper.read().lines().filter(|line| !line.trim().is_empty()) {
            let text = line.trim_start_matches('#');
            if text.len() < line.len() {
                // The first heading stands above the page already.
                if line.starts_with("##") {
                    let label = headline(text.trim(), "heading");
                    label.set_halign(gtk::Align::Start);
                    body.append(&label);
                }
                continue;
            }
            let label = gtk::Label::builder().wrap(true).xalign(0.0).build();
            // An address has no spaces.
            label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            let links = links(line);
            label.set_markup(&markup(line, &links));
            let app = Rc::downgrade(self);
            label.connect_activate_link(move |_, address| {
                let link = links.iter().find(|link| link.address == address);
                if let Some((app, link)) = app.upgrade().zip(link) {
                    app.ask_site(link);
                }
                glib::Propagation::Stop
            });
            body.append(&label);
        }
        dialog.present(Some(&self.window));
    }
}
