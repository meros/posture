//! The list of panes at the side, and the scrollers.

use gtk4::prelude::*;

use posture_host::Host;

use super::table::{Group, Pane};

/// A group's heading in the sidebar: not selectable, not a stop for the
/// keyboard.
pub(super) fn group_header(group: Group) -> gtk4::ListBoxRow {
    let row = gtk4::ListBoxRow::new();
    row.set_selectable(false);
    row.set_activatable(false);
    row.set_focusable(false);
    let label = posture_ui::ui::overline(group.title(), posture_ui::ui::Tone::Muted);
    label.set_halign(gtk4::Align::Start);
    label.add_css_class("settings-nav-group");
    row.set_child(Some(&label));
    row
}

/// A pane's row in the sidebar: its glyph and its title.
pub(super) fn nav_row(pane: &Pane) -> gtk4::ListBoxRow {
    let r = posture_ui::ui::row(pane.glyph(Host::here()), pane.title, "");
    posture_ui::ui::glyph::adopt(
        &r.icon,
        posture_ui::ui::Text::TitleSm,
        posture_ui::ui::Tone::Muted,
    );
    let row = gtk4::ListBoxRow::new();
    row.set_child(Some(&r.root));
    row
}

pub(super) fn sidebar_scroller(list: &gtk4::ListBox) -> gtk4::ScrolledWindow {
    gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .vexpand(true)
        .child(list)
        .build()
}

/// Keep the scrollbar's width beside a pane that does not scroll, so the
/// right edge of every pane is at one x. The scrollbar is classic, not
/// overlay (`theme::load_css`), so it takes its width from the pane only
/// when there is something to scroll, and a short pane's controls stood
/// further right than a long one's.
pub(super) fn keep_gutter(scroller: &gtk4::ScrolledWindow, content: &gtk4::Stack) {
    // Both held weakly: the scrollbar holds the adjustment this handler
    // sits on, so a strong one would keep the scrollbar, and the pane
    // with it, alive for good.
    let bar = scroller.vscrollbar().downgrade();
    let content = content.downgrade();
    scroller.vadjustment().connect_changed(move |adj| {
        let (Some(bar), Some(content)) = (bar.upgrade(), content.upgrade()) else {
            return;
        };
        // A scrollbar its scroller has let go of is being torn down
        // (`Surface::teardown`): the adjustment outlives it by a moment,
        // and a disposed scrollbar has no range to measure.
        if bar.parent().is_none() {
            return;
        }
        let scrolls = adj.upper() > adj.page_size() + 0.5;
        let gutter = if scrolls {
            0
        } else {
            bar.measure(gtk4::Orientation::Horizontal, -1).1
        };
        if content.margin_end() != gutter {
            content.set_margin_end(gutter);
        }
    });
}

/// The first row of `list` the keyboard can land on.
pub(super) fn first_selectable(list: &gtk4::ListBox) -> Option<gtk4::ListBoxRow> {
    let mut i = 0;
    while let Some(row) = list.row_at_index(i) {
        if row.is_selectable() {
            return Some(row);
        }
        i += 1;
    }
    None
}
