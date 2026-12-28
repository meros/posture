//! The battery saver (`battery_saver` in the settings): decides whether it
//! saves now, and tells each part that saves.
//!
//! | what | who does it |
//! |---|---|
//! | dark mode, no animations, no glass | the theme (`posture_ui::theme::set_saver`) |
//! | the wallpaper | `crate::wallpaper_battery`, which observes this |
//! | brightness, power profile | [`levels`], on a thread of its own |
//!
//! The first two are layered over the settings and need nothing put back. The
//! last two are the computer's own state, so what they were is kept in a file
//! until it is put back.
//!
//! Nothing polls: the battery (`posture_system::battery`) and the settings say
//! when they moved. On a computer without a battery none of it runs.

use std::cell::Cell;
use std::sync::mpsc;

use posture_base_core::service::Observed;
use posture_model::{
    store,
    store::{BatterySaver, SaverWallpaper},
};
use posture_system::battery;
use posture_ui::theme;

mod levels;

thread_local! {
    static SAVING: Observed<bool> = Observed::new(false);
    static AVAILABLE: Cell<bool> = const { Cell::new(false) };
}

/// Whether this computer has a battery to save, once [`follow`] has looked.
pub fn available() -> bool {
    AVAILABLE.with(Cell::get)
}

/// Whether the battery saver saves now.
pub fn saving() -> bool {
    SAVING.with(|s| s.with(|on| *on))
}

/// What the wallpaper shall do now.
pub fn wallpaper() -> SaverWallpaper {
    if saving() {
        store::with(|s| s.battery_saver().wallpaper)
    } else {
        SaverWallpaper::Keep
    }
}

/// Run `cb` with `owner` when the saving starts or ends, while `owner` lives.
pub fn watch<O: glib::prelude::IsA<glib::Object>>(owner: &O, cb: impl Fn(&O) + 'static) {
    SAVING.with(|s| s.watch(owner, cb));
}

/// Run `cb` when the saving starts or ends, for the rest of the process.
pub fn observe_forever(cb: impl Fn() + 'static) {
    SAVING.with(|s| s.connect_change_forever(cb));
}

/// Start following, in the shell's process, after the settings are read and
/// before the first glass is sent.
pub fn follow() {
    if !battery::start() {
        return;
    }
    AVAILABLE.with(|a| a.set(true));
    let (tx, rx) = mpsc::channel();
    let file = posture_base_core::paths::app_state_dir("battery-saver");
    posture_base_core::spawn::spawn_thread("battery-saver", move || {
        levels::serve(&rx, levels::Levels::new(levels::Computer, file));
    });
    let last = Cell::new(None);
    let apply = std::rc::Rc::new(move || {
        let saver = store::with(|s| s.battery_saver());
        let was = saving();
        let on = battery::current().is_some_and(|b| saver.saves(b.on_battery(), b.capacity, was));
        if on != was {
            log::info!("battery saver: {}", if on { "saving" } else { "done" });
        }
        theme::set_saver(layer(&saver, on));
        let want = levels::Want::of(&saver, on);
        if last.replace(Some(want)) != Some(want) {
            let _ = tx.send(want);
        }
        SAVING.with(|s| s.set_if_changed(on));
    });
    apply();
    {
        let apply = apply.clone();
        battery::observe_forever(move || apply());
    }
    store::observe_section_forever(|s| s.battery_saver(), move |_| apply());
}

/// What the theme shall show.
fn layer(saver: &BatterySaver, on: bool) -> theme::Saver {
    if !on {
        return theme::Saver::OFF;
    }
    theme::Saver {
        on: true,
        dark: saver.dark,
        still: saver.stop_motion,
        solid: saver.no_glass,
    }
}
