//! The face indicator: a small face and a line of words in a thin glass pill.
//!
//! `ui::face_pill()`; `ui::set_face_state`, `ui::set_face_enter` at runtime.
//! The face itself is drawn in `face_mark`.

use gtk4::Align;
use gtk4::prelude::*;

use super::class::{swap, toggle};
use super::{Card, FaceMark, Text, Tone, card, hbox, text, vbox};

/// Every state the face can be in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceState {
    /// The camera is looking: it glances from side to side.
    Looking,
    /// No usable frame: the eyes close.
    Dark,
    /// A face is in view: the eyes meet yours and the ring closes.
    Found,
    /// Recognised: the ring becomes a smile.
    Ok,
    /// Not recognised: a frown and a shake.
    Fail,
}

impl FaceState {
    pub const ALL: [FaceState; 5] = [
        FaceState::Looking,
        FaceState::Dark,
        FaceState::Found,
        FaceState::Ok,
        FaceState::Fail,
    ];

    fn class(self) -> &'static str {
        match self {
            FaceState::Looking => "looking",
            FaceState::Dark => "dark",
            FaceState::Found => "found",
            FaceState::Ok => "ok",
            FaceState::Fail => "fail",
        }
    }
}

/// The face indicator: a thin glass pill holding the face and a line of
/// words, inside a wrapper that carries the entrance.
pub struct FacePill {
    /// Carries the entrance ([`set_face_enter`]), so
    /// a state change on the pill cannot replay it.
    pub wrap: gtk4::Box,
    pub pill: gtk4::Box,
    pub mark: FaceMark,
    pub label: gtk4::Label,
}

/// The face is a pill's size inside the bar: the pill is a capsule of the
/// bar's height, so the head is concentric with its round end.
const MARK: i32 = (posture_tokens::BAR_HEIGHT - 2 * posture_tokens::BAR_INSET) as i32;

pub fn face_pill() -> FacePill {
    let pill = hbox(0);
    pill.set_halign(Align::Center);
    pill.set_valign(Align::Start);
    card::adopt(&pill, Card::Thin);
    pill.add_css_class("ui-face-pill");
    let mark = FaceMark::new(MARK);
    let label = text("", Text::TitleSm, Tone::Fg);
    label.add_css_class("ui-face-words");
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    // The pill is wider than its words (one fixed width for every wording,
    // see 14-elevation-face.css). The face stays where it is whatever the
    // words say, and the words start at a fixed gap from it: centring the
    // pair would move the face every time the wording changed length. The
    // label asks for no width of its own and fills what is there, so a long
    // wording is cut and does not widen the pill.
    mark.set_margin_end(posture_tokens::space(4));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_max_width_chars(1);
    let row = hbox(0);
    row.set_hexpand(true);
    row.append(&mark);
    row.append(&label);
    pill.append(&row);
    let wrap = vbox(0);
    wrap.set_halign(Align::Center);
    wrap.set_valign(Align::Start);
    wrap.append(&pill);
    FacePill {
        wrap,
        pill,
        mark,
        label,
    }
}

/// Put the face (and the pill, if given) into `state`. `None` clears the
/// colours and leaves the drawing, which is what a hidden indicator wants.
///
/// The pill carries the state as well as the face because two states say
/// something the face cannot: `Dark` and `Ok` recolour the pill.
pub fn set_face_state(mark: &FaceMark, pill: Option<&gtk4::Box>, state: Option<FaceState>) {
    let one = state.map(FaceState::class);
    swap(mark, FaceState::ALL.map(FaceState::class), one);
    if let Some(state) = state {
        mark.turn_to(state);
    }
    if let Some(pill) = pill {
        swap(pill, FaceState::ALL.map(FaceState::class), one);
    }
}

/// Play the pill's entrance on the wrapper that carries it. Clear it and
/// set it again on a later frame to replay it.
pub fn set_face_enter(wrap: &impl IsA<gtk4::Widget>, entering: bool) {
    toggle(wrap, "ui-face-enter", entering);
}

/// The indicator state a scan's progress renders as. Note `Face` is
/// `Found`: the engine names what it is doing, the indicator what it looks
/// like, and they are not the same word.
impl From<posture_base_core::face::Progress> for FaceState {
    fn from(p: posture_base_core::face::Progress) -> FaceState {
        use posture_base_core::face::Progress;
        match p {
            Progress::Looking => FaceState::Looking,
            Progress::Dark => FaceState::Dark,
            Progress::Face
            | Progress::TurnToScreen
            | Progress::HoldStill
            | Progress::MoveCloser => FaceState::Found,
        }
    }
}
