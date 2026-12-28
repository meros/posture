//! The mark on a row that the settings file changes from the system's: a
//! button after its name that puts the system's value back.

use std::rc::Rc;

use gtk4::prelude::*;
use posture_settings_kit::form;

use super::SettingsSection;
use super::reveal::{descendants, find_row_in};

impl SettingsSection {
    /// Mark every row the search index gives keys (`posture_settings_kit::search::Entry`) while
    /// the settings file changes it from the system's, with the button that
    /// puts the system's back, for that row alone; a right-click on the row
    /// does it too. The pane's Reset does the same for all of it.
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
                let back = posture_ui::ui::reset_button(
                    e.title,
                    "Changed from the system's default. Press to put it back.",
                );
                form::after_name(&label, &back);
                let reset = {
                    let (section, row) = (self.me.clone(), row.downgrade());
                    move || {
                        reset_keys(keys);
                        // The panes read the store when told to, not on every
                        // change; this one shows the value just put back.
                        if let Some(this) = section.upgrade() {
                            this.refresh_pane(tab);
                        }
                        row.upgrade()
                    }
                };
                let click = gtk4::GestureClick::new();
                click.set_button(gtk4::gdk::BUTTON_SECONDARY);
                {
                    let (reset, back) = (reset.clone(), back.downgrade());
                    click.connect_released(move |_, _, _, _| {
                        if back.upgrade().is_some_and(|b| b.get_visible()) {
                            reset();
                        }
                    });
                }
                row.add_controller(click);
                back.connect_clicked(move |b| {
                    let row = reset();
                    // The button goes with the change: the keyboard moves on
                    // to the control it put back.
                    b.set_visible(false);
                    if let Some(row) = row.filter(|r| r.root().is_some()) {
                        row.child_focus(gtk4::DirectionType::TabForward);
                    }
                });
                marks.push(Mark { back, keys });
            }
            if let Some(legend) = legend(&page) {
                self.legends.borrow_mut().push((tab, legend));
            }
        }
        self.marks.borrow_mut().extend(marks);
        self.mark_changed();
    }
}

impl SettingsSection {
    /// Show the way back on each row the settings file changes from the
    /// system's, and the line at the foot of a pane that has one.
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
        self.show_marks(|keys| keys.iter().any(|k| at(&now, k) != at(&system, k)));
    }

    /// Show the mark on the rows whose keys are `changed`.
    pub(super) fn show_marks(&self, changed: impl Fn(&[&str]) -> bool) {
        for mark in self.marks.borrow().iter() {
            mark.back.set_visible(changed(mark.keys));
        }
        for (tab, legend) in self.legends.borrow().iter() {
            let page = self.stack.child_by_name(tab);
            legend.set_visible(page.is_some_and(|page| {
                self.marks
                    .borrow()
                    .iter()
                    .any(|m| m.back.get_visible() && m.back.is_ancestor(&page))
            }));
        }
    }
}

/// The line that says what the mark is, under the status at the foot of
/// `page`.
fn legend(page: &gtk4::Widget) -> Option<gtk4::Label> {
    let footer = descendants(page)
        .into_iter()
        .rfind(|w| w.has_css_class("settings-footer"))?
        .downcast::<gtk4::Box>()
        .ok()?;
    let line = form::caption(
        &format!(
            "{} puts one changed setting back to the system's.",
            posture_ui::ui::icons::RESET
        ),
        posture_ui::ui::Tone::Muted,
    );
    line.set_visible(false);
    footer.append(&line);
    Some(line)
}

/// A row that edits the settings file: the way back, shown while the file
/// changes it, and its keys.
pub(super) struct Mark {
    pub(super) back: gtk4::Button,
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
