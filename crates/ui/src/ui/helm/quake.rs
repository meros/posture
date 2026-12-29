//! The command card (`>`): a card that hangs from the top of the screen, as
//! wide as it, at most 40 % of its height, with round corners at its foot
//! only (`Card::FlushTop`).
//!
//! The field docks into its header. Below it stands either a list, of what
//! can complete the line or of earlier commands, or what a command that runs
//! here writes. A line of keys is at its foot.

use gtk4::accessible::{Property, State};
use gtk4::pango;
use gtk4::prelude::*;

use super::search_sheet::{HintLine, MedallionTone, hint_line, search_list, search_medallion};
use super::viewfinder::alt_keycap;
use crate::ui::card::{self, Card};
use crate::ui::class::swap;
use crate::ui::text::{Text, Tone, text};
use crate::ui::{hbox, row, set_instant, set_selected, vbox};

/// How the command that runs here is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuakeStatus {
    /// None has run for this line: nothing is said.
    Idle,
    Running,
    Success,
    Failed,
    Stopped,
}

const STATUS_CLASSES: [&str; 4] = ["running", "ok", "failed", "stopped"];

#[derive(Clone)]
pub struct QuakeCurtainCard {
    pub root: gtk4::Box,
    /// The rows ([`quake_row`]).
    pub list: gtk4::Box,
    pub list_scroller: gtk4::ScrolledWindow,
    list_pane: gtk4::Overlay,
    note: gtk4::Label,
    pub output: gtk4::ScrolledWindow,
    pub buffer: gtk4::TextBuffer,
    pub stderr_tag: gtk4::TextTag,
    pub meta_tag: gtk4::TextTag,
    pub status_badge: gtk4::Label,
    pub keys: HintLine,
}

/// One row of the list. It is filled again for another line, not built again.
#[derive(Clone)]
pub struct QuakeRow {
    pub root: gtk4::Box,
    icon: gtk4::Label,
    title: gtk4::Label,
    note: gtk4::Label,
}

pub fn quake_curtain() -> QuakeCurtainCard {
    let root = vbox(0);
    root.set_widget_name("quake-curtain");
    card::adopt(&root, Card::FlushTop);
    root.add_css_class("ui-quake");
    root.set_overflow(gtk4::Overflow::Hidden);

    // The field stands here, over the card.
    let header_band = hbox(0);
    header_band.add_css_class("ui-quake-header");
    header_band.set_hexpand(true);

    let body = vbox(2);
    body.add_css_class("ui-quake-body");
    body.set_hexpand(true);
    body.set_vexpand(true);

    let list = vbox(1);
    list.set_halign(gtk4::Align::Start);
    list.set_accessible_role(gtk4::AccessibleRole::ListBox);
    list.update_property(&[Property::Label("Suggestions")]);
    let list_scroller = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::External)
        .vexpand(true)
        .child(&list)
        .build();
    let list_pane = search_list(&list_scroller);
    list_pane.set_vexpand(true);

    let note = text("", Text::Body, Tone::Faint);
    note.set_xalign(0.5);
    note.set_vexpand(true);
    note.set_valign(gtk4::Align::Center);
    note.set_visible(false);

    let buffer = gtk4::TextBuffer::new(None);
    let stderr_tag = buffer
        .create_tag(Some("stderr"), &[])
        .expect("create stderr text tag");
    let meta_tag = buffer
        .create_tag(Some("meta"), &[])
        .expect("create meta text tag");
    let text_view = gtk4::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(gtk4::WrapMode::None)
        .can_focus(false)
        .hexpand(true)
        .vexpand(true)
        .build();
    text_view.add_css_class("ui-quake-view");
    text_view.update_property(&[Property::Label("Output")]);
    let output = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .min_content_height(0)
        .child(&text_view)
        .build();
    output.add_css_class("ui-quake-scroll");
    output.set_visible(false);

    let status_badge = gtk4::Label::new(None);
    status_badge.add_css_class("ui-quake-status");
    status_badge.set_valign(gtk4::Align::Center);
    status_badge.set_visible(false);
    let keys = hint_line();
    keys.root.append(&status_badge);

    body.append(&list_pane);
    body.append(&note);
    body.append(&output);
    body.append(&keys.root);
    root.append(&header_band);
    root.append(&body);

    let card = QuakeCurtainCard {
        root,
        list,
        list_scroller,
        list_pane,
        note,
        output,
        buffer,
        stderr_tag,
        meta_tag,
        status_badge,
        keys,
    };
    refresh_quake_tag_colors(&card);
    card
}

/// Give the output's colours the values of the theme that is shown.
pub fn refresh_quake_tag_colors(card: &QuakeCurtainCard) {
    let inputs = crate::theme::shown();
    let paint = crate::theme::paint();
    card.stderr_tag
        .set_foreground(Some(&paint.status.danger.css()));
    let s = posture_tokens::scales(inputs);
    card.meta_tag.set_foreground(Some(&s.neutral[10].css()));
}

/// Say `label` of the command that runs here.
pub fn set_quake_status(card: &QuakeCurtainCard, status: QuakeStatus, label: &str) {
    if card.status_badge.label() != label {
        card.status_badge.set_label(label);
    }
    let class = match status {
        QuakeStatus::Idle => None,
        QuakeStatus::Running => Some("running"),
        QuakeStatus::Success => Some("ok"),
        QuakeStatus::Failed => Some("failed"),
        QuakeStatus::Stopped => Some("stopped"),
    };
    swap(&card.status_badge, STATUS_CLASSES, class);
    card.status_badge.set_visible(class.is_some());
}

/// Show what a command writes, or the list again.
pub fn show_quake_output(card: &QuakeCurtainCard, output: bool) {
    card.output.set_visible(output);
    card.list_pane.set_visible(!output);
    if output {
        card.note.set_visible(false);
    }
}

/// A line of text in the place of an empty list; None for the list.
pub fn set_quake_note(card: &QuakeCurtainCard, note: Option<&str>) {
    if let Some(note) = note {
        card.note.set_label(note);
    }
    card.note.set_visible(note.is_some());
    card.list_pane.set_visible(note.is_none());
}

/// A row of the list, the `number`th, for [`set_quake_row`] to fill.
pub fn quake_row(number: usize) -> QuakeRow {
    let r = row("", "", "");
    set_instant(&r.root, true);
    r.root.set_accessible_role(gtk4::AccessibleRole::Option);
    r.root.set_cursor_from_name(Some("pointer"));
    let icon = gtk4::Label::new(None);
    r.root
        .prepend(&search_medallion(&icon, MedallionTone::Neutral, false));
    let note = text("", Text::Caption, Tone::Faint);
    note.set_ellipsize(pango::EllipsizeMode::End);
    r.end.append(&note);
    if number <= 9 {
        r.end.append(&alt_keycap(number));
    }
    QuakeRow {
        root: r.root,
        icon,
        title: r.title,
        note,
    }
}

/// Fill `row`: its glyph, its name with the first `typed` characters marked,
/// what kind of thing it is, for a screen reader, and a note at its end.
pub fn set_quake_row(row: &QuakeRow, icon: &str, name: &str, typed: usize, kind: &str, note: &str) {
    row.icon.set_label(icon);
    row.title.set_label(name);
    let marked = name
        .char_indices()
        .nth(typed)
        .map_or(name.len(), |(at, _)| at);
    let attrs = pango::AttrList::new();
    if marked > 0 {
        let mut heavy = pango::AttrInt::new_weight(pango::Weight::Bold);
        heavy.set_start_index(0);
        heavy.set_end_index(marked as u32);
        attrs.insert(heavy);
    }
    row.title.set_attributes(Some(&attrs));
    row.note.set_label(note);
    row.note.set_visible(!note.is_empty());
    let mut label = format!("{name}, {kind}");
    if !note.is_empty() {
        label = format!("{label}, {note}");
    }
    row.root.update_property(&[Property::Label(&label)]);
}

/// Mark the row that Enter takes.
pub fn set_quake_row_chosen(row: &QuakeRow, chosen: bool) {
    set_selected(&row.root, chosen);
    row.root.update_state(&[State::Selected(Some(chosen))]);
}
