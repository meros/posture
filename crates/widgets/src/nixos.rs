//! What only the system's configuration can turn on: the line for it, copied.

use gtk4::prelude::*;

use posture_ui::ui;

/// "Copy as Nix" for one `line` of a NixOS configuration. Whoever shows it
/// does so on NixOS only.
pub fn copy_button(line: &'static str) -> gtk4::Button {
    copy_line_button("Copy as Nix", line)
}

/// A button called `label` that copies `line`.
pub fn copy_line_button(label: &'static str, line: &'static str) -> gtk4::Button {
    let button = ui::button(label, ui::Kind::Secondary);
    button.set_halign(gtk4::Align::Start);
    button.set_tooltip_text(Some(line));
    let back = posture_base_core::spawn::Timeout::new();
    button.connect_clicked(move |b| {
        b.clipboard().set_text(line);
        b.set_label("Copied");
        ui::a11y::say(b, &format!("Copied {line}"));
        let b = b.downgrade();
        back.arm(std::time::Duration::from_secs(2), move || {
            if let Some(b) = b.upgrade() {
                b.set_label(label);
            }
        });
    });
    button
}
