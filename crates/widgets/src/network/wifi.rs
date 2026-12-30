//! One network's row, kept for as long as the network is in the list.
//!
//! The list used to be torn down and rebuilt on every refresh: a scan
//! result, a join, the section coming back on screen. A half-typed password
//! vanished with its row, rows jumped under the pointer as signals moved,
//! and the list went empty for the length of a scan. Now each network has
//! one row, keyed by SSID, updated in place (`update`); the section only
//! adds, removes and — rarely — reorders them (`model::settle`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{ListBoxRow, PasswordEntry, Revealer, RevealerTransitionType, Spinner};

use posture_base_core::asking::Asking;
use posture_devices::network::company::{Company, is_beyond, is_company};
use posture_devices::network::{WifiNetwork, signal_icon};
use posture_devices::network::{
    model,
    model::{Failure, SavedNetwork, Snapshot},
};
use posture_ui::ui;

use super::company::{BEYOND, CompanyForm, IN_IWD, anyone_line};
use super::{set_signal_glyph, signal_tone};

/// What a row, or the hidden network's form, asks the section to do.
/// Without `Debug`: it holds a password.
#[derive(PartialEq)]
pub enum Ask {
    /// Bring up the saved connection with this id.
    Saved(String),
    /// Join a network.
    Join {
        ssid: String,
        /// Empty for an open one.
        password: String,
        /// The access point's label.
        security: String,
        /// It does not broadcast its name.
        hidden: bool,
    },
    /// Sign in to a company network.
    Company(Box<Company>),
    /// Give up the join in progress.
    Stop,
}

/// A field for a network's password.
pub fn password_entry() -> PasswordEntry {
    let entry = PasswordEntry::builder()
        .hexpand(true)
        .placeholder_text("Password")
        .show_peek_icon(true)
        .build();
    ui::entry::adopt(&entry, ui::FieldSize::Normal);
    ui::a11y::name(&entry, "Password");
    let asking: Rc<RefCell<Option<Asking>>> = Rc::default();
    entry.connect_map({
        let asking = asking.clone();
        move |_| *asking.borrow_mut() = Some(Asking::new())
    });
    entry.connect_unmap(move |_| *asking.borrow_mut() = None);
    entry
}

/// `f` on Escape anywhere in `form`, before the page around it, for which
/// Escape is the way out. A letter typed beside the fields (on a choice, a
/// button) ends here too: the page would search for it, and the form with all
/// that was typed would be gone.
pub fn on_escape(form: &impl IsA<gtk4::Widget>, f: Rc<dyn Fn()>) {
    let fields = form.downgrade();
    ui::escape::on(form, move || {
        let open = fields.upgrade().is_some_and(|w| ui::escape::is_open(&w));
        if open {
            f();
        }
        open
    });
    let keys = gtk4::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, mods| {
        use gtk4::gdk::ModifierType as M;
        let shortcut = mods.intersects(M::CONTROL_MASK | M::ALT_MASK | M::SUPER_MASK);
        let letter = key.to_unicode().is_some_and(|c| !c.is_control());
        if shortcut || !letter {
            return gtk4::glib::Propagation::Proceed;
        }
        gtk4::glib::Propagation::Stop
    });
    form.add_controller(keys);
}

/// A row's sign-in form, or nothing before it was needed (`true`: it is).
type SignIn = Rc<dyn Fn(bool) -> Option<Rc<CompanyForm>>>;

pub struct WifiRow {
    pub list_row: ListBoxRow,
    row: ui::Row,
    spinner: Spinner,
    pw: Revealer,
    pw_entry: PasswordEntry,
    pw_note: gtk4::Label,
    /// Anybody can pass for this network.
    anyone: gtk4::Label,
    /// A company network's sign-in, made when it is first asked for.
    company: SignIn,
    /// The network as last drawn, for the click.
    net: Rc<RefCell<WifiNetwork>>,
    /// The saved networks as `(id, ssid)`, for the click: a saved network
    /// joins by its stored connection, whose name need not be its SSID.
    saved: Rc<RefCell<Vec<SavedNetwork>>>,
    /// A press on the row asked for the saved sign-in: if that fails, the
    /// form opens.
    tried: Rc<Cell<bool>>,
    iwd: Rc<Cell<bool>>,
    /// What a click on the row does; the Helm's Enter does the same when
    /// the row is a page's default and joins (`joins`).
    activate: Rc<dyn Fn()>,
}

impl WifiRow {
    /// What a click does (join a saved or open network, or open the
    /// password field of a secured stranger), to call after any borrow of
    /// the row has ended: the join redraws this very row.
    pub fn activator(&self) -> Rc<dyn Fn()> {
        self.activate.clone()
    }

    /// Whether this row's verb is Join: a network not in use that joins at
    /// once (saved, or open). A secured stranger's verb opens a field, and
    /// the network in use has nothing to do (only Join acts on
    /// Enter).
    pub fn joins(&self) -> bool {
        let n = self.net.borrow();
        let saved = self.saved.borrow().iter().any(|s| s.ssid == n.ssid);
        !n.in_use && (saved || n.security.is_empty())
    }

    pub fn new(net: &WifiNetwork, snap: &Snapshot, ask: Rc<dyn Fn(Ask)>) -> WifiRow {
        let body = ui::vbox(1);
        let row = ui::row("", &net.ssid, "");
        row.icon.set_visible(true);
        let spinner = Spinner::new();
        spinner.set_visible(false);
        row.end.append(&spinner);
        body.append(&row.root);
        let anyone = anyone_line(&row);

        let pw = ui::revealer(
            RevealerTransitionType::SlideDown,
            posture_tokens::motion::EXPAND,
        );
        let pw_box = ui::vbox(1);
        pw_box.add_css_class("network-hero-line");
        let pw_line = ui::hbox(2);
        let pw_entry = password_entry();
        let join = ui::button_with(ui::Face::Label("Join"), ui::Kind::Primary, ui::Size::Small);
        pw_line.append(&pw_entry);
        pw_line.append(&join);
        let pw_note = ui::text("", ui::Text::Caption, ui::Tone::Danger);
        pw_note.set_xalign(0.0);
        pw_note.set_visible(false);
        pw_box.append(&pw_line);
        pw_box.append(&pw_note);
        {
            let (fold, entry) = (pw.downgrade(), pw_entry.downgrade());
            ui::escape::on(&pw_box, move || {
                let (Some(fold), Some(entry)) = (fold.upgrade(), entry.upgrade()) else {
                    return false;
                };
                let open = fold.reveals_child();
                if open {
                    let row = fold.ancestor(ListBoxRow::static_type());
                    fold.set_reveal_child(false);
                    entry.set_text("");
                    row.map(|r| r.grab_focus());
                }
                open
            });
        }
        pw.set_child(Some(&pw_box));
        body.append(&pw);

        let company: SignIn = Rc::new({
            let (form, ask) = (std::cell::OnceCell::new(), ask.clone());
            let body = body.downgrade();
            move |make| {
                if make && form.get().is_none() {
                    let new = CompanyForm::new(ask.clone());
                    if let Some(body) = body.upgrade() {
                        body.append(&new.root);
                    }
                    let _ = form.set(new);
                }
                form.get().cloned()
            }
        });

        let list_row = ListBoxRow::builder().child(&body).build();
        let mut this = WifiRow {
            list_row,
            row,
            spinner,
            pw,
            pw_entry,
            pw_note,
            anyone,
            company,
            net: Rc::new(RefCell::new(net.clone())),
            saved: Rc::default(),
            tried: Rc::default(),
            iwd: Rc::default(),
            activate: Rc::new(|| {}),
        };

        // Join from the field: the button and Enter. The entry is passed in,
        // not held: Enter's handler holding its own entry was a cycle that
        // kept every row out of range alive.
        {
            let (net, ask) = (this.net.clone(), ask.clone());
            let go: Rc<dyn Fn(&PasswordEntry)> = Rc::new(move |entry| {
                let n = net.borrow().clone();
                let password = entry.text().to_string();
                if !password.is_empty() {
                    ask(Ask::Join {
                        ssid: n.ssid,
                        password,
                        security: n.security,
                        hidden: false,
                    });
                }
            });
            let (g, entry) = (go.clone(), this.pw_entry.downgrade());
            join.connect_clicked(move |_| {
                if let Some(entry) = entry.upgrade() {
                    g(&entry);
                }
            });
            this.pw_entry.connect_activate(move |e| go(e));
        }

        // A click on the row: a saved or open network joins at once, a
        // secured stranger opens its password field.
        {
            let (net, pw, entry) = (this.net.clone(), this.pw.clone(), this.pw_entry.clone());
            let saved_c = this.saved.clone();
            let (company, tried) = (this.company.clone(), this.tried.clone());
            let (iwd, list_row) = (this.iwd.clone(), this.list_row.downgrade());
            let activate: Rc<dyn Fn()> = Rc::new(move || {
                // Copies, not borrows: the ask redraws this very row.
                let n = net.borrow().clone();
                if n.in_use {
                    return;
                }
                let saved_id = model::saved_for(&saved_c.borrow(), &n).map(|s| s.id.clone());
                if is_company(&n.security)
                    && let Some(form) = company(false).filter(|f| f.is_open())
                {
                    form.close();
                    return;
                }
                if let Some(id) = saved_id {
                    tried.set(true);
                    ask(Ask::Saved(id));
                } else if is_company(&n.security) {
                    if !iwd.get()
                        && !is_beyond(&n.security)
                        && let (Some(form), Some(row)) = (company(true), list_row.upgrade())
                    {
                        form.open(&n.ssid, None, &row);
                    }
                } else if n.security.is_empty() {
                    ask(Ask::Join {
                        ssid: n.ssid,
                        password: String::new(),
                        security: String::new(),
                        hidden: false,
                    });
                } else {
                    let open = !pw.reveals_child();
                    pw.set_reveal_child(open);
                    if open {
                        entry.grab_focus();
                    }
                }
            });
            let click = gtk4::GestureClick::new();
            {
                let activate = activate.clone();
                click.connect_released(move |_, _, _, _| activate());
            }
            this.row.root.add_controller(click);
            // Enter and Space with the row in focus. A click does not come
            // this way.
            let keyed = activate.clone();
            this.list_row.connect_activate(move |_| keyed());
            this.activate = activate;
        }

        this.update(net, snap, None, None);
        this
    }

    /// Draw `net` as the snapshot has it, with the join in progress (its
    /// stage) or the failure, if they are this network's.
    pub fn update(
        &self,
        net: &WifiNetwork,
        snap: &Snapshot,
        joining: Option<&str>,
        failure: Option<&Failure>,
    ) {
        *self.net.borrow_mut() = net.clone();
        self.saved.borrow_mut().clone_from(&snap.saved);
        self.iwd.set(snap.iwd);
        let saved = model::saved_for(&snap.saved, net);
        self.anyone
            .set_visible(model::is_unchecked(&snap.saved, &net.ssid));

        set_signal_glyph(
            &self.row.icon,
            signal_icon(net.signal),
            signal_tone(net.signal),
        );
        self.row
            .icon
            .set_tooltip_text(Some(&format!("Signal {}%", net.signal)));
        if self.row.title.label() != net.ssid {
            self.row.title.set_label(&net.ssid);
        }

        let mine = failure.filter(|f| f.ssid == net.ssid);
        // The device's own stage first; the join just asked for says
        // "Connecting…" until the device has one, unless it already failed.
        let stage = snap
            .activating
            .as_ref()
            .filter(|a| a.ssid == net.ssid)
            .map(|a| a.stage)
            .or_else(|| {
                (mine.is_none() && joining == Some(net.ssid.as_str())).then_some("Connecting…")
            });

        let (text, tone) = match (stage, mine) {
            (Some(s), _) => (s.to_string(), ui::Tone::Accent),
            (None, Some(f)) => (f.text.clone(), ui::Tone::Danger),
            (None, None) if snap.iwd && is_company(&net.security) && saved.is_none() => (
                format!("{} · {IN_IWD}", model::row_subtitle(net)),
                ui::Tone::Muted,
            ),
            (None, None) if is_beyond(&net.security) && saved.is_none() => (
                format!("{} · {BEYOND}", model::row_subtitle(net)),
                ui::Tone::Muted,
            ),
            (None, None) => (model::row_subtitle(net), ui::Tone::Muted),
        };
        self.row.subtitle.set_label(&text);
        self.row.subtitle.set_visible(true);
        ui::set_tone(&self.row.subtitle, tone);

        let busy = stage.is_some();
        self.spinner.set_visible(busy);
        if busy {
            self.spinner.start();
        } else {
            self.spinner.stop();
        }
        ui::set_busy(&self.row.root, busy);
        ui::set_selected(&self.row.root, net.in_use);

        let company = is_company(&net.security);
        if let Some(form) = (self.company)(false) {
            form.update(snap, joining, failure);
        }
        if stage.is_none()
            && self.tried.take()
            && let Some(f) = mine.filter(|f| f.needs_password)
            && company
            && !snap.iwd
            && let Some(form) = (self.company)(true)
        {
            let sign_in = saved.and_then(|s| s.company.as_ref());
            form.open(&net.ssid, sign_in, &self.list_row);
            form.say_why(&f.text);
        }

        // A failure a password fixes opens the field, with the reason
        // beside it, and keeps whatever was typed.
        match mine {
            Some(f) if f.needs_password && !company => {
                self.pw_note.set_label(&f.text);
                self.pw_note.set_visible(true);
                if !self.pw.reveals_child() {
                    self.pw.set_reveal_child(true);
                    self.pw_entry.grab_focus();
                }
            }
            _ => self.pw_note.set_visible(false),
        }
        if net.in_use || busy {
            self.pw.set_reveal_child(false);
        }
    }

    /// The page is gone: nobody finds here what somebody typed.
    pub fn forget(&self) {
        self.pw_entry.set_text("");
        self.pw.set_reveal_child(false);
        if let Some(form) = (self.company)(false) {
            form.forget();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A network that goes out of range loses its row (`draw_list`): the
    /// row, its password field included, must go with it.
    #[test]
    fn a_dropped_wifi_row_is_freed() {
        posture_ui::gtk_test::run("wifi row freed", || {
            let net = WifiNetwork {
                ssid: "Cafe".into(),
                signal: 70,
                security: "WPA2".into(),
                in_use: false,
                is_known: false,
                freq_mhz: Some(2412),
            };
            let row = WifiRow::new(&net, &Snapshot::default(), Rc::new(|_| {}));
            let list_row = row.list_row.clone();
            drop(row);
            posture_ui::gtk_test::assert_freed("wifi row", list_row);
        });
    }
}
