//! The saved networks, most recently used first: whether each joins by
//! itself, and Forget. A company network's sign-in can be changed, in a form
//! under the list.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Button, Label, ListBox, ListBoxRow, Switch};

use posture_devices::network::model::SavedNetwork;
use posture_devices::network::service::{Command, NetState, NetworkService, has_editor};
use posture_ui::ui;

use super::FIRST_ROWS;
use super::company::{CompanyForm, anyone_line};

pub struct Saved {
    pub root: gtk4::Box,
    list: ListBox,
    more: Button,
    all: Rc<Cell<bool>>,
    service: Rc<NetworkService>,
    form: Rc<CompanyForm>,
    rows: Rc<RefCell<Vec<SavedRow>>>,
}

struct SavedRow {
    list_row: ListBoxRow,
    network: SavedNetwork,
    subtitle: Label,
    auto: Switch,
    /// Set while the switch is moved to match the state.
    syncing: Rc<Cell<bool>>,
}

impl Saved {
    pub fn new(service: &Rc<NetworkService>) -> Saved {
        let root = ui::vbox(1);
        let list = ui::list("Saved networks");
        root.append(&list);
        let form = CompanyForm::new({
            let service = service.clone();
            Rc::new(move |ask| service.send(Command::Network(ask)))
        });
        form.show_title();
        root.append(&form.root);

        let rows: Rc<RefCell<Vec<SavedRow>>> = Rc::default();
        let all: Rc<Cell<bool>> = Rc::default();
        let more = ui::button_with(ui::Face::Label("Show all"), ui::Kind::Flat, ui::Size::Small);
        {
            let (rows, all) = (rows.clone(), all.clone());
            more.connect_clicked(move |b| {
                all.set(!all.get());
                show_first(&rows.borrow(), b, all.get());
            });
        }
        let editor = ui::button_with(
            ui::Face::Label("Connection editor…"),
            ui::Kind::Flat,
            ui::Size::Small,
        );
        editor.set_visible(has_editor());
        {
            let service = service.clone();
            editor.connect_clicked(move |_| service.send(Command::Editor(None)));
        }
        let below = ui::hbox(2);
        below.set_halign(gtk4::Align::Center);
        below.append(&more);
        below.append(&editor);
        root.append(&below);
        Saved {
            root,
            list,
            more,
            all,
            service: service.clone(),
            form,
            rows,
        }
    }

    /// The page is gone: nobody finds here what somebody typed.
    pub fn forget(&self) {
        self.form.forget();
    }

    pub fn update(&self, state: &NetState) {
        let saved = &state.snap.saved;
        self.root.set_visible(!saved.is_empty());
        self.form.update(
            &state.snap,
            state.joining.as_deref(),
            state.failure.as_ref(),
        );
        // The switch alone may differ: the row stays, and the focus on it.
        let same = {
            let rows = self.rows.borrow();
            rows.len() == saved.len()
                && rows.iter().zip(saved).all(|(row, now)| {
                    let was = SavedNetwork {
                        autoconnect: now.autoconnect,
                        last_used: now.last_used,
                        ..row.network.clone()
                    };
                    was == *now
                })
        };
        if !same {
            let at = self.focused();
            ui::clear_children(&self.list);
            let rows: Vec<SavedRow> = saved.iter().map(|s| self.row(s)).collect();
            for row in &rows {
                self.list.append(&row.list_row);
            }
            // The one forgotten had the keyboard: the next one has it now.
            if let Some(row) = at.and_then(|at| rows.get(at).or(rows.last())) {
                row.auto.grab_focus();
            }
            *self.rows.borrow_mut() = rows;
            show_first(&self.rows.borrow(), &self.more, self.all.get());
        }
        for (row, now) in self.rows.borrow().iter().zip(saved) {
            row.syncing.set(true);
            row.auto.set_active(now.autoconnect);
            row.auto.set_state(now.autoconnect);
            row.syncing.set(false);
            row.subtitle.set_label(&words(now));
        }
    }

    /// The row with the keyboard's focus.
    fn focused(&self) -> Option<usize> {
        let focus = self.list.root()?.focus()?;
        let rows = self.rows.borrow();
        rows.iter().position(|r| focus.is_ancestor(&r.list_row))
    }

    fn row(&self, s: &SavedNetwork) -> SavedRow {
        let r = ui::row("", &s.id, &words(s));
        let auto = ui::switch();
        auto.set_tooltip_text(Some("Join by itself when in range"));
        ui::a11y::name(&auto, &format!("Join {} by itself when in range", s.id));
        let syncing: Rc<Cell<bool>> = Rc::default();
        {
            let (path, service, syncing) = (s.path.clone(), self.service.clone(), syncing.clone());
            auto.connect_state_set(move |_, on| {
                if !syncing.get() {
                    service.send(Command::Autoconnect {
                        connection: path.clone(),
                        on,
                    });
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        let forget = ui::button_with(ui::Face::Label("Forget"), ui::Kind::Flat, ui::Size::Small);
        ui::a11y::describe(&forget, &r.title);
        {
            let (path, service) = (s.path.clone(), self.service.clone());
            ui::arm(&forget, "Forget it?", move |_| {
                service.send(Command::Forget(path.clone()));
            });
        }
        if s.company.is_some() {
            let change =
                ui::button_with(ui::Face::Label("Change"), ui::Kind::Flat, ui::Size::Small);
            change.set_tooltip_text(Some("Change how you sign in"));
            let (s, form) = (s.clone(), Rc::downgrade(&self.form));
            change.connect_clicked(move |b| {
                if let Some(form) = form.upgrade() {
                    form.open(&s.ssid, s.company.as_ref(), b);
                }
            });
            r.end.append(&change);
        }
        r.end.append(&forget);
        r.end.append(&auto);
        if s.unchecked {
            anyone_line(&r);
        }
        SavedRow {
            list_row: ListBoxRow::builder().child(&r.root).build(),
            network: s.clone(),
            subtitle: r.subtitle,
            auto,
            syncing,
        }
    }
}

fn show_first(rows: &[SavedRow], more: &Button, all: bool) {
    for (at, row) in rows.iter().enumerate() {
        row.list_row.set_visible(all || at < FIRST_ROWS);
    }
    more.set_visible(rows.len() > FIRST_ROWS);
    more.set_label(&super::more_words(all, rows.len()));
}

/// The line under a saved network's name.
fn words(s: &SavedNetwork) -> String {
    let joins = if s.autoconnect {
        "Joins by itself"
    } else {
        "Joins when asked"
    };
    if s.ssid == s.id {
        joins.to_string()
    } else {
        format!("{} · {joins}", s.ssid)
    }
}
