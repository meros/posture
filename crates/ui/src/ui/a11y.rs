//! What a screen reader says about a control: its name, what explains it,
//! and its value in words.
//!
//! A row is a name and a control side by side, and nothing but these says
//! that they belong together. The form's rows (`posture_settings_kit::form`),
//! [`super::field()`] and [`super::switch_row`] do it by themselves; a row
//! built by hand calls [`label`] (words on the screen) or [`name`] (words
//! that are nowhere on it), and [`describe`] for the line under the name.
//! A slider also says its value: [`say_value`].
//!
//! [`nameless`] is the rule: a test that walks a page with it fails for each
//! control that can have the focus and has no name.

use gtk4::accessible::{Property, Relation};
use gtk4::prelude::*;

/// `control` is called what the label `by` says. A dropdown says what is
/// picked after it, as the row reads.
pub fn label(control: &impl IsA<gtk4::Widget>, by: &gtk4::Label) {
    let control = control.as_ref();
    match dropdown_button(control) {
        // The button inside has the focus, and GTK names it after the value.
        Some((button, value)) => {
            for w in [control, &button] {
                w.update_relation(&[Relation::LabelledBy(&[
                    by.upcast_ref::<gtk4::Accessible>(),
                    value.upcast_ref(),
                ])]);
            }
        }
        // Words that can be selected (a kernel version) are read after it.
        None if control.is::<gtk4::Label>() => {
            let both = [by.upcast_ref::<gtk4::Accessible>(), control.upcast_ref()];
            control.update_relation(&[Relation::LabelledBy(&both)]);
        }
        None => control.update_relation(&[Relation::LabelledBy(&[by.upcast_ref()])]),
    }
}

/// `control` is called `words`, which are not on the screen beside it. Not
/// for a dropdown, whose value would go unsaid: give that a [`label`].
pub fn name(control: &impl IsA<gtk4::Widget>, words: &str) {
    debug_assert!(says_something(words), "a name has words: {words:?}");
    debug_assert!(!control.is::<gtk4::DropDown>(), "give a dropdown a label");
    control.as_ref().update_property(&[Property::Label(words)]);
}

/// The label `by` explains `control`: the line under a row's name.
pub fn describe(control: &impl IsA<gtk4::Widget>, by: &gtk4::Label) {
    let control = control.as_ref();
    let by = Relation::DescribedBy(&[by.upcast_ref()]);
    focus_of(control).update_relation(&[by]);
}

/// `words` explain `control`, and are not on the screen beside it (a
/// tooltip on the row).
pub fn describe_in_words(control: &impl IsA<gtk4::Widget>, words: &str) {
    if !words.is_empty() {
        focus_of(control.as_ref()).update_property(&[Property::Description(words)]);
    }
}

/// `scale` says its value as `show` writes it, with the unit in words, now
/// and after each change.
pub fn say_value(scale: &gtk4::Scale, show: impl Fn(f64) -> String + 'static) {
    let say = move |s: &gtk4::Scale| {
        let words = in_words(&show(s.value()));
        s.update_property(&[Property::ValueText(&words)]);
    };
    say(scale);
    scale.connect_value_changed(say);
}

/// A value as it stands beside a slider ("3500 K"), as it is spoken
/// ("3500 kelvin").
pub fn in_words(value: &str) -> String {
    // The longer unit first where one ends with another.
    const UNITS: [(&str, &str, &str); 9] = [
        (" ms", "millisecond", "milliseconds"),
        (" min", "minute", "minutes"),
        (" px", "pixel", "pixels"),
        ("/s", "per second", "per second"),
        (" s", "second", "seconds"),
        (" K", "kelvin", "kelvin"),
        ("%", "percent", "percent"),
        ("°", "degree", "degrees"),
        ("×", "times", "times"),
    ];
    for (unit, one, many) in UNITS {
        let Some(at) = value.find(unit) else {
            continue;
        };
        let (number, rest) = (value[..at].trim_end(), &value[at + unit.len()..]);
        // A unit after its number, and not the start of a longer word.
        if number.ends_with(|c: char| c.is_ascii_digit())
            && (rest.is_empty() || rest.starts_with(' '))
        {
            let unit = if number == "1" { one } else { many };
            return format!("{number} {unit}{rest}");
        }
    }
    value.to_string()
}

/// What can have the focus in `root`'s tree, `root` included: a control
/// that GTK makes of several widgets (an entry, a dropdown) once. A scroller
/// takes the focus only to scroll, and is not a control.
pub fn controls(root: &impl IsA<gtk4::Widget>) -> Vec<gtk4::Widget> {
    fn walk(w: &gtk4::Widget, out: &mut Vec<gtk4::Widget>) {
        let whole = w.is::<gtk4::Editable>() || w.is::<gtk4::DropDown>() || w.is::<gtk4::Scale>();
        if whole {
            if focus_of(w).is_focusable() || text_can_focus(w) {
                out.push(w.clone());
            }
            return;
        }
        if w.is_focusable() && !w.is::<gtk4::ScrolledWindow>() {
            out.push(w.clone());
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            walk(&c, out);
            child = c.next_sibling();
        }
    }
    let mut out = Vec::new();
    walk(root.as_ref(), &mut out);
    out
}

/// An entry's focus is in the text inside it.
fn text_can_focus(w: &gtk4::Widget) -> bool {
    w.downcast_ref::<gtk4::Editable>()
        .and_then(|e| e.delegate())
        .is_some_and(|text| text.is_focusable())
}

/// The [`controls`] of `root` that a screen reader has no name for, each as
/// its type, its classes and where it is.
pub fn nameless(root: &impl IsA<gtk4::Widget>) -> Vec<String> {
    controls(root)
        .iter()
        .filter(|w| !has_name(w))
        .map(|w| {
            let mut near = w.parent();
            let words = loop {
                match near {
                    Some(p) => match words_in(&p) {
                        Some(words) => break format!("near {words:?}"),
                        None => near = p.parent(),
                    },
                    None => break "with no words around it".to_string(),
                }
            };
            let tooltip = w
                .tooltip_text()
                .map_or(String::new(), |t| format!(", tooltip {t:?}"));
            let classes = w.css_classes().join(".");
            format!("{} .{classes}{tooltip}, {words}", w.type_().name())
        })
        .collect()
}

fn has_name(w: &gtk4::Widget) -> bool {
    let labelled = |w: &gtk4::Widget| {
        gtk4::test_accessible_has_relation(w, gtk4::AccessibleRelation::LabelledBy)
    };
    if let Some((button, _)) = dropdown_button(w) {
        // GTK gives the dropdown itself a relation, to its value.
        return labelled(&button);
    }
    // Words that can be selected.
    if w.is::<gtk4::Label>() {
        return true;
    }
    // A button's own words, or a list row's.
    if w.is::<gtk4::Button>() || w.is::<gtk4::ListBoxRow>() || w.is::<gtk4::FlowBoxChild>() {
        // GTK counts a glyph as words, so a button that shows only one has a
        // name only when it has a tooltip, which `ui::Face` makes the name.
        let glyph = w
            .downcast_ref::<gtk4::Button>()
            .and_then(|b| b.label())
            .is_some_and(|l| !says_something(&l));
        return words_in(w).is_some()
            || (gtk4::test_accessible_has_property(w, gtk4::AccessibleProperty::Label)
                && !(glyph && w.tooltip_text().is_none()));
    }
    gtk4::test_accessible_has_property(w, gtk4::AccessibleProperty::Label) || labelled(w)
}

/// The first words that `w` shows.
fn words_in(w: &gtk4::Widget) -> Option<String> {
    if let Some(l) = w.downcast_ref::<gtk4::Label>() {
        return Some(l.text().to_string()).filter(|t| says_something(t));
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if let Some(words) = words_in(&c) {
            return Some(words);
        }
        child = c.next_sibling();
    }
    None
}

/// Whether `text` holds a letter or a digit, and not only glyphs of the icon
/// font, which are in the private use areas.
fn says_something(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

/// A dropdown's button, which has the focus for it, and the box in the
/// button that shows what is picked.
fn dropdown_button(w: &gtk4::Widget) -> Option<(gtk4::Widget, gtk4::Widget)> {
    let button = w.downcast_ref::<gtk4::DropDown>()?.first_child()?;
    let value = button.first_child()?.first_child()?;
    Some((button, value))
}

/// The widget that has the focus when `control` has.
fn focus_of(control: &gtk4::Widget) -> gtk4::Widget {
    dropdown_button(control).map_or_else(|| control.clone(), |(button, _)| button)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui;

    #[test]
    fn a_control_without_a_name_is_found() {
        crate::gtk_test::run("nameless controls", || {
            let root = ui::vbox(0);
            let words = gtk4::Label::new(Some("Lock after"));
            root.append(&words);
            let (switch, entry) = (ui::switch(), gtk4::Entry::new());
            let dropdown = ui::dropdown(&["Never", "1 min"]);
            let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 1.0, 0.1);
            let glyph = gtk4::Button::with_label("\u{f0349}");
            for w in [
                switch.upcast_ref::<gtk4::Widget>(),
                entry.upcast_ref(),
                dropdown.upcast_ref(),
                scale.upcast_ref(),
                glyph.upcast_ref(),
            ] {
                root.append(w);
                assert_eq!(nameless(&root).len(), 1, "{:?}", nameless(&root));
                assert!(nameless(&root)[0].contains("Lock after"));
                if w.is::<gtk4::Button>() {
                    w.set_tooltip_text(Some("Refresh"));
                    name(w, "Refresh");
                } else {
                    label(w, &words);
                }
                assert_eq!(nameless(&root), Vec::<String>::new());
            }
            root.append(&ui::button("Words", ui::Kind::Secondary));
            assert_eq!(nameless(&root), Vec::<String>::new());
            assert_eq!(controls(&root).len(), 6);
        });
    }

    #[test]
    fn a_value_is_spoken_with_its_unit() {
        for (shown, spoken) in [
            ("3500 K", "3500 kelvin"),
            ("15 min", "15 minutes"),
            ("1 min", "1 minute"),
            ("250 ms", "250 milliseconds"),
            ("30 s", "30 seconds"),
            ("40/s", "40 per second"),
            ("80%", "80 percent"),
            ("+0.25", "+0.25"),
            ("70 %", "70 percent"),
            ("40 min later", "40 minutes later"),
            ("4 KB", "4 KB"),
            ("Never", "Never"),
            ("Muted", "Muted"),
        ] {
            assert_eq!(in_words(shown), spoken);
        }
    }
}
