//! The panes, one module each. No pane uses another.

pub mod alerts;
pub mod audio;
pub mod bar;
pub mod battery;
pub mod displays;
pub mod glass;
pub mod idle;
pub mod input;
pub mod launcher;
pub mod look;
pub mod quality;
pub mod system;
#[cfg(test)]
mod tests;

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
