//! The mark on a row that the settings file changes from the system's, and the
//! right-click that puts the system's value back.

use std::rc::Rc;

use gtk4::prelude::*;

use super::SettingsSection;
use super::reveal::{descendants, find_row_in};

impl SettingsSection {
    /// Mark every row the search index gives keys (`posture_settings_kit::search::Entry`) while
    /// the settings file changes it from the system's, and give it a
    /// right-click that puts the system's back, for that row alone. The
    /// pane's Reset does the same for all of it.
    pub(super) fn install_marks(self: &Rc<Self>) {
        // Weak: the section holds the root the slot is tied to.
        let weak = Rc::downgrade(self);
        posture_model::store::watch(&self.root, move |_| {
            if let Some(this) = weak.upgrade() {
                this.mark_changed();
            }
        });
    }

    /// [`Self::install_marks`] for the pane `name`, once it is built.
    pub(super) fn mark_pane(&self, name: &str) {
        let mut marks = Vec::new();
        for posture_settings_kit::search::Tab {
            name: tab, entries, ..
        } in posture_settings_kit::search::tabs()
            .iter()
            .filter(|t| t.name == name)
        {
            let Some(page) = self.stack.child_by_name(tab) else {
                continue;
            };
            for e in entries
                .iter()
                .filter(|e| !e.keys.is_empty() && !e.title.is_empty())
            {
                let Some(row) = find_row_in(&page, e.group, e.title, false) else {
                    log::warn!("settings: no row {} › {} to mark", e.group, e.title);
                    continue;
                };
                let Some(label) = descendants(&row).into_iter().find_map(|w| {
                    w.has_css_class("settings-row-label")
                        .then(|| w.downcast::<gtk4::Label>().ok())
                        .flatten()
                }) else {
                    continue;
                };
                let keys = e.keys;
                let click = gtk4::GestureClick::new();
                click.set_button(gtk4::gdk::BUTTON_SECONDARY);
                let weak = self.me.clone();
                click.connect_released(move |_, _, _, _| {
                    reset_keys(keys);
                    // The panes read the store when told to, not on every
                    // change; this one shows the value just put back.
                    if let Some(this) = weak.upgrade() {
                        this.refresh_pane(tab);
                    }
                });
                row.add_controller(click);
                marks.push(Mark { label, keys });
            }
        }
        self.marks.borrow_mut().extend(marks);
        self.mark_changed();
    }
}

impl SettingsSection {
    /// Mark each row the settings file changes from the system's: a 6px
    /// accent dot in the gutter before its name, the name in its own ink
    /// and at its own x, and a tooltip saying so and how to put it back.
    /// Not the name in the accent: at body size that is under the text
    /// tokens' contrast floor (§3.2) and reads as a link.
    fn mark_changed(&self) {
        let values = |s: posture_model::store::Settings| serde_json::to_value(s.effective()).ok();
        let (Some(now), Some(system)) = (
            values(posture_model::store::current()),
            values(posture_model::store::Settings::default()),
        ) else {
            return;
        };
        let at = |v: &serde_json::Value, key: &str| {
            key.split_once('.')
                .and_then(|(section, field)| v.get(section)?.get(field).cloned())
        };
        for mark in self.marks.borrow().iter() {
            let changed = mark.keys.iter().any(|k| at(&now, k) != at(&system, k));
            posture_ui::ui::set_changed(&mark.label, changed);
            mark.label.set_tooltip_text(changed.then_some(
                "Changed from the system's default. Right-click the row to put it back.",
            ));
        }
    }
}

/// A row that edits the settings file: its name, which is marked while the
/// file changes it, and its keys.
pub(super) struct Mark {
    pub(super) label: gtk4::Label,
    pub(super) keys: &'static [&'static str],
}

/// Put the system's value back for `keys`, in the settings file. A
/// section that is then the system's again leaves the file, as the pane's
/// Reset removes it: kept, it would hold the values of today's system
/// against a later change to the system's defaults.
fn reset_keys(keys: &[&str]) {
    let system = posture_model::store::Settings::default();
    posture_model::store::update(|s| {
        for key in keys {
            if let Some(value) = system.get(key)
                && let Err(e) = s.set(key, value)
            {
                log::warn!("settings: reset {key}: {e}");
            }
        }
        *s = without_system_sections(s, &system, keys);
    });
}

/// `user` without the sections of `keys` that say what the system says.
pub(super) fn without_system_sections(
    user: &posture_model::store::Settings,
    system: &posture_model::store::Settings,
    keys: &[&str],
) -> posture_model::store::Settings {
    let (Ok(mut file), Ok(effective)) = (
        serde_json::to_value(user),
        serde_json::to_value(system.effective()),
    ) else {
        return user.clone();
    };
    for section in keys
        .iter()
        .filter_map(|k| k.split_once('.').map(|(s, _)| s))
    {
        if file
            .get(section)
            .is_some_and(|v| Some(v) == effective.get(section))
            && let Some(slot) = file.get_mut(section)
        {
            *slot = serde_json::Value::Null;
        }
    }
    serde_json::from_value(file).unwrap_or_else(|_| user.clone())
}
