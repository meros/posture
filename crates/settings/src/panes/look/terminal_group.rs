//! Which terminals get the shell's colours.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_model::{store, store::Look};
use posture_settings_kit::{form, form::section_box};
use posture_ui::theme::terminals::ALL;

use super::state::State;

/// What people call each of [`ALL`], in its order.
const NAMES: [&str; ALL.len()] = ["Alacritty", "foot", "Ghostty", "kitty"];

pub(super) struct TerminalGroup {
    pub(super) root: gtk4::Box,
    /// One for each of [`ALL`], in its order.
    switches: Vec<gtk4::Switch>,
}

impl TerminalGroup {
    pub(super) fn build() -> Self {
        let group = section_box(
            "Terminal colours",
            "Writes the shell's colours to a file for each terminal you switch on. Add the line under its name to the terminal's own config, and take out the colours that are there. Posture never changes that config.",
        );
        let switches = ALL
            .iter()
            .zip(NAMES)
            .map(|(t, name)| {
                let line = t.include_line();
                let hint = format!("Add this line to ~/.config/{}: {line}", t.config);
                let (row, switch) = form::switch_row(name, &hint, false);
                form::subtitle(&row, &line);
                group.append(&row);
                switch
            })
            .collect();
        Self {
            root: group,
            switches,
        }
    }

    pub(super) fn show(&self, look: &Look) {
        for (t, switch) in ALL.iter().zip(&self.switches) {
            switch.set_active((t.get)(look));
        }
    }

    pub(super) fn connect(&self, state: &Rc<State>) {
        for (t, switch) in ALL.iter().zip(&self.switches) {
            let set = t.set;
            state.on_switch(switch, move |on| store::edit::<Look>(|l| set(l, on)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_name_is_its_terminals() {
        for (t, name) in ALL.iter().zip(NAMES) {
            assert_eq!(t.program, name.to_lowercase());
        }
    }
}
