//! One device: what it is, what it is doing, and what can be done with it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;

use posture_devices::bluetooth::blocking::Device;
use posture_devices::bluetooth::{BluetoothService, Command, Op};
use posture_ui::ui;

use super::{Group, device_icon, subtitle};
use crate::Place;

/// What the second button on a row does.
#[derive(Clone)]
enum Secondary {
    Hidden,
    Send(&'static str, Command),
}

pub(super) struct DeviceRow {
    /// The row and, under it, its fold.
    pub(super) root: gtk4::Box,
    pub(super) row: ui::Row,
    pub(super) primary: gtk4::Button,
    secondary: gtk4::Button,
    /// Folds out what is done once, so a row shows one or two actions
    /// instead of four: the launcher's ⌄, the settings' "More".
    pub(super) more: gtk4::Button,
    pub(super) rename_item: gtk4::Button,
    /// "Connects by itself", in the settings.
    pub(super) trust: Option<gtk4::Button>,
    trusted: Rc<Cell<bool>>,
    pub(super) forget_item: gtk4::Button,
    action: Rc<RefCell<Option<Command>>>,
    second: Rc<RefCell<Secondary>>,
}

impl DeviceRow {
    pub(super) fn new(service: &Rc<BluetoothService>, d: &Device, place: Place) -> Self {
        let row = ui::row(device_icon(d.icon_hint.as_deref()), &d.name, "");
        let primary = ui::button_with(
            ui::Face::Label("Connect"),
            ui::Kind::Secondary,
            ui::Size::Small,
        );
        let secondary = ui::button_with(ui::Face::Label("Forget"), ui::Kind::Flat, ui::Size::Small);
        // Rename writes BlueZ's alias, which every Bluetooth UI on the
        // machine (and the audio page's name for it) then shows.
        let rename = {
            let (service, mac, title) = (service.clone(), d.mac.clone(), row.title.downgrade());
            crate::rename::button(
                &row.title,
                move || {
                    title
                        .upgrade()
                        .map(|t| t.label().to_string())
                        .unwrap_or_default()
                },
                "The device's own name",
                move |alias| {
                    service.send(Command::Rename {
                        mac: mac.clone(),
                        alias,
                    })
                },
            )
        };
        // The rename button only carries the inline editor; the menu's
        // Rename… presses it.
        rename.set_visible(false);
        row.end.append(&rename);
        row.end.append(&primary);
        row.end.append(&secondary);
        let action: Rc<RefCell<Option<Command>>> = Rc::default();
        let second = Rc::new(RefCell::new(Secondary::Hidden));

        // The fold: Rename and Forget under the row, inline on the page's
        // glass (the `⋯` popover was a separate surface).
        let fold_line = ui::hbox(2);
        fold_line.add_css_class("deck-fold");
        let rename_item =
            ui::button_with(ui::Face::Label("Rename"), ui::Kind::Flat, ui::Size::Small);
        // Forget asks on its own face (`ui::arm`, 3 s).
        let forget_item = ui::button_with(
            ui::Face::Label("Forget"),
            ui::Kind::Destructive,
            ui::Size::Small,
        );
        fold_line.append(&rename_item);
        let trusted = Rc::new(Cell::new(d.trusted));
        let trust = (place == Place::Settings).then(|| {
            let chip = ui::chip(ui::Face::Label("Connects by itself"));
            let (service, mac, trusted) = (service.clone(), d.mac.clone(), trusted.clone());
            chip.connect_clicked(move |_| {
                service.send(Command::Trust {
                    mac: mac.clone(),
                    on: !trusted.get(),
                });
            });
            fold_line.append(&chip);
            chip
        });
        fold_line.append(&forget_item);
        let fold = ui::revealer(
            gtk4::RevealerTransitionType::SlideDown,
            posture_tokens::motion::EXPAND,
        );
        fold.set_child(Some(&fold_line));
        let more = match place {
            Place::Launcher => ui::button_with(
                ui::Face::Icon {
                    child: gtk4::Image::from_icon_name("pan-down-symbolic").upcast_ref(),
                    tooltip: "Rename or forget",
                },
                ui::Kind::Flat,
                ui::Size::Small,
            ),
            Place::Settings => {
                ui::button_with(ui::Face::Label("More"), ui::Kind::Flat, ui::Size::Small)
            }
        };
        // Weak throughout: `set_open` lives in handlers on `more` and inside
        // `fold`, so strong handles here made the row hold itself, and every
        // row the list rebuilt stayed alive for the life of the process.
        let set_open = {
            let (fold, more) = (fold.downgrade(), more.downgrade());
            Rc::new(move |open: bool| {
                if let Some(fold) = fold.upgrade() {
                    fold.set_reveal_child(open);
                }
                if let Some(more) = more.upgrade() {
                    more.update_state(&[gtk4::accessible::State::Expanded(Some(open))]);
                    if open {
                        more.add_css_class("open");
                    } else {
                        more.remove_css_class("open");
                    }
                }
            })
        };
        {
            let (set_open, fold) = (set_open.clone(), fold.downgrade());
            more.connect_clicked(move |_| {
                if let Some(fold) = fold.upgrade() {
                    set_open(!fold.reveals_child());
                }
            });
        }
        {
            let (set_open, rename) = (set_open.clone(), rename.downgrade());
            rename_item.connect_clicked(move |_| {
                set_open(false);
                if let Some(rename) = rename.upgrade() {
                    rename.emit_clicked();
                }
            });
        }
        {
            let (set_open, service, mac) = (set_open.clone(), service.clone(), d.mac.clone());
            ui::arm(
                &forget_item,
                "Forget? It needs pairing again · Press again",
                move |_| {
                    set_open(false);
                    service.send(Command::Forget(mac.clone()));
                },
            );
        }
        // Esc in the fold folds it and puts focus back on its ⌄ (the Esc
        // ladder's second step); an armed Forget takes Esc first.
        {
            let (set_open, more) = (set_open.clone(), more.downgrade());
            let line = fold_line.downgrade();
            ui::escape::on(&fold_line, move || {
                let open = line.upgrade().is_some_and(|l| ui::escape::is_open(&l));
                if open {
                    set_open(false);
                    more.upgrade().map(|m| m.grab_focus());
                }
                open
            });
        }
        row.end.append(&more);
        let root = ui::vbox(0);
        root.append(&row.root);
        root.append(&fold);
        {
            let (service, action) = (service.clone(), action.clone());
            primary.connect_clicked(move |_| {
                if let Some(c) = action.borrow().clone() {
                    service.send(c);
                }
            });
        }
        {
            let (service, second) = (service.clone(), second.clone());
            secondary.connect_clicked(move |_| {
                let what = second.borrow().clone();
                match what {
                    Secondary::Hidden => {}
                    Secondary::Send(_, c) => service.send(c),
                }
            });
        }
        DeviceRow {
            root,
            row,
            primary,
            secondary,
            more,
            rename_item,
            trust,
            trusted,
            forget_item,
            action,
            second,
        }
    }

    pub(super) fn update(&self, d: &Device, group: Group, op: Option<&Op>) {
        self.row.title.set_label(&d.name);
        // The address stays findable behind an alias.
        self.row.title.set_tooltip_text(Some(&d.mac));
        // A nearby device is a passing object; a paired one keeps its alias.
        let (can_rename, can_forget) = (d.paired, group != Group::Nearby);
        self.rename_item.set_visible(can_rename);
        self.trusted.set(d.trusted);
        if let Some(trust) = &self.trust {
            trust.set_visible(d.paired);
            ui::set_selected(trust, d.trusted);
            trust.update_state(&[gtk4::accessible::State::Pressed(if d.trusted {
                gtk4::AccessibleTristate::True
            } else {
                gtk4::AccessibleTristate::False
            })]);
        }
        // A device you do not own has nothing to forget.
        self.forget_item.set_visible(can_forget);
        self.row.icon.set_label(device_icon(d.icon_hint.as_deref()));
        ui::set_selected(&self.row.root, group == Group::Connected);
        ui::set_busy(&self.row.root, op.is_some_and(Op::busy));
        let (text, tone) = subtitle(d, group, op);
        self.row.subtitle.set_label(&text);
        ui::set_text_style(&self.row.subtitle, ui::Text::Caption, tone);
        self.row.subtitle.set_visible(!text.is_empty());
        // A reason or a code is read whole; a status fits one line.
        let whole = matches!(op, Some(Op::Failed(_) | Op::Confirm(_) | Op::Show(_)));
        self.row.subtitle.set_wrap(whole);
        self.row.subtitle.set_ellipsize(if whole {
            gtk4::pango::EllipsizeMode::None
        } else {
            gtk4::pango::EllipsizeMode::End
        });

        let mac = d.mac.clone();
        let (primary, second) = {
            match op {
                Some(Op::Confirm(_)) => (
                    Some((
                        "Pair",
                        Command::Answer {
                            mac: mac.clone(),
                            accept: true,
                        },
                        ui::Kind::Primary,
                    )),
                    Secondary::Send("Cancel", Command::Answer { mac, accept: false }),
                ),
                Some(Op::Failed(_)) => {
                    let retry = match group {
                        Group::Connected => Command::Disconnect(mac.clone()),
                        Group::Mine => Command::Connect(mac.clone()),
                        Group::Nearby => Command::Pair(mac.clone()),
                    };
                    (
                        Some(("Try again", retry, ui::Kind::Secondary)),
                        Secondary::Send("Dismiss", Command::Dismiss(mac)),
                    )
                }
                Some(_) => (None, Secondary::Hidden),
                None => {
                    let (label, command) = match group {
                        Group::Connected => ("Disconnect", Command::Disconnect(mac)),
                        Group::Mine => ("Connect", Command::Connect(mac)),
                        Group::Nearby => ("Pair", Command::Pair(mac)),
                    };
                    // Forget lives in the row's menu.
                    (
                        Some((label, command, ui::Kind::Secondary)),
                        Secondary::Hidden,
                    )
                }
            }
        };

        match primary {
            Some((label, command, kind)) => {
                self.primary.set_visible(true);
                self.primary.set_label(label);
                // Every row has a "Connect": it says to whom.
                ui::a11y::name(&self.primary, &format!("{label}: {}", d.name));
                ui::set_button_kind(&self.primary, kind);
                *self.action.borrow_mut() = Some(command);
            }
            None => {
                self.primary.set_visible(false);
                *self.action.borrow_mut() = None;
            }
        }
        let label = match &second {
            Secondary::Hidden => None,
            Secondary::Send(label, _) => Some(*label),
        };
        self.secondary.set_visible(label.is_some());
        // The menu steps aside while the row asks a question of its own.
        let quiet = matches!(op, Some(Op::Confirm(_) | Op::Failed(_)));
        // Not `is_visible()`: that asks the closed popover too.
        self.more.set_visible(!quiet && (can_rename || can_forget));
        ui::a11y::name(&self.more, &format!("More for {}", d.name));
        if let Some(label) = label {
            self.secondary.set_label(label);
        }
        *self.second.borrow_mut() = second;
    }

    /// Where the keyboard goes when the button it was on has gone.
    pub(super) fn take_focus(&self) {
        for button in [&self.primary, &self.more] {
            if button.get_visible() && button.grab_focus() {
                return;
            }
        }
    }
}
