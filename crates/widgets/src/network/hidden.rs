//! Joining a network that does not broadcast its name: a button under the
//! list, and the form it opens in its place.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Button, DropDown, Entry, PasswordEntry, Revealer, RevealerTransitionType, Spinner};

use posture_devices::network::model::{Failure, Snapshot};
use posture_ui::ui;

use super::wifi::{Ask, password_entry};

/// The choices of Security, and the label each has on a listed network. A
/// password's is WPA2's, which takes WPA3 as well (`network::join`).
const SECURITY: [(&str, &str); 2] = [("Password", "WPA2"), ("Open", "")];

/// A network's name is at most this many bytes.
const LONGEST_NAME: usize = 32;

pub struct HiddenForm {
    pub root: gtk4::Box,
    /// The button that opens it, for the section to place.
    pub opener: Button,
    form: Revealer,
    name: Entry,
    security: DropDown,
    password: PasswordEntry,
    note: gtk4::Label,
    spinner: Spinner,
    join: Button,
    /// The network it was asked to join, until that has ended.
    asked: RefCell<Option<String>>,
}

/// What a name typed here asks for. One that is on the list is that network,
/// with the list's own security; `None` for the one in use.
fn ask_for(name: &str, password: &str, security: &str, snap: &Snapshot) -> Option<Ask> {
    let listed = snap.networks.iter().find(|n| n.ssid == name);
    if listed.is_some_and(|n| n.in_use) {
        return None;
    }
    let security = listed.map_or(security, |n| n.security.as_str());
    let password = if security.is_empty() { "" } else { password };
    let saved = snap.saved.iter().find(|s| s.ssid == name);
    if let (Some(_), Some(saved), "") = (listed, saved, password) {
        return Some(Ask::Saved(saved.id.clone()));
    }
    Some(Ask::Join {
        ssid: name.into(),
        password: password.into(),
        security: security.into(),
        hidden: listed.is_none(),
    })
}

/// Scroll the page around `form` as little as shows all of it, or its start
/// when it is taller than the page.
pub fn show_whole(form: &impl IsA<gtk4::Widget>) {
    let Some(page) = form
        .ancestor(gtk4::ScrolledWindow::static_type())
        .and_downcast::<gtk4::ScrolledWindow>()
    else {
        return;
    };
    let Some(at) = form.compute_bounds(&page) else {
        return;
    };
    let (top, bottom) = (f64::from(at.y()), f64::from(at.y() + at.height()));
    let view = page.vadjustment();
    let down = (bottom - view.page_size()).max(0.0).min(top);
    view.set_value(view.value() + down);
}

impl HiddenForm {
    /// `snap` is asked for what is on the list when Join is pressed.
    pub fn new(ask: Rc<dyn Fn(Ask)>, snap: Rc<dyn Fn() -> Snapshot>) -> Rc<HiddenForm> {
        let opener = ui::button_with(
            ui::Face::Label("Join a hidden network…"),
            ui::Kind::Flat,
            ui::Size::Small,
        );
        let root = ui::vbox(0);
        let form = ui::revealer(
            RevealerTransitionType::SlideDown,
            posture_tokens::motion::EXPAND,
        );
        let card = ui::group(0);
        let fields = ui::vbox(4);
        ui::pad(&fields, 4);
        card.append(&fields);

        let name = Entry::builder()
            .placeholder_text("Exactly as it is written")
            .build();
        fields.append(&ui::field("Name", &name).root);
        let security = ui::dropdown(&SECURITY.map(|(words, _)| words));
        fields.append(&ui::field("Security", &security).root);
        let password = password_entry();
        let password_field = ui::field("Password", &password).root;
        fields.append(&password_field);

        let note = ui::text("", ui::Text::Label, ui::Tone::Danger);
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
        fields.append(&end);
        form.set_child(Some(&card));
        // Its end, with Join, may be below what the page shows.
        form.connect_child_revealed_notify(|form| {
            if form.is_child_revealed() {
                // The page has the form's last size after the next layout.
                let frames = Cell::new(0);
                form.add_tick_callback(move |form, _| {
                    frames.set(frames.get() + 1);
                    if frames.get() < 3 {
                        return gtk4::glib::ControlFlow::Continue;
                    }
                    show_whole(form);
                    gtk4::glib::ControlFlow::Break
                });
            }
        });
        root.append(&form);

        let this = Rc::new(HiddenForm {
            root,
            opener,
            form,
            name,
            security,
            password,
            note,
            spinner,
            join,
            asked: RefCell::default(),
        });

        // Weak: every one of these is held by a widget of the form.
        let with = |f: fn(&HiddenForm)| {
            let weak = Rc::downgrade(&this);
            move || {
                if let Some(form) = weak.upgrade() {
                    f(&form);
                }
            }
        };
        let open = with(HiddenForm::open);
        this.opener.connect_clicked(move |_| open());
        let check = with(HiddenForm::check);
        this.name.connect_changed(move |_| check());
        let check = with(HiddenForm::check);
        this.password.connect_changed(move |_| check());
        {
            let check = with(HiddenForm::check);
            let field = password_field.downgrade();
            this.security.connect_selected_notify(move |d| {
                if let Some(field) = field.upgrade() {
                    field.set_visible(!SECURITY[d.selected() as usize].1.is_empty());
                }
                check();
            });
        }
        let go: Rc<dyn Fn()> = {
            let (weak, ask) = (Rc::downgrade(&this), ask.clone());
            Rc::new(move || {
                let Some(form) = weak.upgrade() else { return };
                if !form.join.is_sensitive() {
                    // Enter in the name, with the password still to come.
                    if !form.is_open() && form.password.text().is_empty() {
                        form.password.grab_focus();
                    }
                    return;
                }
                let name = form.name.text();
                match ask_for(&name, &form.password.text(), form.security(), &snap()) {
                    Some(a) => {
                        *form.asked.borrow_mut() = Some(name.into());
                        ask(a);
                    }
                    None => form.close(),
                }
            })
        };
        let g = go.clone();
        this.join.connect_clicked(move |_| g());
        let g = go.clone();
        this.name.connect_activate(move |_| g());
        this.password.connect_activate(move |_| go());

        let leave: Rc<dyn Fn()> = {
            let weak = Rc::downgrade(&this);
            Rc::new(move || {
                if let Some(form) = weak.upgrade() {
                    if form.asked.borrow().is_some() {
                        ask(Ask::Stop);
                    }
                    form.close();
                }
            })
        };
        let l = leave.clone();
        cancel.connect_clicked(move |_| l());
        // Before the panel, for which Escape is the way out of the page.
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key != gtk4::gdk::Key::Escape {
                return gtk4::glib::Propagation::Proceed;
            }
            leave();
            gtk4::glib::Propagation::Stop
        });
        fields.add_controller(keys);
        // Nobody finds a password here that somebody left.
        let weak = Rc::downgrade(&this);
        this.root.connect_unmap(move |_| {
            if let Some(form) = weak.upgrade()
                && form.asked.borrow().is_none()
            {
                form.shut();
            }
        });
        this.check();
        this
    }

    fn security(&self) -> &'static str {
        SECURITY[self.security.selected() as usize].1
    }

    fn is_open(&self) -> bool {
        self.security().is_empty()
    }

    fn check(&self) {
        let name = self.name.text();
        let ready = !name.is_empty()
            && name.len() <= LONGEST_NAME
            && (self.is_open() || !self.password.text().is_empty())
            && self.asked.borrow().is_none();
        self.join.set_sensitive(ready);
        if name.len() > LONGEST_NAME {
            self.say(
                "A network's name is at most 32 characters",
                ui::Tone::Danger,
            );
        } else if self.asked.borrow().is_none() {
            self.say("", ui::Tone::Danger);
        }
    }

    fn say(&self, words: &str, tone: ui::Tone) {
        self.note.set_label(words);
        ui::set_tone(&self.note, tone);
    }

    fn open(&self) {
        self.opener.set_visible(false);
        self.form.set_reveal_child(true);
        self.name.grab_focus();
    }

    /// Close it and forget what was typed.
    fn shut(&self) {
        *self.asked.borrow_mut() = None;
        self.form.set_reveal_child(false);
        self.opener.set_visible(true);
        self.name.set_text("");
        self.password.set_text("");
        self.security.set_selected(0);
        self.busy(false);
        self.check();
    }

    fn close(&self) {
        let had_focus = self.form.focus_child().is_some();
        self.shut();
        if had_focus {
            self.opener.grab_focus();
        }
    }

    fn busy(&self, busy: bool) {
        self.spinner.set_visible(busy);
        self.spinner.set_spinning(busy);
        for field in [
            self.name.upcast_ref::<gtk4::Widget>(),
            self.security.upcast_ref(),
            self.password.upcast_ref(),
        ] {
            field.set_sensitive(!busy);
        }
    }

    /// Draw the join it asked for: how far it is, or why it failed. One that
    /// is up closes the form.
    pub fn update(&self, snap: &Snapshot, joining: Option<&str>, failure: Option<&Failure>) {
        let Some(asked) = self.asked.borrow().clone() else {
            return;
        };
        if let Some(f) = failure.filter(|f| f.ssid == asked) {
            *self.asked.borrow_mut() = None;
            self.busy(false);
            self.check();
            self.say(&f.text, ui::Tone::Danger);
            if f.needs_password && !self.is_open() {
                self.password.grab_focus();
            } else {
                self.name.grab_focus();
            }
        } else if joining == Some(asked.as_str()) {
            self.busy(true);
            self.join.set_sensitive(false);
            let stage = snap.activating.as_ref().filter(|a| a.ssid == asked);
            self.say(stage.map_or("Connecting…", |a| a.stage), ui::Tone::Accent);
        } else {
            self.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use posture_devices::network::fixture;
    use posture_ui::gtk_test;

    type Asks = Rc<RefCell<Vec<Ask>>>;

    fn form() -> (Rc<HiddenForm>, Asks) {
        let asks: Asks = Rc::default();
        let a = asks.clone();
        let form = HiddenForm::new(
            Rc::new(move |ask| a.borrow_mut().push(ask)),
            Rc::new(|| fixture::snapshot("")),
        );
        (form, asks)
    }

    fn failed(text: &str) -> Failure {
        Failure {
            ssid: "Attic".into(),
            text: text.into(),
            needs_password: true,
        }
    }

    #[test]
    fn a_name_on_the_list_is_that_network() {
        let snap = fixture::snapshot("");
        let ask = |name, password| ask_for(name, password, "WPA2", &snap);
        let join = |ssid: &str, password: &str, security: &str, hidden| {
            Some(Ask::Join {
                ssid: ssid.into(),
                password: password.into(),
                security: security.into(),
                hidden,
            })
        };
        assert!(ask("Attic", "hunter22") == join("Attic", "hunter22", "WPA2", true));
        assert!(ask("Router-4F2C", "hunter22") == join("Router-4F2C", "hunter22", "WPA2", false));
        // The list knows that it is open.
        assert!(ask("Demo Café", "hunter22") == join("Demo Café", "", "", false));
        // Saved, and nothing new said about it.
        assert!(ask("Example", "") == Some(Ask::Saved("Example".into())));
        // Already there.
        assert!(ask("Example 5G", "hunter22").is_none());
    }

    #[test]
    fn join_waits_for_a_name_and_a_password() {
        gtk_test::run("the hidden network's form", || {
            let (form, asks) = form();
            form.opener.emit_clicked();
            assert!(form.form.reveals_child() && !form.opener.is_visible());
            assert!(!form.join.is_sensitive());
            form.name.set_text("Attic");
            assert!(!form.join.is_sensitive(), "no password yet");
            form.security.set_selected(1);
            assert!(form.join.is_sensitive(), "an open one has none");
            form.security.set_selected(0);
            form.password.set_text("hunter22");
            form.name.set_text(&"å".repeat(17));
            assert!(!form.join.is_sensitive(), "34 bytes");
            form.name.set_text("Attic");
            form.password.emit_activate();
            assert_eq!(asks.borrow().len(), 1);
        });
    }

    #[test]
    fn a_failed_join_keeps_what_was_typed_and_one_that_is_up_closes_it() {
        gtk_test::run("the hidden network's join", || {
            let (form, _asks) = form();
            let snap = Snapshot::default();
            form.opener.emit_clicked();
            form.name.set_text("Attic");
            form.password.set_text("hunter23");
            form.join.emit_clicked();
            form.update(&snap, Some("Attic"), None);
            assert_eq!(form.note.label(), "Connecting…");
            assert!(!form.join.is_sensitive() && !form.name.is_sensitive());
            form.update(&snap, None, Some(&failed("Wrong password")));
            assert_eq!(form.note.label(), "Wrong password");
            assert!(form.form.reveals_child() && form.join.is_sensitive());
            assert_eq!(form.name.text(), "Attic");
            assert_eq!(form.password.text(), "hunter23");

            form.join.emit_clicked();
            form.update(&snap, Some("Attic"), None);
            form.update(&snap, None, None);
            assert!(!form.form.reveals_child() && form.opener.is_visible());
            assert!(form.password.text().is_empty());
        });
    }

    #[test]
    fn every_field_has_a_name_and_the_form_is_freed() {
        gtk_test::run("the hidden network's names", || {
            let (form, _asks) = form();
            for field in [
                form.name.upcast_ref::<gtk4::Accessible>(),
                form.security.upcast_ref(),
                form.password.upcast_ref(),
            ] {
                assert!(gtk4::test_accessible_has_property(
                    field,
                    gtk4::AccessibleProperty::Label
                ));
            }
            let root = form.root.clone();
            drop(form);
            gtk_test::assert_freed("the hidden network's form", root);
        });
    }
}
