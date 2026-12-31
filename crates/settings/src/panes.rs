//! The panes, one module each. No pane uses another.

use gtk4::prelude::*;

pub mod alerts;
pub mod apps;
pub mod audio;
pub mod bar;
pub mod battery;
pub mod bluetooth;
pub mod displays;
pub mod glass;
pub mod idle;
pub mod input;
pub mod launcher;
pub mod look;
pub mod network;
pub mod quality;
pub mod system;
#[cfg(test)]
mod tests;

/// A group around `part`, a piece of controls that the launcher shows too:
/// there as long as the part is.
fn frame(title: &str, hint: &str, part: &gtk4::Box) -> gtk4::Box {
    let group = posture_settings_kit::form::section_box(title, hint);
    part.add_css_class("settings-devices");
    part.add_css_class("section-group");
    group.append(part);
    part.bind_property("visible", &group, "visible")
        .sync_create()
        .build();
    group
}

/// A built pane, as the window holds it.
pub trait View {
    fn widget(&self) -> &gtk4::Box;

    /// Read again what the pane edits or shows. Settings asks when it opens.
    fn refresh(&self);

    /// Drive the pane by itself, for the render scripts. Only Displays can.
    fn demo(&self, _demo: Demo) {}
}

#[derive(Clone, Copy, Debug)]
pub enum Demo {
    /// Move an output and apply it.
    Apply,
    /// Every dropdown choice in turn.
    Cycle,
}
