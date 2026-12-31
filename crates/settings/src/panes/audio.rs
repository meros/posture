//! The Sound page: the launcher's sound controls, each part as a group, and
//! how far the volume keys go.
//!
//! The controls are `posture_widgets::audio::SoundControls`, a second time:
//! both places draw the one service, so neither can say something else than
//! the other. Of the settings file the page edits two fields of `keys`; the
//! third, the brightness step, is on Keyboard & pointer. So its Reset puts back
//! those two and not the section.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::store;
use posture_model::store::Keys;
use posture_settings_kit::form;
use posture_settings_kit::form::{scale_row, section_box, switch_row};
use posture_settings_kit::search::{Entry, row};
use posture_widgets::audio::{Place, SoundControls};

use super::View;

/// A group around `part`, there as long as the part is.
fn frame(title: &str, hint: &str, part: &gtk4::Box) -> gtk4::Box {
    let group = section_box(title, hint);
    part.add_css_class("settings-devices");
    part.add_css_class("section-group");
    group.append(part);
    part.bind_property("visible", &group, "visible")
        .sync_create()
        .build();
    group
}

pub struct SoundPane {
    root: gtk4::Box,
    state: Rc<State>,
    controls: Option<SoundControls>,
}

struct State {
    step: gtk4::Scale,
    boost: gtk4::Switch,
    status: gtk4::Label,
    guard: form::Sync,
}

impl State {
    fn edit(&self, f: impl FnOnce(&mut Keys)) {
        self.guard.edit(f, || self.sync());
    }

    fn sync(&self) {
        let (keys, system) = (store::current().keys(), store::system().keys());
        self.guard.writing(|| {
            self.step.set_value(f64::from(keys.volume_step));
            self.boost.set_active(keys.volume_boost);
        });
        let changed =
            (keys.volume_step, keys.volume_boost) != (system.volume_step, system.volume_boost);
        let default = format!(
            "System default: {}% for each press{}",
            system.volume_step,
            if system.volume_boost {
                ", up to 150%"
            } else {
                ""
            }
        );
        form::set_source(&self.status, changed, &default);
    }
}

impl SoundPane {
    pub fn new(audio: Option<Rc<posture_audio::AudioService>>) -> Self {
        let root = form::pane();
        let controls = audio.map(|audio| SoundControls::new(audio, Place::Settings));
        if let Some(c) = &controls {
            root.append(&frame("Sound", "", &c.unavailable));
            root.append(&frame("Output", "Where sound comes out.", &c.output));
            root.append(&frame("Input", "The microphone that apps hear.", &c.input));
            root.append(&frame("Apps", "What plays now.", &c.apps));
        }

        let keys_group = section_box("Volume keys", "What a press of a volume key does.");
        let (row_step, step) = scale_row(
            "Volume step",
            "Percent per press of a volume key.",
            (1.0, 25.0, 1.0),
            |v| format!("{v:.0}%"),
        );
        keys_group.append(&row_step);
        let (row_boost, boost) = switch_row(
            "Volume past 100%",
            "Louder than 100 %, up to 150 %. It can sound worse.",
            true,
        );
        keys_group.append(&row_boost);
        root.append(&keys_group);

        let reset = form::ResetButtons::new("Put the system's volume keys back.");
        let (footer, status) = form::reset_footer(
            &reset,
            "What the volume and brightness keys do as a NixOS option, to make it the default of this computer.",
            &["keys"],
        );
        root.append(&footer);

        let state = Rc::new(State {
            step: step.clone(),
            boost: boost.clone(),
            status,
            guard: form::Sync::default(),
        });
        {
            let state = state.clone();
            step.connect_value_changed(move |s| {
                let step = s.value().round() as u8;
                state.edit(|k| k.volume_step = step);
            });
        }
        {
            let state = state.clone();
            boost.connect_active_notify(move |s| {
                let on = s.is_active();
                state.edit(|k| k.volume_boost = on);
            });
        }
        {
            let (state, undone) = (state.clone(), state.clone());
            reset.connect(
                move || {
                    let system = store::system().keys();
                    store::edit(|k: &mut Keys| {
                        k.volume_step = system.volume_step;
                        k.volume_boost = system.volume_boost;
                    });
                    state.sync();
                },
                move || undone.sync(),
            );
        }
        state.sync();
        SoundPane {
            root,
            state,
            controls,
        }
    }
}

impl View for SoundPane {
    fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn refresh(&self) {
        self.state.sync();
        if let Some(controls) = &self.controls {
            controls.refresh();
        }
    }
}

pub const SEARCH: &[Entry] = &[
    row(
        "Output",
        "",
        "Speakers and headphones, and what a headset is used for",
        &[
            "sound",
            "audio",
            "output",
            "speaker",
            "speakers",
            "headphones",
            "headset",
            "volume",
            "mute",
            "no sound",
            "music",
            "calls",
        ],
    ),
    row(
        "Input",
        "",
        "The microphone, also the one of a headset",
        &[
            "microphone",
            "mic",
            "headset",
            "headset microphone",
            "test microphone",
            "input device",
            "recording",
        ],
    ),
    row(
        "Apps",
        "",
        "The volume of each app that plays",
        &["app volume", "mixer", "volume mixer"],
    ),
    row(
        "Volume keys",
        "Volume step",
        "Percent for each press of a volume key",
        &["volume", "increment", "sound"],
    )
    .keys(&["keys.volume_step"]),
    row(
        "Volume keys",
        "Volume past 100%",
        "Let the volume go to 150%",
        &["boost", "overamplification", "loud", "louder", "amplify"],
    )
    .keys(&["keys.volume_boost"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Reset puts back what the page shows, and leaves the brightness keys.
    #[test]
    fn a_reset_leaves_what_another_page_edits() {
        posture_ui::gtk_test::run("sound reset", || {
            let pane = SoundPane::new(None);
            store::edit(|k: &mut Keys| k.brightness_step = 9);
            pane.state.step.set_value(12.0);
            pane.state.boost.set_active(false);
            let keys = || store::current().keys();
            assert_eq!((keys().volume_step, keys().volume_boost), (12, false));
            let press = |words: &str| {
                let buttons = posture_ui::ui::a11y::controls(&pane.root);
                let mut buttons = buttons
                    .iter()
                    .filter_map(|w| w.downcast_ref::<gtk4::Button>());
                let button = buttons.find(|b| b.label().as_deref() == Some(words));
                button.expect("a button").emit_clicked();
            };
            press("Reset to system");
            assert_eq!(keys(), {
                let mut keys = store::system().keys();
                keys.brightness_step = 9;
                keys
            });
            press("Undo reset");
            assert_eq!(pane.state.step.value(), 12.0);
            store::reset::<Keys>();
        });
    }
}
