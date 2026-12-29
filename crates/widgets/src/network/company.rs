//! Signing in to a company network: the fields, and the form around them
//! that a network's row and the saved networks open.
//!
//! What is typed here goes to `join::sign_in` and nowhere else: no line of
//! this is logged, and nothing is stored.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Button, DropDown, Entry, Label, PasswordEntry, Revealer, Spinner, Widget};

use posture_devices::network::company::{Authority, Company, Method};
use posture_devices::network::model::{Failure, Snapshot};
use posture_ui::ui;

use super::hidden::revealer_in_view;
use super::wifi::{Ask, on_escape, password_entry};

/// What stands on the row of a network that nobody has to prove to be.
pub const ANYONE: &str = "Anyone can pretend to be this network and read your password.";
/// With iwd, which keeps such a network's sign-in in files of its own.
pub const IN_IWD: &str = "Has to be set up in iwd";
/// On a network whose sign-in is of a kind that is not made here.
pub const BEYOND: &str = "Its 192-bit sign-in is not supported";

const CERTIFICATES: [(&str, Authority); 3] = [
    ("The system's own", Authority::System),
    ("A file…", Authority::File),
    ("Do not check", Authority::Unchecked),
];
const METHODS: [(&str, Method); 4] = [
    ("Password (PEAP, MSCHAPv2)", Method::Peap),
    ("Password (TTLS, PAP)", Method::TtlsPap),
    ("Password (TTLS, MSCHAPv2)", Method::TtlsMschapv2),
    ("A certificate of your own", Method::Certificate),
];
const WHO: [&str; 2] = ["Only you", "Everybody on this computer"];

/// [`ANYONE`], as the last line of `row`.
pub fn anyone_line(row: &ui::Row) -> Label {
    let line = ui::text(ANYONE, ui::Text::Caption, ui::Tone::Danger);
    line.set_xalign(0.0);
    line.set_wrap(true);
    line.insert_after(
        &row.subtitle.parent().expect("a row's texts"),
        Some(&row.subtitle),
    );
    line
}

pub struct CompanyFields {
    pub root: gtk4::Box,
    user: Entry,
    password: PasswordEntry,
    server: Entry,
    server_box: gtk4::Box,
    certificate: DropDown,
    file: Entry,
    file_box: gtk4::Box,
    danger: Label,
    method: DropDown,
    own: Entry,
    own_box: gtk4::Box,
    stranger: Entry,
    who: DropDown,
    everybody: Label,
}

/// A field with a line under it that says what to write.
fn with_hint(label: &str, input: &Entry, hint: &str) -> gtk4::Box {
    let root = ui::vbox(1);
    root.append(&ui::field(label, input).root);
    if !hint.is_empty() {
        let line = ui::text(hint, ui::Text::Caption, ui::Tone::Muted);
        line.set_xalign(0.0);
        line.set_wrap(true);
        root.append(&line);
        input.update_property(&[gtk4::accessible::Property::Description(hint)]);
    }
    root
}

impl CompanyFields {
    pub fn new() -> Rc<CompanyFields> {
        let root = ui::vbox(4);
        let user = Entry::new();
        root.append(&ui::field("User name", &user).root);
        let password = password_entry();
        root.append(&ui::field("Password", &password).root);
        let server = Entry::new();
        let server_box = with_hint(
            "Server name",
            &server,
            "Your company can tell you, for example wifi.example.org",
        );
        root.append(&server_box);
        let certificate = ui::dropdown(&CERTIFICATES.map(|(words, _)| words));
        root.append(&ui::field("Certificate", &certificate).root);
        let file = Entry::new();
        let file_box = with_hint(
            "Certificate file",
            &file,
            "Where it is, for example ~/Documents/company.pem",
        );
        root.append(&file_box);
        let danger = ui::text(ANYONE, ui::Text::Label, ui::Tone::Danger);
        danger.set_xalign(0.0);
        danger.set_wrap(true);
        root.append(&danger);

        let other = ui::disclosure("Other ways to sign in");
        let more = ui::vbox(4);
        let method = ui::dropdown(&METHODS.map(|(words, _)| words));
        more.append(&ui::field("Method", &method).root);
        let own = Entry::new();
        let own_box = with_hint(
            "Your certificate",
            &own,
            "A .p12 file with its key. The password above is this file's",
        );
        more.append(&own_box);
        let stranger = Entry::new();
        more.append(&with_hint(
            "Name shown to strangers",
            &stranger,
            "Your user name is sent openly unless you fill this in, for example anonymous@example.org",
        ));
        let who = ui::dropdown(&WHO);
        more.append(&ui::field("Who can use it", &who).root);
        let everybody = ui::text(
            "Whoever may change networks here can then read your password",
            ui::Text::Caption,
            ui::Tone::Warning,
        );
        everybody.set_xalign(0.0);
        everybody.set_wrap(true);
        more.append(&everybody);
        other.body.append(&more);
        root.append(&other.root);

        let this = Rc::new(CompanyFields {
            root,
            user,
            password,
            server,
            server_box,
            certificate,
            file,
            file_box,
            danger,
            method,
            own,
            own_box,
            stranger,
            who,
            everybody,
        });
        for choice in [&this.certificate, &this.method, &this.who] {
            let weak = Rc::downgrade(&this);
            choice.connect_selected_notify(move |_| {
                if let Some(fields) = weak.upgrade() {
                    fields.follow();
                }
            });
        }
        this.follow();
        this
    }

    /// Show the fields that the choices ask for.
    fn follow(&self) {
        let authority = CERTIFICATES[self.certificate.selected() as usize].1;
        self.server_box
            .set_visible(authority != Authority::Unchecked);
        self.danger.set_visible(authority == Authority::Unchecked);
        self.file_box.set_visible(authority == Authority::File);
        self.own_box
            .set_visible(METHODS[self.method.selected() as usize].1 == Method::Certificate);
        self.everybody.set_visible(self.who.selected() == 1);
    }

    /// `f` runs on every change, and `enter` on Enter in a field.
    pub fn connect(&self, f: Rc<dyn Fn()>, enter: Rc<dyn Fn()>) {
        for entry in [
            &self.user,
            &self.server,
            &self.file,
            &self.own,
            &self.stranger,
        ] {
            let (f, enter) = (f.clone(), enter.clone());
            entry.connect_changed(move |_| f());
            entry.connect_activate(move |_| enter());
        }
        let changed = f.clone();
        self.password.connect_changed(move |_| changed());
        self.password.connect_activate(move |_| enter());
        for choice in [&self.certificate, &self.method, &self.who] {
            let f = f.clone();
            choice.connect_selected_notify(move |_| f());
        }
    }

    pub fn read(&self, ssid: &str, hidden: bool) -> Company {
        Company {
            ssid: ssid.into(),
            hidden,
            user: self.user.text().into(),
            password: self.password.text().into(),
            method: METHODS[self.method.selected() as usize].1,
            authority: CERTIFICATES[self.certificate.selected() as usize].1,
            authority_file: self.file.text().into(),
            server: self.server.text().into(),
            own_certificate: self.own.text().into(),
            stranger_name: self.stranger.text().into(),
            everybody: self.who.selected() == 1,
        }
    }

    pub fn fill(&self, c: &Company) {
        self.user.set_text(&c.user);
        self.password.set_text(&c.password);
        self.server.set_text(&c.server);
        let at = |found: Option<usize>| found.unwrap_or(0) as u32;
        let authority = CERTIFICATES.iter().position(|(_, a)| *a == c.authority);
        self.certificate.set_selected(at(authority));
        self.file.set_text(&c.authority_file);
        let method = METHODS.iter().position(|(_, m)| *m == c.method);
        self.method.set_selected(at(method));
        self.own.set_text(&c.own_certificate);
        self.stranger.set_text(&c.stranger_name);
        self.who.set_selected(u32::from(c.everybody));
    }

    pub fn clear(&self) {
        self.fill(&Company::default());
    }

    pub fn forget_password(&self) {
        self.password.set_text("");
    }

    /// The first field with nothing in it, or the password.
    pub fn grab_focus(&self) {
        if self.user.text().is_empty() {
            self.user.grab_focus();
        } else {
            self.password.grab_focus();
        }
    }

    #[cfg(test)]
    pub fn named(&self) -> Vec<gtk4::Accessible> {
        vec![
            self.user.clone().upcast(),
            self.password.clone().upcast(),
            self.server.clone().upcast(),
            self.certificate.clone().upcast(),
            self.file.clone().upcast(),
            self.method.clone().upcast(),
            self.own.clone().upcast(),
            self.stranger.clone().upcast(),
            self.who.clone().upcast(),
        ]
    }
}

/// Of a saved sign-in, what may be filled in for somebody. Anybody who may
/// change networks can save one for everybody, with a server of their own in
/// it: who is asked for a password names the server themselves.
fn trusted(saved: &Company) -> Company {
    if !saved.everybody {
        return saved.clone();
    }
    Company {
        ssid: saved.ssid.clone(),
        hidden: saved.hidden,
        user: saved.user.clone(),
        everybody: true,
        ..Default::default()
    }
}

/// The fields with Cancel and Join, for one network at a time.
pub struct CompanyForm {
    pub root: Revealer,
    fields: Rc<CompanyFields>,
    title: Label,
    note: Label,
    spinner: Spinner,
    join: Button,
    network: RefCell<(String, bool)>,
    /// It asked for a join that has not ended.
    asked: Cell<bool>,
    /// What had the focus before.
    back: gtk4::glib::WeakRef<Widget>,
}

impl CompanyForm {
    pub fn new(ask: Rc<dyn Fn(Ask)>) -> Rc<CompanyForm> {
        let root = revealer_in_view();
        let inside = ui::vbox(4);
        ui::pad(&inside, 4);
        let title = ui::heading("");
        title.set_xalign(0.0);
        title.set_visible(false);
        inside.append(&title);
        let fields = CompanyFields::new();
        inside.append(&fields.root);
        let note = ui::text("", ui::Text::Label, ui::Tone::Muted);
        note.set_xalign(0.0);
        note.set_hexpand(true);
        note.set_wrap(true);
        let spinner = Spinner::new();
        spinner.set_visible(false);
        let cancel = ui::button_with(ui::Face::Label("Cancel"), ui::Kind::Flat, ui::Size::Small);
        let join = ui::button_with(ui::Face::Label("Join"), ui::Kind::Primary, ui::Size::Small);
        let end = ui::hbox(2);
        end.append(&spinner);
        end.append(&note);
        end.append(&cancel);
        end.append(&join);
        inside.append(&end);
        root.set_child(Some(&inside));

        let this = Rc::new(CompanyForm {
            root,
            fields,
            title,
            note,
            spinner,
            join,
            network: RefCell::default(),
            asked: Cell::new(false),
            back: gtk4::glib::WeakRef::new(),
        });
        let check: Rc<dyn Fn()> = {
            let weak = Rc::downgrade(&this);
            Rc::new(move || {
                if let Some(form) = weak.upgrade() {
                    form.check();
                }
            })
        };
        let go: Rc<dyn Fn()> = {
            let (weak, ask) = (Rc::downgrade(&this), ask.clone());
            Rc::new(move || {
                if let Some(form) = weak.upgrade()
                    && form.join.is_sensitive()
                {
                    form.asked.set(true);
                    ask(Ask::Company(Box::new(form.read())));
                }
            })
        };
        this.fields.connect(check, go.clone());
        this.join.connect_clicked(move |_| go());
        let leave: Rc<dyn Fn()> = {
            let weak = Rc::downgrade(&this);
            Rc::new(move || {
                if let Some(form) = weak.upgrade() {
                    if form.asked.get() {
                        ask(Ask::Stop);
                    }
                    form.close();
                }
            })
        };
        let l = leave.clone();
        cancel.connect_clicked(move |_| l());
        on_escape(&inside, leave);
        this
    }

    fn read(&self) -> Company {
        let (ssid, hidden) = self.network.borrow().clone();
        self.fields.read(&ssid, hidden)
    }

    pub fn is_open(&self) -> bool {
        self.root.reveals_child()
    }

    /// Say above the fields whose sign-in it is, where no row does.
    pub fn show_title(&self) {
        self.title.set_visible(true);
    }

    /// Open it for `ssid`, with what is saved for it. What was typed for the
    /// same network stays.
    pub fn open(&self, ssid: &str, before: Option<&Company>, back: &impl IsA<Widget>) {
        if self.network.borrow().0 != ssid {
            self.forget();
            *self.network.borrow_mut() = (ssid.into(), before.is_some_and(|b| b.hidden));
            self.title.set_label(ssid);
            if let Some(before) = before {
                self.fields.fill(&trusted(before));
            }
        }
        self.back.set(Some(back.upcast_ref()));
        self.check();
        self.root.set_reveal_child(true);
        self.fields.grab_focus();
    }

    /// Close it and forget what was typed. While a join runs only the
    /// password goes, which the join has: the rest is there if it fails.
    pub fn forget(&self) {
        if self.asked.get() {
            self.fields.forget_password();
            return;
        }
        self.root.set_reveal_child(false);
        *self.network.borrow_mut() = Default::default();
        self.fields.clear();
        self.busy(false);
    }

    pub fn close(&self) {
        let had_focus = self.root.focus_child().is_some();
        self.asked.set(false);
        self.forget();
        if had_focus && let Some(back) = self.back.upgrade() {
            back.grab_focus();
        }
    }

    fn check(&self) {
        if self.asked.get() {
            return;
        }
        let missing = self.read().missing();
        self.join.set_sensitive(missing.is_none());
        self.say(missing.unwrap_or_default(), ui::Tone::Muted);
    }

    fn say(&self, words: &str, tone: ui::Tone) {
        self.note.set_label(words);
        ui::set_tone(&self.note, tone);
    }

    /// Why a saved sign-in did not work, over the same fields.
    pub fn say_why(&self, words: &str) {
        self.say(words, ui::Tone::Danger);
    }

    fn busy(&self, busy: bool) {
        self.spinner.set_visible(busy);
        self.spinner.set_spinning(busy);
        self.fields.root.set_sensitive(!busy);
    }

    /// Draw the join it asked for, as the hidden network's form does.
    pub fn update(&self, snap: &Snapshot, joining: Option<&str>, failure: Option<&Failure>) {
        if !self.asked.get() {
            return;
        }
        let ssid = self.network.borrow().0.clone();
        if let Some(f) = failure.filter(|f| f.ssid == ssid) {
            self.asked.set(false);
            self.busy(false);
            self.check();
            self.say(&f.text, ui::Tone::Danger);
            self.root.set_reveal_child(true);
            self.fields.grab_focus();
        } else if joining == Some(ssid.as_str()) {
            self.busy(true);
            self.join.set_sensitive(false);
            let stage = snap.activating.as_ref().filter(|a| a.ssid == ssid);
            self.say(stage.map_or("Connecting…", |a| a.stage), ui::Tone::Accent);
        } else {
            self.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posture_ui::gtk_test;

    type Asks = Rc<RefCell<Vec<Ask>>>;

    fn form() -> (Rc<CompanyForm>, Asks) {
        let asks: Asks = Rc::default();
        let a = asks.clone();
        let form = CompanyForm::new(Rc::new(move |ask| a.borrow_mut().push(ask)));
        form.open("Example Staff", None, &gtk4::Button::new());
        (form, asks)
    }

    #[test]
    fn join_stays_off_and_says_why_until_the_server_can_be_checked() {
        gtk_test::run("the company form", || {
            let (form, asks) = form();
            assert_eq!(form.note.label(), "Your user name is needed");
            form.fields.user.set_text("user");
            form.fields.password.set_text("hunter22");
            assert!(!form.join.is_sensitive());
            assert!(form.note.label().starts_with("The server name is needed"));
            form.fields.password.emit_activate();
            assert!(asks.borrow().is_empty(), "Enter is no way around it");

            form.fields.certificate.set_selected(2);
            assert!(form.join.is_sensitive() && form.fields.danger.is_visible());
            form.fields.certificate.set_selected(0);
            assert!(!form.join.is_sensitive() && !form.fields.danger.is_visible());
            form.fields.server.set_text("wifi.example.org");
            assert!(form.join.is_sensitive() && form.note.label().is_empty());
            form.fields.password.emit_activate();
            let wanted = Company {
                ssid: "Example Staff".into(),
                user: "user".into(),
                password: "hunter22".into(),
                server: "wifi.example.org".into(),
                ..Default::default()
            };
            assert!(asks.borrow()[..] == [Ask::Company(Box::new(wanted))]);
        });
    }

    #[test]
    fn a_failed_sign_in_keeps_what_was_typed_and_one_that_is_up_forgets_it() {
        gtk_test::run("the company form's join", || {
            let (form, _asks) = form();
            let snap = Snapshot::default();
            form.fields.user.set_text("user");
            form.fields.password.set_text("hunter23");
            form.fields.server.set_text("wifi.example.org");
            form.join.emit_clicked();
            form.update(&snap, Some("Example Staff"), None);
            assert!(!form.fields.root.is_sensitive());
            // The page goes while the join runs.
            form.forget();
            let failed = Failure {
                ssid: "Example Staff".into(),
                text: "Wrong user name or password".into(),
                needs_password: true,
            };
            form.update(&snap, None, Some(&failed));
            assert_eq!(form.note.label(), "Wrong user name or password");
            assert_eq!(form.fields.user.text(), "user");
            assert!(form.fields.password.text().is_empty(), "the page was gone");
            form.fields.password.set_text("hunter23");
            assert!(form.join.is_sensitive());

            form.join.emit_clicked();
            form.update(&snap, None, None);
            assert!(!form.is_open());
            assert!(form.read() == Company::default());
        });
    }

    #[test]
    fn a_saved_one_opens_as_it_was_saved_without_its_password() {
        gtk_test::run("the saved company network", || {
            let (form, _asks) = form();
            let saved = Company {
                ssid: "Example Guests".into(),
                user: "user".into(),
                method: Method::TtlsPap,
                authority: Authority::Unchecked,
                stranger_name: "anonymous@example.org".into(),
                ..Default::default()
            };
            form.open("Example Guests", Some(&saved), &gtk4::Button::new());
            assert!(form.read() == saved);
            assert_eq!(form.note.label(), "Your password is needed");
            // Somebody else may have made this one.
            let shared = Company {
                ssid: "Example Staff".into(),
                everybody: true,
                authority: Authority::Unchecked,
                server: "wifi.example.net".into(),
                ..saved
            };
            form.open("Example Staff", Some(&shared), &gtk4::Button::new());
            let read = form.read();
            assert!(read.server.is_empty() && read.authority == Authority::System);
            assert!(read.method == Method::Peap && read.user == "user");
        });
    }

    #[test]
    fn every_field_has_a_name_and_the_form_is_freed() {
        gtk_test::run("the company form's names", || {
            let (form, _asks) = form();
            for field in form.fields.named() {
                assert!(gtk4::test_accessible_has_property(
                    &field,
                    gtk4::AccessibleProperty::Label
                ));
            }
            let root = form.root.clone();
            drop(form);
            gtk_test::assert_freed("the company form", root);
        });
    }
}
