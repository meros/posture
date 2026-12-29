//! What the compositor says about a command, on the same card as the volume.
//!
//! Poise tells a panel in a few words what a command did when the screen may
//! not show it (its event `poise_news`): another layout for a workspace, or
//! why a key did nothing. It brings the words, so one it learns later needs
//! nothing here; a topic that has a drawing gets it from [`Drawing`]. On sway,
//! and on a Poise without the event, nobody subscribes and nothing shows.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use posture_base_core::sway::features;
use posture_base_core::sway::ipc::{PoiseNews, PoiseWatch, SwayService, watch_news};
use posture_ui::ui::{Tone, icons};

use crate::drawing::Drawing;
use crate::{Mark, Osd, OsdDisplay, Showing};

/// The name in Poise's list of features.
const FEATURE: &str = "news_event";

/// The setting for all that is neither a level nor a lock key.
pub(crate) fn wanted() -> bool {
    posture_model::store::with(|s| s.bar().osd_messages)
}

/// Whether `news` is worth a card. A program that runs a command reads the
/// answer itself, so it needs none for one that did nothing.
fn shows(news: &PoiseNews, fullscreen: bool) -> bool {
    news.visible && !fullscreen && (news.done || news.by_binding)
}

fn display(news: &PoiseNews) -> OsdDisplay {
    let drawing = news.layout.as_deref().and_then(Drawing::named);
    OsdDisplay::Indicator {
        mark: drawing.map_or_else(|| Mark::Glyph(icons::NEWS.into()), Mark::Layout),
        label: news.text.clone(),
        tone: if news.done { Tone::Fg } else { Tone::Muted },
    }
}

impl Osd {
    /// Follow what the compositor says, if it says it. It is asked now and
    /// after every reload, when it can be another build.
    pub fn follow_news(&self, sway: &Rc<SwayService>) {
        let watch: Rc<RefCell<Option<PoiseWatch>>> = Rc::default();
        let last = Cell::new(None);
        let (osd, service) = (self.clone(), sway.clone());
        let meet = move || {
            let reloads = service.snapshot().reloads;
            if last.replace(Some(reloads)) == Some(reloads) {
                return;
            }
            let (osd, service, watch) = (osd.clone(), service.clone(), watch.clone());
            features::ask(move |answer| {
                let tells = answer.is_some_and(|features| features.has(FEATURE));
                let new = tells.then(|| {
                    watch_news(move |news| {
                        let sway = service.snapshot();
                        osd.news(&news, sway.fullscreen_on_focused_output);
                    })
                });
                watch.replace(new.flatten());
            });
        };
        meet();
        // As long as the panel.
        sway.changes().forever(meet);
    }

    /// Show `news` on its screen, in place of what the card says now.
    fn news(&self, news: &PoiseNews, fullscreen: bool) {
        let shows = wanted() && shows(news, fullscreen);
        log::debug!("osd: news {:?}, shown: {shows}", news.text);
        if !shows {
            return;
        }
        self.showing.set(Showing::Other);
        self.show_on(&display(news), Some(news.output.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(text: &str, layout: Option<&str>) -> PoiseNews {
        PoiseNews {
            text: text.into(),
            done: true,
            by_binding: true,
            output: "DP-1".into(),
            visible: true,
            layout: layout.map(str::to_string),
        }
    }

    #[test]
    fn a_change_you_see_shows_whoever_made_it() {
        let mut one = news("Dwindle", Some("dwindle"));
        assert!(shows(&one, false));
        assert!(!shows(&one, true), "not over a fullscreen window");
        one.by_binding = false;
        assert!(shows(&one, false));
        one.visible = false;
        assert!(!shows(&one, false), "a workspace that does not show");
    }

    #[test]
    fn a_command_without_effect_shows_for_a_key_only() {
        let mut one = news("No tabs in Dwindle", Some("dwindle"));
        one.done = false;
        assert!(shows(&one, false));
        one.by_binding = false;
        assert!(!shows(&one, false));
    }

    #[test]
    fn the_card_has_the_drawing_and_the_words() {
        let drawn = |news: &PoiseNews| match display(news) {
            OsdDisplay::Indicator { mark, label, tone } => {
                let drawing = match mark {
                    Mark::Layout(drawing) => Some(drawing),
                    Mark::Glyph(_) => None,
                };
                (drawing, label, tone)
            }
            OsdDisplay::Bar { .. } => panic!("no level"),
        };
        let (drawing, label, tone) = drawn(&news("Tabbed", Some("tabbed")));
        assert_eq!(drawing, Some(Drawing::Tabbed));
        assert_eq!((label.as_str(), tone), ("Tabbed", Tone::Fg));

        let mut quiet = news("Nothing to zoom", None);
        quiet.done = false;
        let (drawing, label, tone) = drawn(&quiet);
        assert_eq!(drawing, None, "a topic of tomorrow");
        assert_eq!((label.as_str(), tone), ("Nothing to zoom", Tone::Muted));
        assert_eq!(drawn(&news("Spiral", Some("spiral"))).0, None);
    }
}
