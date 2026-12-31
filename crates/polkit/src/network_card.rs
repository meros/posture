//! The card that asks for the password of a network or a VPN, in the look of
//! the elevation card (`dialog.rs`): the same surface, icon, title, field,
//! caption and buttons. It has a field for each thing that is asked for.
//!
//! Its fields are decided before it is presented, and are new each time: what
//! was typed goes with them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use gtk4::prelude::*;

use posture_devices::network::ICON_NETWORK;
use posture_devices::network::agent::{Answer, Field, Request};
use posture_ui::auth_field::{AuthField, Caption, Tone, caps_lock_on, on_caps_lock_change_forever};
use posture_ui::shell::{Namespace, Surface};
use posture_ui::ui;

use super::dialog::{BACKDROP_GRACE as SEEN_AFTER, CancelBy, on_dismiss, seen};

pub struct Callbacks {
    pub on_answer: Rc<dyn Fn(Answer)>,
    pub on_cancel: Rc<dyn Fn(CancelBy)>,
}

struct Input {
    entry: gtk4::Editable,
    field: AuthField,
    about: Field,
}

impl Input {
    fn short(&self) -> bool {
        self.entry.text().chars().count() < self.about.least
    }
}

/// A card that comes by itself takes the keyboard from a window somebody may be
/// typing in. What they type goes nowhere until they stop for a moment: it is
/// no password, and NetworkManager would save it over the one it has.
struct Pause {
    since: Cell<Instant>,
    over: Cell<bool>,
}

impl Pause {
    fn begin(&self, now: Instant, expected: bool) {
        self.since.set(now);
        self.over.set(expected);
    }

    /// Whether a key pressed now is for the card.
    fn takes(&self, now: Instant) -> bool {
        if !self.over.get() {
            let paused = now.duration_since(self.since.get()) >= SEEN_AFTER;
            self.over.set(paused);
            self.since.set(now);
        }
        self.over.get()
    }
}

pub struct NetworkCard {
    title: gtk4::Label,
    message: gtk4::Label,
    /// Holds the fields of the question on the card.
    fields: gtk4::Box,
    inputs: RefCell<Vec<Input>>,
    caption: Caption,
    remember_row: gtk4::Box,
    remember: gtk4::Switch,
    card: gtk4::Box,
    surface: Surface,
    caps: Cell<bool>,
    callbacks: RefCell<Option<Callbacks>>,
    seen: Box<dyn Fn() -> bool>,
    /// The surface may still be up from the question before.
    asked_at: Cell<Instant>,
    pause: Pause,
    remember_hint: gtk4::Label,
}

impl NetworkCard {
    pub fn new(app: &gtk4::Application) -> Rc<Self> {
        let surface = Surface::builder(app, Namespace::Polkit)
            .fill()
            .keyboard(gtk4_layer_shell::KeyboardMode::Exclusive)
            .card(ui::Card::Floating)
            .build();
        surface.window().set_visible(false);
        surface.root().set_hexpand(true);
        surface.root().set_vexpand(true);

        let card = surface.card().clone();
        card.set_halign(gtk4::Align::Center);
        card.set_valign(gtk4::Align::Center);
        card.set_hexpand(true);
        card.set_vexpand(true);
        card.set_width_request(400);
        card.add_css_class("polkit-container");

        let icon = gtk4::Label::new(Some(ICON_NETWORK));
        ui::glyph::adopt(&icon, ui::Text::Display, ui::Tone::Faint);
        icon.set_halign(gtk4::Align::Center);
        icon.add_css_class("polkit-icon-box");
        ui::a11y::unspoken(&icon);

        let centred = |style, class: &str| {
            let label = ui::text("", style, ui::Tone::Fg);
            label.set_halign(gtk4::Align::Center);
            label.set_xalign(0.5);
            label.set_justify(gtk4::Justification::Center);
            label.set_wrap(true);
            label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            label.add_css_class(class);
            label
        };
        let title = centred(ui::Text::Title, "polkit-title");
        title.set_max_width_chars(28);
        title.set_lines(3);
        title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let message = centred(ui::Text::Body, "polkit-message");
        message.set_max_width_chars(48);

        let fields = ui::vbox(3);
        let caption = Caption::new(46);

        let (remember, remember_switch) = ui::switch_row(
            "Remember",
            "NetworkManager saves it once it works, and does not ask again",
        );
        remember.root.add_css_class("polkit-identity-row");
        let remember_hint = remember.subtitle.clone();

        let actions = ui::hbox(3);
        actions.set_halign(gtk4::Align::End);
        actions.add_css_class("polkit-actions");
        let button = |words, kind| ui::button_with(ui::Face::Label(words), kind, ui::Size::Large);
        let cancel = button("Cancel", ui::Kind::Secondary);
        let connect = button("Connect", ui::Kind::Primary);
        actions.append(&cancel);
        actions.append(&connect);

        let content = ui::vbox(0);
        content.append(&icon);
        content.append(&title);
        content.append(&message);
        content.append(&fields);
        content.append(caption.widget());
        content.append(&remember.root);
        content.append(&actions);
        card.append(&content);
        surface.set_content(&content);

        let this = Rc::new(NetworkCard {
            seen: Box::new(seen(&surface)),
            title,
            message,
            fields,
            inputs: RefCell::default(),
            caption,
            remember_row: remember.root,
            remember: remember_switch,
            card,
            surface,
            caps: Cell::new(false),
            callbacks: RefCell::new(None),
            asked_at: Cell::new(Instant::now()),
            pause: Pause {
                since: Cell::new(Instant::now()),
                over: Cell::new(true),
            },
            remember_hint,
        });
        {
            let card = Rc::downgrade(&this);
            let key = gtk4::EventControllerKey::new();
            key.set_propagation_phase(gtk4::PropagationPhase::Capture);
            key.connect_key_pressed(move |_, _, _, _| match card.upgrade() {
                Some(card) if !card.pause.takes(Instant::now()) => glib::Propagation::Stop,
                _ => glib::Propagation::Proceed,
            });
            this.surface.window().add_controller(key);
        }
        {
            let card = this.clone();
            connect.connect_clicked(move |_| card.submit());
        }
        {
            let card = this.clone();
            cancel.connect_clicked(move |_| card.cancel(CancelBy::Button));
        }
        {
            let card = this.clone();
            on_dismiss(&this.surface, move |by| {
                // Meant for the window below, too.
                if by != CancelBy::Escape || card.pause.takes(Instant::now()) {
                    card.cancel(by);
                }
            });
        }
        {
            let card = this.clone();
            on_caps_lock_change_forever(move |on| {
                card.show_caps(on);
                if on {
                    card.caption.caps_edge();
                }
            });
        }
        this
    }

    fn show_caps(&self, on: bool) {
        self.caps.set(on);
        for input in self.inputs.borrow().iter() {
            input.field.set_caps(on && input.about.secret);
        }
    }

    pub fn present(self: &Rc<Self>, request: &Request, callbacks: Callbacks) {
        self.fill(request, callbacks);
        self.focus_first();
        let now = Instant::now();
        self.asked_at.set(now);
        self.pause.begin(now, request.expected);
        self.surface.show();
    }

    fn fill(self: &Rc<Self>, request: &Request, callbacks: Callbacks) {
        self.clear();
        self.title.set_label(&request.title);
        self.message.set_label(&request.message);
        self.surface.window().set_title(Some(&request.title));

        let several = request.fields.len() > 1;
        for about in &request.fields {
            let input = self.input(about);
            // One field says what it is by itself.
            if several {
                let label = ui::text(&about.label, ui::Text::Caption, ui::Tone::Muted);
                label.set_xalign(0.0);
                self.fields.append(&label);
            }
            self.fields.append(input.field.widget());
            self.inputs.borrow_mut().push(input);
        }
        if let Some(first) = self.inputs.borrow().first() {
            // Read with the field that has the focus when the card comes.
            let words = format!("{}. {}", request.title, request.message);
            ui::a11y::describe_in_words(&first.entry, &words);
        }
        self.caption.set_resting(if several {
            "Enter them to connect"
        } else {
            "Enter it to connect"
        });
        self.show_caps(caps_lock_on());
        ui::clear_shake(&self.card);
        self.remember_row.set_visible(request.can_remember);
        self.remember.set_active(false);
        self.remember_hint.set_label(if request.everyone {
            "NetworkManager saves it once it works, for everybody on this computer"
        } else {
            "NetworkManager saves it once it works, and does not ask again"
        });
        *self.callbacks.borrow_mut() = Some(callbacks);

        if request.again {
            self.reject("That was not right");
        }
    }

    fn input(self: &Rc<Self>, about: &Field) -> Input {
        let (widget, entry): (gtk4::Widget, gtk4::Editable) = if about.secret {
            let e = gtk4::PasswordEntry::builder()
                .show_peek_icon(false)
                .placeholder_text(&about.label)
                .hexpand(true)
                .build();
            let card = Rc::downgrade(self);
            e.connect_activate(move |_| {
                if let Some(card) = card.upgrade() {
                    card.enter();
                }
            });
            (e.clone().upcast(), e.upcast())
        } else {
            let e = gtk4::Entry::builder()
                .placeholder_text(&about.label)
                .hexpand(true)
                .build();
            let card = Rc::downgrade(self);
            e.connect_activate(move |_| {
                if let Some(card) = card.upgrade() {
                    card.enter();
                }
            });
            (e.clone().upcast(), e.upcast())
        };
        ui::a11y::name(&widget, &about.label);
        let caption = self.caption.clone();
        entry.connect_changed(move |_| caption.clear_status());
        Input {
            field: AuthField::new(&widget),
            entry,
            about: about.clone(),
        }
    }

    /// The first field that has nothing in it yet, or the first.
    fn focus_first(&self) {
        let inputs = self.inputs.borrow();
        let first = inputs.iter().find(|i| i.short()).or(inputs.first());
        if let Some(input) = first {
            input.entry.grab_focus();
        }
    }

    /// Enter goes to the next field that is empty, and answers in the last.
    fn enter(&self) {
        let next = {
            let inputs = self.inputs.borrow();
            let here = inputs.iter().position(|i| {
                let focus = i.entry.delegate();
                focus.is_some_and(|text| text.has_focus()) || i.entry.has_focus()
            });
            here.filter(|&at| !inputs[at].short())
                .and_then(|at| inputs.iter().skip(at + 1).find(|i| i.short()))
                .map(|i| i.entry.clone())
        };
        match next {
            Some(entry) => {
                entry.grab_focus();
            }
            None => self.submit(),
        }
    }

    fn submit(&self) {
        // The card may come by itself, over a window somebody types in. What
        // was under way then is no answer.
        if !(self.seen)() || self.asked_at.get().elapsed() < SEEN_AFTER {
            log::info!("network passwords: ignoring an answer on a card just shown");
            return;
        }
        self.answer();
    }

    fn answer(&self) {
        let short = {
            let inputs = self.inputs.borrow();
            let short = inputs.iter().find(|i| i.short());
            short.map(|i| (i.entry.clone(), i.about.clone()))
        };
        if let Some((entry, about)) = short {
            let empty = entry.text().is_empty();
            self.reject(&match (empty, about.label.as_str()) {
                (true, "PIN") => "Enter the PIN".to_string(),
                (true, label) => format!("Enter the {}", label.to_lowercase()),
                (false, label) => format!(
                    "The {} has at least {} characters",
                    label.to_lowercase(),
                    about.least
                ),
            });
            entry.grab_focus();
            return;
        }
        let answer = Answer {
            values: self
                .inputs
                .borrow()
                .iter()
                .map(|i| i.entry.text().to_string())
                .collect(),
            remember: self.remember.is_active(),
        };
        // Taken out first: what it calls hides this card.
        let callbacks = self.callbacks.borrow_mut().take();
        if let Some(callbacks) = callbacks {
            (callbacks.on_answer)(answer);
        }
    }

    fn cancel(&self, by: CancelBy) {
        let callbacks = self.callbacks.borrow_mut().take();
        if let Some(callbacks) = callbacks {
            (callbacks.on_cancel)(by);
        }
    }

    fn reject(&self, words: &str) {
        self.caption.status(words, Tone::Error, self.caps.get());
        for input in self.inputs.borrow().iter() {
            if input.about.secret {
                input.field.flash_reject();
            }
        }
        ui::shake(&self.card);
    }

    /// Everything typed goes with its field.
    fn clear(&self) {
        // When the widget with the focus goes, GTK gives the focus to the next
        // one, a frame later: to Cancel, after the new field has taken it.
        gtk4::prelude::GtkWindowExt::set_focus(self.surface.window(), None::<&gtk4::Widget>);
        self.inputs.borrow_mut().clear();
        while let Some(child) = self.fields.first_child() {
            self.fields.remove(&child);
        }
        self.caption.clear_status();
        self.callbacks.borrow_mut().take();
    }

    pub fn hide(&self) {
        for input in self.inputs.borrow().iter() {
            if input.about.secret {
                input.entry.set_text("");
            }
        }
        self.callbacks.borrow_mut().take();
        self.surface.hide();
    }
}

#[cfg(test)]
mod tests;
