//! Settings' own surface: a glass card the height of the screen, the
//! sidebar and the chosen pane side by side (`SettingsSection`).
//!
//! It wears the Helm's layer namespace, and so the Helm's glass: the Glass
//! pane's sliders change the material of the card they sit on, which is
//! why settings once lived inside the Helm at all. The two are never shown
//! together; the app hides one to show the other.
//!
//! Esc closes the innermost thing that is open (`posture_ui::ui::escape`),
//! then clears a search, then closes settings. A click on the desktop around
//! the card closes it too.
//!
//! It steps aside for a file dialog or another program
//! (`posture_settings_kit::away`), and comes back where it was.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;

use super::{Open, Services, SettingsSection};
use posture_settings_kit::away::{self, Back, Go};
use posture_ui::shell::{Namespace, Surface};

/// The widest the card grows: the sidebar and a pane column of about 720
/// px, the width a settings row is read across in one glance (macOS clamps
/// its content near 600, GNOME at 600 to 800). Past it, a label and the
/// control at the row's far end drift apart, and the sidebar from the
/// setting it names.
const MAX_WIDTH: i32 = 980;
/// Between the card and the screen's edges (the bar's exclusive zone is
/// already outside the surface).
const MARGIN: i32 = 32;
/// How long settings that stepped aside are kept for what they wait for. A
/// program that is still open then no longer brings them back.
const AWAY: Duration = Duration::from_secs(10 * 60);

/// Settings that stepped aside.
struct Away {
    turn: u64,
    since: Instant,
    /// What has the focus when they come back.
    from: glib::WeakRef<gtk4::Widget>,
}

type Hook = Rc<dyn Fn()>;

pub struct SettingsWindow {
    surface: Surface,
    section: Rc<SettingsSection>,
    away: RefCell<Option<Away>>,
    turns: Cell<u64>,
    /// What waits for the card to be off the screen.
    go: RefCell<Option<Box<dyn FnOnce()>>>,
    on_hidden: RefCell<Option<Hook>>,
    on_back: RefCell<Option<Hook>>,
}

impl SettingsWindow {
    /// Settings on the page that was open last, whose panes read `services`.
    pub fn new(app: &gtk4::Application, services: &Services) -> Rc<SettingsWindow> {
        let surface = Surface::builder(app, Namespace::Panel)
            .fill()
            .keyboard(gtk4_layer_shell::KeyboardMode::Exclusive)
            .card(posture_ui::ui::Card::Floating)
            .slide(gtk4::Orientation::Vertical, posture_ui::anim::SLIDE_PX)
            .build();
        let section =
            SettingsSection::on(super::last::page().as_deref().unwrap_or_default(), services);

        // The card fills the height between the margins; its width follows
        // the output (`fit`).
        let card = surface.card().clone();
        card.add_css_class("settings-card");
        card.set_halign(gtk4::Align::Center);
        card.set_valign(gtk4::Align::Fill);
        card.set_vexpand(true);
        card.set_margin_top(MARGIN);
        card.set_margin_bottom(MARGIN);
        if let Some(slide) = surface.slide() {
            slide.set_vexpand(true);
        }
        card.append(section.widget());
        surface.set_content(section.widget());

        let this = Rc::new(SettingsWindow {
            surface,
            section,
            away: RefCell::default(),
            turns: Cell::new(0),
            go: RefCell::default(),
            on_hidden: RefCell::default(),
            on_back: RefCell::default(),
        });
        this.wire();
        this
    }

    fn wire(self: &Rc<Self>) {
        let window = self.surface.window().clone();
        {
            let card = self.surface.card().clone();
            window.connect_map(move |w| fit(w, &card));
        }
        {
            // wl_surface.enter comes after the map, and says which output
            // the card is really on.
            let card = self.surface.card().clone();
            window.connect_realize(move |w| {
                let Some(gdk_surface) = w.surface() else {
                    return;
                };
                let (w, card) = (w.clone(), card.clone());
                gdk_surface.connect_enter_monitor(move |_, _| fit(&w, &card));
            });
        }
        {
            let weak = Rc::downgrade(self);
            let keys = gtk4::EventControllerKey::new();
            keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
            keys.connect_key_pressed(move |_, key, _, _| {
                if key != gtk4::gdk::Key::Escape {
                    return glib::Propagation::Proceed;
                }
                if let Some(this) = weak.upgrade() {
                    this.escape();
                }
                glib::Propagation::Stop
            });
            window.add_controller(keys);
        }
        self.listen_hidden();
        {
            let weak = Rc::downgrade(self);
            away::set_host(move |from, go| match weak.upgrade() {
                Some(this) if this.is_shown() => this.leave(from, go),
                _ => go(Back::nowhere()),
            });
        }
        {
            let weak = Rc::downgrade(self);
            self.surface.connect_backdrop_click(move || {
                if let Some(this) = weak.upgrade() {
                    this.hide();
                }
            });
        }
    }

    /// At the end of each hide: the app's hook, and what waited for it. The
    /// surface's own hook runs once.
    fn listen_hidden(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.surface.connect_hidden(move || {
            let Some(this) = weak.upgrade() else { return };
            this.listen_hidden();
            let hook = this.on_hidden.borrow().clone();
            if let Some(hook) = hook {
                hook();
            }
            let go = this.go.take();
            if let Some(go) = go {
                go();
            }
        });
    }

    /// Close the innermost thing: a menu, a form, the search, settings.
    pub(super) fn escape(&self) {
        if !posture_ui::ui::escape::close_innermost(self.surface.window())
            && !self.section.clear_search()
        {
            self.hide();
        }
    }

    /// Step aside, and `go` once the card is off the screen: until then it
    /// has the keyboard.
    fn leave(self: &Rc<Self>, from: &gtk4::Widget, go: Go) {
        let turn = self.turns.get() + 1;
        self.turns.set(turn);
        self.away.replace(Some(Away {
            turn,
            since: Instant::now(),
            from: from.downgrade(),
        }));
        let weak = Rc::downgrade(self);
        let back = move || {
            // From the loop: what was chosen is put in place first.
            glib::idle_add_local_once(move || {
                if let Some(this) = weak.upgrade() {
                    this.come_back(turn);
                }
            });
        };
        self.go.replace(Some(Box::new(move || go(Back::new(back)))));
        self.hide();
    }

    /// Back on the page they left from, with the focus where it was; not when
    /// somebody opened them in the meantime.
    fn come_back(&self, turn: u64) {
        let Some(away) = self.away.borrow_mut().take_if(|a| a.turn == turn) else {
            return;
        };
        let hook = self.on_back.borrow().clone();
        if let Some(hook) = hook {
            hook();
        }
        self.show();
        let on_it = away.from.upgrade().is_some_and(|from| from.grab_focus());
        if on_it {
            self.surface.window().set_focus_visible(true);
        } else {
            self.section.focus_search();
        }
    }

    /// Whether settings stepped aside and are still to come back: the app
    /// keeps them that long.
    pub fn is_away(&self) -> bool {
        self.away
            .borrow()
            .as_ref()
            .is_some_and(|a| a.since.elapsed() < AWAY)
    }

    /// Run `f` just before settings come back by themselves.
    pub fn connect_back(&self, f: impl Fn() + 'static) {
        self.on_back.replace(Some(Rc::new(f)));
    }

    fn show(&self) {
        if !self.is_shown() {
            // Pinned, as the Helm is: a new output must not move it
            // (`Surface::show_on_focused_output`).
            self.surface.show_on_focused_output();
            let section = self.section.clone();
            glib::timeout_add_local_once(
                std::time::Duration::from_millis(
                    (posture_ui::anim::ms(posture_tokens::motion::ENTER) + 60.0) as u64,
                ),
                move || section.refresh(),
            );
        }
    }

    /// Show settings, on `what`. The panes re-read what they edit once the
    /// card is in, as the Helm's sections do.
    pub fn open(&self, what: Open) {
        self.away.take();
        self.show();
        self.section.open(&what);
        self.section.focus_search();
        // Harness hook: the nested session in dev/render.sh has no
        // keyboard, so `POSTURE_SETTINGS_QUERY` types a search on open,
        // for a shot of the hits.
        if let Some(query) = posture_base_core::demo::var("POSTURE_SETTINGS_QUERY") {
            let section = self.section.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                section.search_text(&query)
            });
        }
    }

    pub fn hide(&self) {
        if self.is_shown() {
            self.section.remember();
            self.surface.hide();
        }
    }

    pub fn is_shown(&self) -> bool {
        self.surface.is_shown() && self.surface.window().is_visible()
    }

    /// What a Helm page among the search hits opens: the app hides settings
    /// and shows the Helm on it.
    pub fn set_on_page(&self, f: impl Fn(&str) + 'static) {
        self.section.set_on_page(f);
    }

    #[cfg(test)]
    pub(super) fn section(&self) -> &Rc<SettingsSection> {
        &self.section
    }

    pub fn window(&self) -> &gtk4::Window {
        self.surface.window()
    }

    /// Run `f` once the next hide has finished: the app drops settings
    /// once it stays closed (`Surface::connect_hidden`).
    pub fn connect_hidden(&self, f: impl Fn() + 'static) {
        self.on_hidden.replace(Some(Rc::new(f)));
    }
}

impl Drop for SettingsWindow {
    /// Settings goes with its last handle, window and every pane built
    /// (`Surface::teardown`).
    fn drop(&mut self) {
        self.surface.teardown();
    }
}

/// The card's width on the output the window is on.
fn fit(window: &gtk4::Window, card: &gtk4::Box) {
    let monitor = window
        .surface()
        .and_then(|s| gtk4::prelude::WidgetExt::display(window).monitor_at_surface(&s));
    let Some(monitor) = monitor else { return };
    let width = (monitor.geometry().width() - 2 * MARGIN).min(MAX_WIDTH);
    card.set_width_request(width.max(480));
}
