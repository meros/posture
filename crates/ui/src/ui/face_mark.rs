//! The face in the face indicator ([`super::face_pill`]), drawn as one line and two eyes.
//!
//! While the camera looks, a short arc of the head's outline runs from side to side with the eyes. It
//! closes into a ring when a face is found, and on a match the same line crawls in and is the smile.
//! Only the ends of the line ever move (`face_line`). The eyes are freer: they glance, blink, hop
//! and shake. A state is a [`Pose`], the same numbers for the same two strokes, and a spring carries
//! each number from where it is to where it goes.
//!
//! A frame is paint only, and there are frames only while something moves: between two glances the
//! face waits on a timer, and when it is hidden it has neither.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};

use super::FaceState;
use super::face_line::{INK, Line};
use crate::anim::Spring;

/// The face is drawn on a grid this wide, with 0 in the middle.
const GRID: f64 = 28.0;

/// What can move in the eyes, in units of the grid.
#[derive(Clone, Copy)]
#[repr(usize)]
enum Part {
    /// Both eyes: a shake and a hop.
    X,
    Y,
    /// Where the eyes look.
    GazeX,
    GazeY,
    /// An eye: how far from the middle, how high, half its width, half its height, how far its
    /// middle bends up, how far its outer end hangs, and the line's thickness.
    EyeGap,
    EyeY,
    EyeW,
    EyeH,
    EyeBend,
    EyeTilt,
    EyeInk,
}

const PARTS: usize = Part::EyeInk as usize + 1;

type Pose = [f64; PARTS];

const GAZE: f64 = 2.4;

fn pose(state: FaceState) -> Pose {
    use Part::*;
    let mut pose = [0.0; PARTS];
    let mut set = |parts: &[(Part, f64)]| {
        for &(part, value) in parts {
            pose[part as usize] = value;
        }
    };
    set(&[(EyeGap, 4.6), (EyeH, 1.5), (EyeInk, 3.2)]);
    match state {
        FaceState::Looking => set(&[(GazeX, GAZE), (GazeY, -0.6), (EyeY, -1.0)]),
        FaceState::Found => set(&[(EyeH, 2.0), (EyeInk, 3.6)]),
        // Lids down: it cannot see.
        FaceState::Dark => set(&[
            (EyeY, -2.0),
            (EyeW, 2.5),
            (EyeH, 0.0),
            (EyeBend, -1.8),
            (EyeInk, 2.5),
        ]),
        FaceState::Ok => set(&[(EyeGap, 5.0), (EyeY, -4.0), (EyeH, 2.0), (EyeInk, 3.6)]),
        // Puzzled and not angry: it tries again by itself.
        FaceState::Fail => set(&[
            (EyeY, -3.4),
            (EyeW, 1.8),
            (EyeH, 0.0),
            (EyeTilt, 0.8),
            (EyeInk, 3.0),
        ]),
    }
    pose
}

/// The eyes, the line and the state they pull towards, without a widget.
struct Face {
    springs: [Spring; PARTS],
    line: Line,
    state: FaceState,
    /// How many small moves it has made in this state.
    beat: usize,
}

impl Face {
    fn new(state: FaceState) -> Self {
        let mut part = 0;
        let springs = pose(state).map(|at| {
            // All of them land within the `enter` token, which is how long the lock stays up
            // for the smile. The hop and the shake swing once more than the rest.
            let (stiffness, damping) = match part {
                p if p == Part::X as usize => (900.0, 22.0),
                p if p == Part::Y as usize => (620.0, 26.0),
                _ => (520.0, 32.0),
            };
            part += 1;
            Spring::new(stiffness, damping, at).with_epsilon(0.01, 0.1)
        });
        Face {
            springs,
            line: Line::new(state),
            state,
            beat: 0,
        }
    }

    fn pull(&mut self, part: Part, to: f64) {
        self.springs[part as usize].set_target(to);
    }

    fn turn_to(&mut self, state: FaceState) {
        self.state = state;
        self.beat = 0;
        for (spring, to) in self.springs.iter_mut().zip(pose(state)) {
            spring.set_target(to);
        }
        self.line.turn_to(state);
        match state {
            // A small hop towards the camera.
            FaceState::Ok => self.springs[Part::Y as usize].kick(-75.0),
            FaceState::Fail => self.springs[Part::X as usize].kick(110.0),
            _ => {}
        }
    }

    /// Be in the state at once.
    fn rest(&mut self) {
        self.beat = 0;
        for (spring, at) in self.springs.iter_mut().zip(pose(self.state)) {
            spring.snap(at);
        }
        self.line = Line::new(self.state);
    }

    /// Advance by `dt` seconds; true once nothing moves.
    fn step(&mut self, dt: f64, scale: f64) -> bool {
        if scale <= 0.0 {
            self.rest();
            return true;
        }
        let mut still = self.line.step(dt, scale);
        for spring in &mut self.springs {
            still &= spring.step_with_scale(dt, scale);
        }
        still
    }

    /// Milliseconds until the next small move: a glance while it looks, and a blink now and then
    /// once it has found you, when holding still is the message. The other states just stay.
    fn wait(&self) -> Option<f64> {
        match (self.state, self.beat % 2) {
            (FaceState::Looking, 0) => Some(700.0),
            (FaceState::Looking, _) => Some(1000.0),
            (FaceState::Found, 0) => Some(2200.0),
            (FaceState::Found, _) => Some(90.0),
            _ => None,
        }
    }

    fn next_beat(&mut self) {
        let odd = self.beat % 2 == 1;
        self.beat += 1;
        match self.state {
            FaceState::Looking => {
                self.pull(Part::GazeX, if odd { GAZE } else { -GAZE });
                self.line.glance(odd);
            }
            FaceState::Found => {
                let open = pose(FaceState::Found)[Part::EyeH as usize];
                self.pull(Part::EyeH, if odd { open } else { 0.0 });
            }
            _ => {}
        }
    }

    /// Draw it around 0, on the grid, in `ink`.
    fn draw(&self, s: &gtk4::Snapshot, ink: &gdk::RGBA) {
        let at = |part: Part| self.springs[part as usize].value();
        for side in [-1.0, 1.0] {
            s.save();
            s.translate(&point(
                side * at(Part::EyeGap) + at(Part::GazeX) + at(Part::X),
                at(Part::EyeY) + at(Part::GazeY) + at(Part::Y),
            ));
            eye(
                s,
                [at(Part::EyeW), at(Part::EyeH)],
                at(Part::EyeBend),
                side * at(Part::EyeTilt),
                &pen(at(Part::EyeInk)),
                ink,
            );
            s.restore();
        }
        s.append_stroke(&self.line.path(), &pen(INK), ink);
    }
}

pub(super) fn point(x: f64, y: f64) -> graphene::Point {
    graphene::Point::new(x as f32, y as f32)
}

fn pen(ink: f64) -> gsk::Stroke {
    let pen = gsk::Stroke::new(ink.max(0.1) as f32);
    pen.set_line_cap(gsk::LineCap::Round);
    pen.set_line_join(gsk::LineJoin::Round);
    pen
}

/// An open eye, a closed lid and everything between: a line `w` to each side whose middle rises by
/// `bend`, drawn out `h` up and down.
fn eye(
    s: &gtk4::Snapshot,
    [w, h]: [f64; 2],
    bend: f64,
    tilt: f64,
    pen: &gsk::Stroke,
    ink: &gdk::RGBA,
) {
    let path = gsk::PathBuilder::new();
    // Under this a side is too short to have a direction.
    let (wide, tall) = (w > 0.05, h > 0.05);
    if !wide {
        path.move_to(0.0, -h as f32);
        path.line_to(0.0, h.max(0.01) as f32);
        s.append_stroke(&path.to_path(), pen, ink);
        return;
    }
    let (w, h, tilt) = (w as f32, h as f32, tilt as f32);
    let (end, middle) = ((bend / 2.0) as f32, (-bend * 1.5) as f32);
    path.move_to(-w, end - tilt - h);
    path.quad_to(0.0, middle - h, w, end + tilt - h);
    if tall {
        path.line_to(w, end + tilt + h);
        path.quad_to(0.0, middle + h, -w, end - tilt + h);
        path.close();
    }
    let path = path.to_path();
    if tall {
        s.append_fill(&path, gsk::FillRule::Winding, ink);
    }
    s.append_stroke(&path, pen, ink);
}

mod imp {
    use super::*;

    pub struct FaceMark {
        pub(super) face: RefCell<Face>,
        /// Nobody has seen the face as it is, so the next state needs no way there.
        pub(super) unseen: Cell<bool>,
        pub(super) tick: RefCell<Option<gtk4::TickCallbackId>>,
        pub(super) last_frame: Cell<Option<i64>>,
        pub(super) beat: posture_base_core::spawn::Timeout,
    }

    impl Default for FaceMark {
        fn default() -> Self {
            FaceMark {
                face: RefCell::new(Face::new(FaceState::Looking)),
                unseen: Cell::new(true),
                tick: RefCell::default(),
                last_frame: Cell::default(),
                beat: posture_base_core::spawn::Timeout::new(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FaceMark {
        const NAME: &'static str = "PostureFaceMark";
        type Type = super::FaceMark;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for FaceMark {
        fn dispose(&self) {
            self.obj().stop();
        }
    }

    impl WidgetImpl for FaceMark {
        fn map(&self) {
            self.parent_map();
            self.obj().wait_for_beat();
        }

        fn unmap(&self) {
            self.obj().stop();
            self.face.borrow_mut().rest();
            self.unseen.set(true);
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.unseen.set(false);
            let obj = self.obj();
            let (w, h) = (f64::from(obj.width()), f64::from(obj.height()));
            snapshot.save();
            snapshot.translate(&point(w / 2.0, h / 2.0));
            let unit = (w.min(h) / GRID) as f32;
            snapshot.scale(unit, unit);
            self.face.borrow().draw(snapshot, &obj.color());
            snapshot.restore();
        }
    }
}

glib::wrapper! {
    /// The drawn face. Its colour is the widget's own text colour (components/face.css).
    pub struct FaceMark(ObjectSubclass<imp::FaceMark>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl FaceMark {
    pub(super) fn new(size: i32) -> Self {
        let mark: FaceMark = glib::Object::builder()
            .property("accessible-role", gtk4::AccessibleRole::Presentation)
            .build();
        mark.set_size_request(size, size);
        mark.set_valign(gtk4::Align::Center);
        mark.add_css_class("ui-face-mark");
        mark
    }

    pub(super) fn turn_to(&self, state: FaceState) {
        let imp = self.imp();
        {
            let mut face = imp.face.borrow_mut();
            if face.state == state {
                return;
            }
            face.turn_to(state);
            if imp.unseen.get() {
                face.rest();
            }
        }
        self.queue_draw();
        if self.is_mapped() {
            self.run();
            self.wait_for_beat();
        }
    }

    fn stop(&self) {
        let imp = self.imp();
        if let Some(tick) = imp.tick.borrow_mut().take() {
            tick.remove();
        }
        imp.beat.cancel();
    }

    /// Draw frames until nothing moves.
    fn run(&self) {
        let imp = self.imp();
        if imp.tick.borrow().is_some() {
            return;
        }
        imp.last_frame.set(None);
        let tick = self.add_tick_callback(|mark, clock| {
            let imp = mark.imp();
            let now = clock.frame_time();
            let last = imp.last_frame.replace(Some(now)).unwrap_or(now);
            let scale = crate::anim::scale();
            let still = imp.face.borrow_mut().step((now - last) as f64 / 1e6, scale);
            mark.queue_draw();
            if !still {
                return glib::ControlFlow::Continue;
            }
            drop(imp.tick.borrow_mut().take());
            glib::ControlFlow::Break
        });
        *imp.tick.borrow_mut() = Some(tick);
    }

    /// Without motion the face makes no small moves, and each state is a still picture.
    fn wait_for_beat(&self) {
        let imp = self.imp();
        imp.beat.cancel();
        let scale = crate::anim::scale();
        let Some(ms) = imp.face.borrow().wait().filter(|_| scale > 0.0) else {
            return;
        };
        let mark = self.downgrade();
        imp.beat
            .arm(Duration::from_millis((ms * scale) as u64), move || {
                let Some(mark) = mark.upgrade() else { return };
                mark.imp().face.borrow_mut().next_beat();
                mark.run();
                mark.wait_for_beat();
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk4::cairo;

    const STATES: [FaceState; 5] = FaceState::ALL;
    /// Room around the face in a test picture, for what reaches outside.
    const MARGIN: usize = 6;
    const SIDE: usize = GRID as usize + 2 * MARGIN;

    /// The face at its real size in one colour: how much ink each pixel has.
    fn picture(face: &Face) -> Vec<u8> {
        let snapshot = gtk4::Snapshot::new();
        face.draw(&snapshot, &gdk::RGBA::BLACK);
        let node = snapshot.to_node().expect("a face is drawn");
        let side = SIDE as i32;
        let mut image = cairo::ImageSurface::create(cairo::Format::ARgb32, side, side).unwrap();
        {
            let cr = cairo::Context::new(&image).unwrap();
            cr.translate(f64::from(side) / 2.0, f64::from(side) / 2.0);
            node.draw(&cr);
        }
        image.flush();
        let data = image.data().unwrap();
        data.as_chunks::<4>().0.iter().map(|px| px[3]).collect()
    }

    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.iter()
            .zip(b)
            .filter(|(a, b)| a.abs_diff(**b) > 96)
            .count()
    }

    #[test]
    fn every_state_is_its_own_picture_without_colour() {
        crate::gtk_test::run("the face's pictures", || {
            let pictures = STATES.map(|s| picture(&Face::new(s)));
            for (i, a) in pictures.iter().enumerate() {
                for (j, b) in pictures.iter().enumerate().skip(i + 1) {
                    let n = differing(a, b);
                    assert!(n >= 40, "{:?} and {:?}: {n} pixels", STATES[i], STATES[j]);
                }
            }
        });
    }

    #[test]
    fn a_still_face_stays_inside_its_box() {
        crate::gtk_test::run("the face's bounds", || {
            for state in STATES {
                for (i, ink) in picture(&Face::new(state)).iter().enumerate() {
                    let inside = MARGIN..SIDE - MARGIN;
                    let in_box = inside.contains(&(i % SIDE)) && inside.contains(&(i / SIDE));
                    assert!(in_box || *ink == 0, "{state:?} reaches outside");
                }
            }
        });
    }

    /// A line that swung wide on its way would cross the words or the pill's edge.
    #[test]
    fn a_change_stays_near_the_face() {
        crate::gtk_test::run("the face on its way", || {
            for from in STATES {
                for to in STATES {
                    let mut face = Face::new(from);
                    face.turn_to(to);
                    while !face.step(1.0 / 60.0, 1.0) {
                        // Less than the shake and the hop, and the pill's padding.
                        let near = MARGIN - 4..SIDE - (MARGIN - 4);
                        for (i, ink) in picture(&face).iter().enumerate() {
                            let inside = near.contains(&(i % SIDE)) && near.contains(&(i / SIDE));
                            assert!(inside || *ink < 96, "{from:?} to {to:?} reaches outside");
                        }
                    }
                }
            }
        });
    }

    /// The lock opens one `enter` after the match (`face_settle` in crates/lock), from whatever
    /// the face was doing. The line's own test is beside it.
    #[test]
    fn the_eyes_have_landed_when_the_lock_opens() {
        let enter = posture_tokens::motion::ENTER.ms / 1000.0;
        let smile = pose(FaceState::Ok);
        for from in STATES {
            for hz in [60.0, 144.0] {
                let mut face = Face::new(from);
                face.turn_to(FaceState::Ok);
                for _ in 0..(enter * hz) as usize {
                    face.step(1.0 / hz, 1.0);
                }
                for (part, spring) in face.springs.iter().enumerate() {
                    let off = (spring.value() - smile[part]).abs();
                    assert!(
                        off < 0.35,
                        "{from:?} at {hz} Hz: part {part} is {off:.2} off"
                    );
                }
            }
        }
    }

    #[test]
    fn every_change_comes_to_rest() {
        for from in STATES {
            for to in STATES {
                let mut face = Face::new(from);
                face.turn_to(to);
                let frames = (0..120).position(|_| face.step(1.0 / 60.0, 1.0));
                assert!(frames.is_some(), "{from:?} to {to:?} never stops");
            }
        }
    }

    #[test]
    fn without_motion_a_change_is_one_step() {
        let mut face = Face::new(FaceState::Found);
        face.turn_to(FaceState::Fail);
        assert!(face.step(0.0, 0.0));
        assert_eq!(face.springs[Part::X as usize].value(), 0.0);
        assert_eq!(
            face.springs[Part::EyeTilt as usize].value(),
            pose(FaceState::Fail)[Part::EyeTilt as usize]
        );
    }

    /// GTK's reduced-motion switch, on a face that is on screen.
    #[test]
    fn with_reduced_motion_it_neither_glances_nor_travels() {
        crate::gtk_test::run("the face without motion", || {
            let settings = gtk4::Settings::default().unwrap();
            let before = settings.is_gtk_enable_animations();
            settings.set_gtk_enable_animations(false);
            let mark = FaceMark::new(28);
            let window = gtk4::Window::builder().child(&mark).build();
            window.present();
            crate::gtk_test::settle(200);
            let glances = mark.imp().beat.is_armed();
            mark.turn_to(FaceState::Ok);
            crate::gtk_test::settle(200);
            let eye = mark.imp().face.borrow().springs[Part::EyeY as usize].value();
            let draws = mark.imp().tick.borrow().is_some();
            window.destroy();
            settings.set_gtk_enable_animations(before);
            assert!(!glances && !draws);
            assert_eq!(eye, pose(FaceState::Ok)[Part::EyeY as usize]);
        });
    }

    #[test]
    fn a_hidden_face_has_no_frames_and_no_timer() {
        crate::gtk_test::run("the hidden face", || {
            let mark = FaceMark::new(28);
            let window = gtk4::Window::builder().child(&mark).build();
            window.present();
            crate::gtk_test::settle(200);
            mark.turn_to(FaceState::Found);
            assert!(mark.imp().beat.is_armed());
            mark.set_visible(false);
            assert!(mark.imp().tick.borrow().is_none());
            assert!(!mark.imp().beat.is_armed());
            // Shown again in another state, it is there at once.
            mark.turn_to(FaceState::Dark);
            let eye = mark.imp().face.borrow().springs[Part::EyeH as usize].value();
            assert_eq!(eye, 0.0);
            window.destroy();
        });
    }
}
