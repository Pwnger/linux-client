//! The first start: what Pwnger is, what awaits a person here, who they are. The password comes after that.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib, gsk};
use msgr_core::client::{Client, ClientError};
use msgr_core::content::{ABOUT, OWN_NAME};
use msgr_core::media::{MAX_PICTURE, prepare_face, read_most};
use msgr_core::styled::links;
use msgr_words::first::{Paper, consent, facts, slogan};

use crate::App;
use crate::dialogs::{dialog, note, notice, rows};
use crate::emphasis::markup;
use crate::stories::{limited, photos, picture};
use crate::tr::{fill, tr};

pub const HELLO: usize = 0;
pub const TRUTH: usize = 1;
pub const PROFILE: usize = 2;
/// The page with the password belongs to the login.
pub const PASSWORD: usize = 3;
/// The last one shows the 24 words.
const STEPS: usize = 5;
const NAMES: [&str; 4] = ["hello", "truth", "me", "form"];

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
/// One for each of the facts.
pub(crate) const SIGNS: [&str; 9] = [
    "notifications-disabled-symbolic",
    "view-conceal-symbolic",
    "avatar-default-symbolic",
    "network-workgroup-symbolic",
    "channel-secure-symbolic",
    "document-open-recent-symbolic",
    "battery-low-symbolic",
    "network-transmit-receive-symbolic",
    "system-users-symbolic",
];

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
    look: adw::Avatar,
    /// Already cut and cleaned.
    face: RefCell<Option<Vec<u8>>>,
    name: adw::EntryRow,
    about: adw::EntryRow,
    /// What went wrong with the photo.
    pub notice: gtk::Label,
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
    (0..SIGNS.len() + 3).map(late).collect()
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
    let foot = foot.margin_start(18).margin_end(18).margin_top(6).margin_bottom(18).build();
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

fn emblem() -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().width_request(176).height_request(176);
    let area = area.halign(gtk::Align::Center).css_classes(["lands"]);
    let area = area.accessible_role(gtk::AccessibleRole::Presentation).build();
    area.set_draw_func(|_, cr, width, height| {
        cr.scale(f64::from(width) / 72.0, f64::from(height) / 72.0);
        for (path, [red, green, blue]) in EMBLEM {
            if let Ok(path) = gsk::Path::parse(path) {
                path.to_cairo(cr);
                cr.set_source_rgb(red, green, blue);
                let _ = cr.fill();
            }
        }
    });
    area
}

/// One thing to know: in a wide window they stand side by side.
fn card(sign: &str, (good, title, about): (bool, &str, &str)) -> gtk::Box {
    let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6);
    let card = card.css_classes(["card", "fact", if good { "good" } else { "bad" }]).build();
    let head = gtk::Box::builder().spacing(10).build();
    let icon = gtk::Image::builder().icon_name(sign).pixel_size(20);
    head.append(&icon.accessible_role(gtk::AccessibleRole::Presentation).build());
    let label = gtk::Label::builder().label(title).wrap(true).xalign(0.0).max_width_chars(16);
    head.append(&label.css_classes(["heading"]).build());
    card.append(&head);
    let about = note(about);
    // By this the row knows how many cards it has room for.
    about.set_max_width_chars(24);
    card.append(&about);
    card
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
        let logo = gtk::Overlay::builder().child(&emblem()).halign(gtk::Align::Center).build();
        logo.add_overlay(&arrives(beta, 4));
        hello.append(&logo);
        hello.append(&arrives(headline("Pwnger", "title-4"), 2));
        hello.append(&arrives(headline(slogan(), "title-1"), 3));
        let about =
            headline(tr("No phone, no e-mail. Keys are created here and stay here"), "body");
        hello.append(&arrives(about, 4));
        let hello = page(&hello, 480, &[next.upcast_ref(), words.upcast_ref()]);

        let truth = gtk::Box::new(gtk::Orientation::Vertical, 18);
        truth.append(&arrives(headline(tr("What awaits you"), "title-1"), 0));
        let cards = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None);
        let cards = cards.homogeneous(true).min_children_per_line(1).max_children_per_line(3);
        let cards = cards.row_spacing(12).column_spacing(12).build();
        for (i, (sign, fact)) in SIGNS.into_iter().zip(facts()).enumerate() {
            let child = gtk::FlowBoxChild::builder().child(&card(sign, fact)).focusable(false);
            cards.append(&arrives(child.build(), i + 1));
        }
        truth.append(&cards);
        let agreement = agreement();
        let truth = page(&truth, 860, &[agreement.upcast_ref(), accept.upcast_ref()]);

        let me = gtk::Box::new(gtk::Orientation::Vertical, 12);
        me.set_valign(gtk::Align::Center);
        me.append(&arrives(headline(tr("Tell about yourself"), "title-1"), 0));
        let look = adw::Avatar::new(128, None, false);
        look.set_icon_name(Some("camera-photo-symbolic"));
        let label = tr("Choose a photo");
        let photo = gtk::Button::builder().name("me-photo").child(&look).tooltip_text(label);
        let photo = photo.css_classes(["flat", "circular"]).halign(gtk::Align::Center).build();
        photo.update_property(&[gtk::accessible::Property::Label(label)]);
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
    bar.update_property(&[gtk::accessible::Property::Label(&words)]);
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
            label.set_markup(&markup(line, &links(line)));
            let app = Rc::downgrade(self);
            label.connect_activate_link(move |_, address| {
                if let Some(app) = app.upgrade() {
                    app.launch(address);
                }
                glib::Propagation::Stop
            });
            body.append(&label);
        }
        dialog.present(Some(&self.window));
    }
}
