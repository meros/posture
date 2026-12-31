pub mod audio;
pub mod bluetooth;
pub mod brightness;
pub mod clipboard;
pub mod display;
pub mod media;
pub mod module;
pub mod network;
pub mod nixos;
pub mod notifications;
pub mod power;
pub mod rename;
pub mod tiles;
pub mod users;

/// Where controls stand that both the launcher and the settings show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// One column: each part has its name over it, and only what is done now
    /// is offered.
    Launcher,
    /// Each part in a group that has its name.
    Settings,
}

/// A page's default: the widget that takes focus, and what
/// Enter does there when the page was typed, if anything.
pub type PageDefault = (gtk4::Widget, Option<std::rc::Rc<dyn Fn()>>);

/// A Helm tile's status line, told the text and the on state on each draw.
pub type TileStatus = std::cell::RefCell<Option<Box<dyn Fn(&str, Option<bool>)>>>;
