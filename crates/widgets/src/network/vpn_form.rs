//! A VPN from a file: a button under the VPNs, and what is in the file it was
//! given, to read before anything is saved.
//!
//! Who made the file is not known. What it would do is said first: which
//! server, which traffic, and what it wanted that it does not get
//! (`posture_devices::network::vpn_file`). There is no "Copy as Nix" for it:
//! its keys would be in it.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Button, Entry, Label, Revealer, Spinner};

use posture_devices::network::VpnConnection;
use posture_devices::network::service::{Adding, Command, NetworkService};
use posture_devices::network::vpn_file::{Fault, VpnFile, some_of};
use posture_ui::ui;

use super::details::{Line, fact};
use super::hidden::revealer_in_view;
use super::wifi::on_escape;

/// The lines, in order. One without a value is hidden.
const LINES: [&str; 5] = [
    "Server",
    "Traffic",
    "DNS servers",
    "Uses files beside it",
    "Left out",
];
/// Commands shown before "and 3 more". None of them runs.
const MOST: usize = 4;
const LONGEST_NAME: i32 = 60;

const RUNS: &str =
    "This file wants to run commands. They are left out, so a kill switch in it does not work.";
const PLUGIN: &str = "networking.networkmanager.plugins = [ pkgs.networkmanager-openvpn ];";
const TAKEN: &str = "There is a VPN with this name already";

/// Asks for a file with what it is given, near the button.
pub type Chooser = Rc<dyn Fn(&Button, Box<dyn FnOnce(PathBuf)>)>;

pub struct VpnForm {
    pub root: gtk4::Box,
    pub opener: Button,
    form: Revealer,
    title: Label,
    name: Entry,
    lines: Vec<Line>,
    runs: Label,
    note: Label,
    spinner: Spinner,
    add: Button,
    /// Why there is no form for a file.
    trouble: gtk4::Box,
    words: Label,
    copy: Button,
    chooser: RefCell<Option<Chooser>>,
    service: Rc<NetworkService>,
    shown: RefCell<Option<Adding>>,
    /// The names that are in use.
    taken: RefCell<Vec<String>>,
    nixos: Cell<bool>,
}

impl VpnForm {
    pub fn new(service: &Rc<NetworkService>) -> Rc<VpnForm> {
        let opener = ui::button_with(
            ui::Face::Label("Add from a file…"),
            ui::Kind::Flat,
            ui::Size::Small,
        );
        opener.set_halign(gtk4::Align::Center);
        opener.set_tooltip_text(Some("A WireGuard or an OpenVPN file"));
        let root = ui::vbox(0);
        root.append(&opener);

        let trouble = ui::vbox(1);
        trouble.add_css_class("device-trouble");
        let words = ui::text("", ui::Text::Label, ui::Tone::Danger);
        words.set_wrap(true);
        words.set_xalign(0.0);
        let copy = crate::nixos::copy_button(PLUGIN);
        ui::a11y::describe(&copy, &words);
        trouble.append(&words);
        trouble.append(&copy);
        trouble.set_visible(false);
        root.append(&trouble);

        let form = revealer_in_view();
        let card = ui::group(0);
        let fields = ui::vbox(4);
        ui::pad(&fields, 4);
        card.append(&fields);
        let title = ui::text("", ui::Text::Body, ui::Tone::Fg);
        ui::set_weight(&title, ui::Weight::Strong);
        title.set_xalign(0.0);
        fields.append(&title);
        let name = Entry::builder().max_length(LONGEST_NAME).build();
        fields.append(&ui::field("Name", &name).root);
        let facts = ui::vbox(0);
        let lines = LINES.map(|name| fact(&facts, name)).into();
        fields.append(&facts);
        let wrapped = |tone| {
            let label = ui::text("", ui::Text::Label, tone);
            label.set_wrap(true);
            label.set_xalign(0.0);
            label
        };
        let runs = wrapped(ui::Tone::Warning);
        runs.set_label(RUNS);
        fields.append(&runs);
        let only = wrapped(ui::Tone::Muted);
        only.set_label("Only you can use it, and it connects when you turn it on.");
        fields.append(&only);

        let note = wrapped(ui::Tone::Danger);
        note.set_hexpand(true);
        let spinner = Spinner::new();
        spinner.set_visible(false);
        let cancel = ui::button_with(ui::Face::Label("Cancel"), ui::Kind::Flat, ui::Size::Small);
        let add = ui::button_with(ui::Face::Label("Add"), ui::Kind::Primary, ui::Size::Small);
        let end = ui::hbox(2);
        end.append(&spinner);
        end.append(&note);
        end.append(&cancel);
        end.append(&add);
        fields.append(&end);
        form.set_child(Some(&card));
        root.append(&form);

        let this = Rc::new(VpnForm {
            root,
            opener,
            form,
            title,
            name,
            lines,
            runs,
            note,
            spinner,
            add,
            trouble,
            words,
            copy,
            chooser: RefCell::default(),
            service: service.clone(),
            shown: RefCell::default(),
            taken: RefCell::default(),
            nixos: Cell::new(posture_host::Host::here().nixos),
        });
        // Weak: every one of these is held by a widget of the form.
        let with = |f: fn(&VpnForm)| {
            let weak = Rc::downgrade(&this);
            move || {
                if let Some(form) = weak.upgrade() {
                    f(&form);
                }
            }
        };
        let choose = with(VpnForm::choose);
        this.opener.connect_clicked(move |_| choose());
        let check = with(VpnForm::check);
        this.name.connect_changed(move |_| check());
        let go = with(VpnForm::add);
        this.add.connect_clicked(move |_| go());
        let go = with(VpnForm::add);
        this.name.connect_activate(move |_| go());
        let leave = with(|form| form.service.send(Command::DropVpn));
        let l = leave.clone();
        cancel.connect_clicked(move |_| l());
        on_escape(&fields, Rc::new(leave));
        this
    }

    pub fn set_chooser(&self, chooser: Chooser) {
        *self.chooser.borrow_mut() = Some(chooser);
    }

    fn choose(&self) {
        // Out of the borrow first: the settings are put away for it.
        let chooser = self.chooser.borrow().clone();
        if let Some(chooser) = chooser {
            let service = self.service.clone();
            chooser(
                &self.opener,
                Box::new(move |path| service.send(Command::ReadVpn(path))),
            );
        }
    }

    fn add(&self) {
        if self.add.is_sensitive() {
            let name = self.name.text().trim().to_string();
            self.service.send(Command::AddVpn(name));
        }
    }

    /// The page is gone: no keys wait for somebody who may not come back.
    pub fn leave(&self) {
        // One that is being saved ends by itself.
        let waits = !matches!(
            self.service.state().vpn_file,
            None | Some(Adding::Saving(_))
        );
        if waits {
            self.service.send(Command::DropVpn);
        }
    }

    pub fn update(&self, adding: Option<&Adding>, vpns: &[VpnConnection]) {
        *self.taken.borrow_mut() = vpns.iter().map(|v| v.name.clone()).collect();
        let was = self.shown.replace(adding.cloned());
        if was.as_ref() == adding {
            self.check();
            return;
        }
        let reading = matches!(adding, Some(Adding::Reading));
        let saving = matches!(adding, Some(Adding::Saving(_)));
        self.spinner.set_visible(saving);
        self.spinner.set_spinning(saving);
        self.name.set_sensitive(!saving);
        self.opener.set_sensitive(!reading);
        self.opener.set_label(if reading {
            "Reading the file…"
        } else {
            "Add from a file…"
        });
        let bad = match adding {
            Some(Adding::Bad(fault)) => Some(fault),
            _ => None,
        };
        self.trouble.set_visible(bad.is_some());
        if let Some(fault) = bad {
            self.say_bad(fault);
        }

        let file = match adding {
            Some(Adding::Ready(f) | Adding::Saving(f) | Adding::Refused(f, _)) => Some(f),
            _ => None,
        };
        if let Some(Adding::Ready(file)) = adding {
            self.fill(file);
        }
        let had_focus = self.form.focus_child().is_some();
        self.form.set_reveal_child(file.is_some());
        self.opener.set_visible(file.is_none());
        self.check();
        match adding {
            Some(Adding::Ready(_)) => {
                self.name.grab_focus();
            }
            Some(Adding::Refused(_, fault)) => {
                self.name.grab_focus();
                ui::a11y::say(&self.note, fault.words());
            }
            None => {
                self.name.set_text("");
                if had_focus {
                    self.opener.grab_focus();
                }
                if matches!(was, Some(Adding::Saving(_))) {
                    ui::a11y::say(&self.opener, "Added");
                }
            }
            _ => {}
        }
    }

    fn say_bad(&self, fault: &Fault) {
        let missing = *fault == Fault::NoOpenVpn;
        let mut words = fault.words().to_string();
        if missing {
            words.push_str(if self.nixos.get() {
                ". Add its plugin to your NixOS configuration and rebuild."
            } else {
                ". Install its plugin, which is often called networkmanager-openvpn."
            });
        }
        self.words.set_label(&words);
        self.copy.set_visible(missing && self.nixos.get());
        ui::a11y::say(&self.words, &words);
    }

    fn fill(&self, file: &VpnFile) {
        self.title
            .set_label(&format!("New {} VPN", file.kind.name()));
        self.name.set_text(&file.name);
        let mut out: Vec<String> = file.commands.iter().take(MOST).cloned().collect();
        if file.commands.len() > MOST {
            out.push(format!("and {} more", file.commands.len() - MOST));
        }
        if !file.ignored.is_empty() {
            out.push(file.ignored.join(", "));
        }
        let values = [
            some_of(&file.servers, 100),
            file.traffic.words(),
            file.dns_words(),
            some_of(&file.beside, 100),
            out.join("\n"),
        ];
        for (line, value) in self.lines.iter().zip(&values) {
            line.root.set_visible(!value.is_empty());
            line.value.set_label(value);
        }
        let runs = !file.commands.is_empty();
        self.runs.set_visible(runs);
        // Read out in one go: only the name has the focus.
        let facts = LINES.iter().zip(&values).filter(|(_, v)| !v.is_empty());
        let mut words = vec![self.title.label().to_string()];
        words.extend(facts.map(|(name, value)| format!("{name}: {value}")));
        if runs {
            words.push(RUNS.into());
        }
        ui::a11y::say(&self.title, &words.join(". "));
    }

    fn check(&self) {
        let shown = self.shown.borrow();
        let name = self.name.text();
        let taken = self.taken.borrow().iter().any(|n| n == name.trim());
        let saving = matches!(*shown, Some(Adding::Saving(_)));
        // Its own name, once it is there.
        let taken = taken && !saving;
        self.add
            .set_sensitive(!saving && !taken && !name.trim().is_empty());
        let words = match &*shown {
            Some(Adding::Saving(_)) => "",
            _ if taken => TAKEN,
            Some(Adding::Refused(_, fault)) => fault.words(),
            _ => "",
        };
        self.note.set_label(words);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posture_devices::network::fixture;
    use posture_ui::gtk_test;

    fn form(state: &str) -> (Rc<VpnForm>, Rc<NetworkService>) {
        let service = NetworkService::fixture(fixture::state(state));
        let form = VpnForm::new(&service);
        draw(&form, &service);
        service.sent();
        (form, service)
    }

    fn draw(form: &VpnForm, service: &NetworkService) {
        let state = service.state();
        form.update(state.vpn_file.as_ref(), &state.snap.vpns);
    }

    fn line(form: &VpnForm, name: &str) -> Option<String> {
        let at = LINES.iter().position(|l| *l == name).expect("a line");
        let line = &form.lines[at];
        line.root
            .is_visible()
            .then(|| line.value.label().to_string())
    }

    #[test]
    fn a_file_is_read_before_it_is_added() {
        gtk_test::run("a vpn file's form", || {
            let (form, service) = form("vpn-file");
            assert!(form.form.reveals_child() && !form.opener.is_visible());
            assert_eq!(form.title.label(), "New WireGuard VPN");
            assert_eq!(form.name.text(), "Example Lab");
            assert_eq!(line(&form, "Server").unwrap(), "vpn.example.com:51820");
            assert_eq!(line(&form, "Traffic").unwrap(), "Only for: 10.0.0.0/8");
            assert!(line(&form, "Left out").unwrap().contains("PostUp"));
            assert!(line(&form, "Uses files beside it").is_none());
            assert!(form.runs.is_visible());

            form.name.set_text("Office");
            assert!(!form.add.is_sensitive());
            assert_eq!(form.note.label(), TAKEN);
            form.name.set_text(" ");
            assert!(!form.add.is_sensitive());
            form.name.set_text(" Lab ");
            // A redraw for another reason keeps what was typed.
            draw(&form, &service);
            assert_eq!(form.name.text(), " Lab ");
            form.name.emit_activate();
            assert!(service.sent() == [Command::AddVpn("Lab".into())]);
        });
    }

    #[test]
    fn what_cannot_be_read_says_why_and_leaves_the_button() {
        gtk_test::run("a bad vpn file", || {
            let (form, service) = form("vpn-file-bad");
            assert!(!form.form.reveals_child() && form.opener.is_visible());
            assert!(form.trouble.is_visible() && !form.copy.is_visible());
            assert_eq!(form.words.label(), "The key on line 2 is not a valid one");
            for nixos in [true, false] {
                form.nixos.set(nixos);
                form.update(None, &[]);
                form.update(Some(&Adding::Bad(Fault::NoOpenVpn)), &[]);
                assert!(form.words.label().starts_with(Fault::NoOpenVpn.words()));
                assert_eq!(form.copy.is_visible(), nixos);
            }
            service.set_fixture(fixture::state(""));
            draw(&form, &service);
            assert!(!form.trouble.is_visible());
        });
    }

    #[test]
    fn a_page_that_goes_forgets_the_file_unless_it_is_being_saved() {
        gtk_test::run("leaving a vpn file", || {
            let (form, service) = form("vpn-file");
            form.leave();
            assert!(service.sent() == [Command::DropVpn]);
            let mut state = service.state();
            let Some(Adding::Ready(file)) = state.vpn_file else {
                panic!("a file")
            };
            state.vpn_file = Some(Adding::Saving(file));
            service.set_fixture(state);
            draw(&form, &service);
            assert!(!form.add.is_sensitive() && !form.name.is_sensitive());
            form.leave();
            service.set_fixture(fixture::state(""));
            form.leave();
            assert!(service.sent().is_empty());
        });
    }

    #[test]
    fn every_field_has_a_name_and_the_form_is_freed() {
        gtk_test::run("the vpn form's names", || {
            let (form, _service) = form("vpn-file");
            assert_eq!(ui::a11y::nameless(&form.root), Vec::<String>::new());
            let root = form.root.clone();
            drop(form);
            gtk_test::assert_freed("the vpn file's form", root);
        });
    }
}
