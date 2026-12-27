//! Who signs in: the greeter's row of users, and the lock's "Switch user".

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;

use posture_switch_user as switch_user;
use posture_ui::auth_field::Tone;
use posture_ui::ui;
use posture_ui::ui::icons;

use super::SurfaceSet;

/// Data for one user chip. Sourced from [`posture_switch_user::list`] when
/// available (avatar + presence), otherwise just a name.
///
/// Greeter-only. The chip is an answer to "who are you", and only the greeter
/// asks that; the lock screen already knows, and its one switching affordance
/// is the button that hands the seat to a greeter so the question can be asked
/// where it can be answered.
#[derive(Clone, PartialEq, Eq)]
pub struct UserChip {
    pub user: String,
    pub logged_in: bool,
    pub icon: Option<String>,
}

impl UserChip {
    /// A bare-name chip (no avatar image, no presence) for the
    /// POSTURE_GREET_USERS fallback.
    pub fn plain(user: &str) -> Self {
        Self {
            user: user.to_string(),
            logged_in: false,
            icon: None,
        }
    }
}

/// Avatar diameter in the greeter's user row.
const CHIP_AVATAR_SIZE: i32 = 24;

/// What a user chip's click does, set once the surface knows.
pub(super) type OnUserSelect = Rc<RefCell<Option<Rc<dyn Fn(String)>>>>;

/// Clear `row` and (re)build one greeter button per user, wiring each to the
/// shared select callback. Returns the (name, button) handles so the surface
/// can move the selection. Shared by the initial `build_content` and the
/// async `set_user_chips` refill.
///
/// Whether the row is on screen is decided once, by `build_content`, and is
/// deliberately not this function's business — see `set_user_chips`.
pub(super) fn fill_chip_row(
    track: &gtk4::Box,
    users: &[UserChip],
    active: &str,
    on_select: &OnUserSelect,
) -> Vec<(String, gtk4::Button, gtk4::Widget)> {
    while let Some(child) = track.first_child() {
        track.remove(&child);
    }
    let mut chips = Vec::with_capacity(users.len());
    for u in users {
        let (chip, avatar) = user_button(u, u.user == active);
        let cb = on_select.clone();
        let name = u.user.clone();
        chip.connect_clicked(move |_| {
            if let Some(cb) = cb.borrow().clone() {
                cb(name.clone());
            }
        });
        track.append(&chip);
        chips.push((u.user.clone(), chip, avatar));
    }
    chips
}

/// One user segment inside the greeter's glass capsule: avatar (with active
/// ring and presence dot) and username. Uses the bar's segmented control so
/// selection reads as a quiet glass fill rather than a solid accent block.
fn user_button(u: &UserChip, active: bool) -> (gtk4::Button, gtk4::Widget) {
    let content = ui::hbox(2);
    content.set_valign(gtk4::Align::Center);
    let avatar = ui::avatar(&u.user, u.icon.as_deref(), CHIP_AVATAR_SIZE, u.logged_in);
    ui::set_avatar_active(&avatar, active);
    content.append(&avatar);
    content.append(&gtk4::Label::new(Some(&u.user)));
    let btn = gtk4::Button::builder().child(&content).build();
    ui::segment::adopt(&btn, true);
    btn.add_css_class("lock-user");
    if u.logged_in {
        btn.set_tooltip_text(Some("Signed in: resumes the running session"));
    }
    ui::set_selection(
        &btn,
        if active {
            ui::Selection::Focused
        } else {
            ui::Selection::Idle
        },
    );
    (btn, avatar)
}

/// Lock-mode "Switch user" glass capsule — jumps to a greeter instead of
/// offering direct user targets.
///
/// Hosted inside a thin liquid-glass capsule (`ui::Card::Thin`), matching the
/// greeter's user capsule in the same slot below the card. Uses a flat inner
/// button (transparent at rest, hover overlay on pointer) so the capsule reads
/// as one seamless piece of glass rather than a box inside a box.
pub(super) fn build_switch_capsule(set: &SurfaceSet) -> gtk4::Box {
    let capsule = ui::hbox(0);
    capsule.set_halign(gtk4::Align::Center);
    ui::card::adopt(&capsule, ui::Card::Thin);
    capsule.add_css_class("lock-switch-user");
    let content = ui::hbox(3);
    content.set_valign(gtk4::Align::Center);
    let icon = ui::text(icons::SWITCH_USER, ui::Text::Label, ui::Tone::Muted);
    ui::glyph::adopt(&icon, ui::Text::Label, ui::Tone::Muted);
    let label = ui::text("Switch user", ui::Text::Label, ui::Tone::Fg);
    content.append(&icon);
    content.append(&label);
    let btn = ui::button_with(
        ui::Face::Child(content.upcast_ref()),
        ui::Kind::Flat,
        ui::Size::Small,
    );
    btn.add_css_class("lock-switch-btn");
    let set = set.clone();
    btn.connect_clicked(move |_| {
        set.set_status("Switching\u{2026}", Tone::Info);
        let delay = set.begin_handoff(None);
        glib::timeout_add_local_once(delay, switch_user::to_greeter);
    });
    capsule.append(&btn);
    capsule
}
