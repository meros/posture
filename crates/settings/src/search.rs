//! The search field: its hits, and opening one.

use gtk4::prelude::*;

use posture_host::Host;

use super::SettingsSection;
use super::table::PANES;

impl SettingsSection {
    /// List the index's hits for `query` in place of the panes; the panes
    /// again when it is empty.
    pub(super) fn search_for(&self, query: &str) {
        posture_ui::ui::clear_children(&self.results);
        self.hits.borrow_mut().clear();
        let searching = !query.is_empty();
        self.nav_scroller.set_visible(!searching);
        self.results_scroller.set_visible(searching);
        if !searching {
            return;
        }
        let hits = posture_settings_kit::search::find(query);
        if hits.is_empty() {
            let none = posture_ui::ui::row(
                "",
                "No setting matches",
                posture_settings_kit::search::no_match_hint(query),
            );
            let row = gtk4::ListBoxRow::new();
            row.set_selectable(false);
            row.set_activatable(false);
            row.set_child(Some(&none.root));
            self.results.append(&row);
            return;
        }
        for hit in hits.iter().take(30) {
            // The pane first, as the sidebar names it; the row's path under
            // it.
            let (pane, rest) = hit
                .path
                .split_once(" › ")
                .unwrap_or((hit.path.as_str(), ""));
            let glyph = PANES
                .iter()
                .find(|p| p.title == pane)
                .map_or("", |p| p.glyph(Host::here()));
            // The setting's name first and its place second (design-system
            // §6.2 rule 5): "Night warmth" over "Appearance › Night light",
            // which a 220 px sidebar shows whole where the path cut it.
            let (place, name) = match hit.path.rsplit_once(" › ") {
                Some((place, name)) if !rest.is_empty() => (place, name),
                _ => ("Settings", pane),
            };
            let r = posture_ui::ui::row(glyph, name, place);
            posture_ui::ui::glyph::adopt(
                &r.icon,
                posture_ui::ui::Text::TitleSm,
                posture_ui::ui::Tone::Muted,
            );
            r.title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            r.root
                .set_tooltip_text(Some(&format!("{}\n{}", hit.path, hit.subtitle)));
            let row = gtk4::ListBoxRow::new();
            row.set_child(Some(&r.root));
            self.results.append(&row);
            self.hits.borrow_mut().push(hit.target.id());
        }
        if let Some(first) = self.results.row_at_index(0) {
            self.results.select_row(Some(&first));
        }
    }

    /// Open a search hit: its row, lit, or the Helm page it names.
    pub(super) fn open_hit(&self, row: &gtk4::ListBoxRow) {
        let Some(id) = usize::try_from(row.index())
            .ok()
            .and_then(|i| self.hits.borrow().get(i).cloned())
        else {
            return;
        };
        if id.starts_with(':') {
            if let Some(f) = self.on_page.borrow().as_ref() {
                f(&id);
            }
            return;
        }
        self.search.set_text("");
        self.reveal(&id);
    }
}

impl SettingsSection {
    /// Type `query` into the search, for the render harness.
    pub fn search_text(&self, query: &str) {
        self.search.set_text(query);
    }
}

impl SettingsSection {
    /// Put the keyboard in the search field.
    pub fn focus_search(&self) {
        self.search.grab_focus();
    }

    /// Clear the search, and say whether there was one: Esc clears a search
    /// before it closes settings.
    pub fn clear_search(&self) -> bool {
        let had = !self.search.text().is_empty();
        if had {
            self.search.set_text("");
        }
        had
    }
}
