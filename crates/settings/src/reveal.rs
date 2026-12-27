//! A row found by its group and name, scrolled to and lit.

use gtk4::prelude::*;

use super::SettingsSection;

impl SettingsSection {
    /// Open the pane a search result names, bring its row into view and
    /// light it up for a moment (`search.rs`). False when `id` names no
    /// row of the index.
    pub fn reveal(&self, id: &str) -> bool {
        let Some(posture_settings_kit::search::Target::Row(tab, group, title)) =
            posture_settings_kit::search::Target::from_id(id)
        else {
            return false;
        };
        self.show(tab);
        let Some(page) = self.stack.child_by_name(tab) else {
            return false;
        };
        match find_row(&page, group, title) {
            Some(row) => {
                reveal_when_laid_out(&row);
                true
            }
            None => {
                log::warn!("settings: no row {group} › {title} on the {tab} pane");
                false
            }
        }
    }
}

/// Every widget under `root`, depth first, `root` included.
pub(super) fn descendants(root: &gtk4::Widget) -> Vec<gtk4::Widget> {
    let mut out = vec![root.clone()];
    let mut i = 0;
    while i < out.len() {
        let mut child = out[i].first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            out.push(c);
        }
        i += 1;
    }
    out
}

/// The row a search entry names on a pane: inside the group whose overline
/// is `group` (anywhere on the page when no group has that name, as on
/// Displays, whose group is named after the selected output), the row
/// whose gutter label is `title`. An empty `title` is the group itself.
fn find_row(page: &gtk4::Widget, group: &str, title: &str) -> Option<gtk4::Widget> {
    find_row_in(page, group, title, true)
}

/// [`find_row`], and whether a row may be looked for on the whole page
/// when no group has that name. The marks may not: two groups of a pane
/// have rows of the same name (Dim after by day and at night), and the
/// page's first would be marked for the other's key.
pub(super) fn find_row_in(
    page: &gtk4::Widget,
    group: &str,
    title: &str,
    anywhere: bool,
) -> Option<gtk4::Widget> {
    let text_is = |w: &gtk4::Widget, text: &str| {
        w.downcast_ref::<gtk4::Label>()
            .is_some_and(|l| l.text().as_str() == text)
    };
    // An overline is written in capitals (`ui::overline`); the tables name
    // the group as it is written in the pane's code. Compared as written,
    // no group ever matched, and a row whose name two groups share was
    // found in whichever came first on the page.
    let group_box = descendants(page).into_iter().find(|w| {
        w.has_css_class("settings-group")
            && w.first_child().is_some_and(|o| {
                o.downcast_ref::<gtk4::Label>()
                    .is_some_and(|l| l.text().to_uppercase() == group.to_uppercase())
            })
    });
    if title.is_empty() {
        return group_box;
    }
    let scope = match group_box {
        Some(g) => g,
        None if anywhere => page.clone(),
        None => return None,
    };
    // The row is the label's nearest `settings-row` (a row with a
    // subtitle holds its label one box down, `posture_settings_kit::form::subtitle`), else its
    // parent (a list row on Displays).
    descendants(&scope)
        .into_iter()
        .find(|w| w.has_css_class("settings-row-label") && text_is(w, title))
        .and_then(|label| {
            let mut up = label.parent();
            while let Some(w) = up {
                if w.has_css_class("settings-row") {
                    return Some(w);
                }
                up = w.parent();
            }
            label.parent()
        })
}

/// Scroll `row` into the middle of the settings sheet's scroller and light
/// it, once it has a place on screen. The tab and the deck page were only
/// just switched, so the row is laid out a frame or two from now: the tick
/// callback waits for it, for at most a second of frames.
fn reveal_when_laid_out(row: &gtk4::Widget) {
    let frames = std::cell::Cell::new(0u32);
    row.add_tick_callback(move |row, _| {
        frames.set(frames.get() + 1);
        let laid_out = row.is_mapped() && row.height() > 0;
        if !laid_out && frames.get() < 60 {
            return glib::ControlFlow::Continue;
        }
        if laid_out {
            scroll_to(row);
            posture_ui::ui::highlight(row);
            // The keyboard follows the eye: Space or an arrow then works
            // the row that was asked for, not the search field.
            row.child_focus(gtk4::DirectionType::TabForward);
            // Moved by code, so GTK would not ring it; it was asked for
            // from the keyboard (Enter on a hit), so show where it is.
            if let Some(window) = row.root().and_downcast::<gtk4::Window>() {
                window.set_focus_visible(true);
            }
        }
        glib::ControlFlow::Break
    });
}

/// Centre `row` in the nearest scroller above it that scrolls vertically.
fn scroll_to(row: &gtk4::Widget) {
    let mut up = row.parent();
    while let Some(w) = up {
        if let Some(scroller) = w.downcast_ref::<gtk4::ScrolledWindow>()
            && scroller.vscrollbar_policy() != gtk4::PolicyType::Never
        {
            // The adjustment measures in the scrolled content's space, which
            // is the viewport's child when GTK wrapped one in.
            let content = scroller
                .child()
                .map(|c| match c.downcast_ref::<gtk4::Viewport>() {
                    Some(v) => v.child().unwrap_or(c.clone()),
                    None => c,
                });
            let Some(bounds) = content.and_then(|c| row.compute_bounds(&c)) else {
                return;
            };
            let adj = scroller.vadjustment();
            let middle =
                f64::from(bounds.y()) - (adj.page_size() - f64::from(bounds.height())) / 2.0;
            adj.set_value(middle.clamp(
                adj.lower(),
                (adj.upper() - adj.page_size()).max(adj.lower()),
            ));
            return;
        }
        up = w.parent();
    }
}
