//! Module segments: one icon on the instrument track for each module this
//! computer describes (`posture_modules`). A click opens its page.
//!
//! The icon says which module it is and stays the same. A small mark after it
//! gives each status its own shape, and the tone comes on top
//! (`posture_widgets::module::look`). An idle module has no icon, unless its
//! description keeps it.

use std::rc::Rc;

use gtk4::prelude::*;

use posture_modules::Live;
use posture_ui::ui;
use posture_widgets::module;

/// Opens the panel on the page a prefix names.
pub type OpenPage = Rc<dyn Fn(&str)>;

pub fn build(live: &Rc<Live>, open_page: &OpenPage) -> gtk4::Button {
    let icon = gtk4::Label::new(Some(live.module.icon));
    let mark = gtk4::Label::new(None);
    let face = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    face.set_halign(gtk4::Align::Center);
    face.append(&icon);
    face.append(&mark);
    let segment = gtk4::Button::builder()
        .child(&face)
        .css_classes(["bar-seg"])
        .has_tooltip(true)
        .build();
    ui::segment::adopt(&segment, false);

    let render = {
        // Weak: the service outlives a bar whose output is unplugged.
        let (live, segment) = (live.clone(), segment.downgrade());
        let (icon, mark) = (icon.downgrade(), mark.downgrade());
        move || {
            let (Some(segment), Some(icon), Some(mark)) =
                (segment.upgrade(), icon.upgrade(), mark.upgrade())
            else {
                return;
            };
            segment.set_visible(live.in_bar());
            let (tone, shape) = module::look(live.state().status);
            ui::set_tone(&icon, tone);
            ui::set_tone(&mark, tone);
            mark.set_label(shape);
            mark.set_visible(!shape.is_empty());
        }
    };
    render();
    let render = Rc::new(render);
    {
        let render = render.clone();
        live.state_changes().watch(&segment, move |_| render());
    }
    posture_model::store::watch(&segment, move |_| render());
    {
        let live = live.clone();
        segment.connect_query_tooltip(move |_, _, _, _, tip| {
            tip.set_text(Some(&module::tooltip(&live)));
            true
        });
    }
    let (open, prefix) = (open_page.clone(), live.module.prefixes[0]);
    segment.connect_clicked(move |_| open(prefix));
    segment
}

#[cfg(test)]
mod tests {
    use gtk4::prelude::*;

    #[test]
    fn a_dropped_segment_is_freed() {
        posture_ui::gtk_test::run("module segment freed", || {
            let module = posture_modules::parse(
                "m",
                r#"{"version": 1, "id": "m", "title": "M", "state": {"file": "/nonexistent/m"}}"#,
            );
            let modules = posture_modules::Modules::start(Box::leak(Box::new([module.unwrap()])));
            let live = modules.iter().next().unwrap();
            let before = live.state_changes().len();
            let open: super::OpenPage = std::rc::Rc::new(|_| {});
            let segment = super::build(live, &open);
            assert!(segment.is_visible(), "unknown is a state, and shows");
            posture_ui::gtk_test::assert_freed("module segment", segment);
            assert_eq!(live.state_changes().len(), before);
        });
    }
}
