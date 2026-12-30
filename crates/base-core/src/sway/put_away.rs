//! The windows in the scratchpad: which there are, where each one is, and
//! what a press on its mark in the bar does.
//!
//! A window stays in the scratchpad while it is shown from there, and leaves
//! it when it is tiled or closed. So the list holds windows that are out of
//! sight and windows that are on a screen, and a mark keeps its place while
//! its window comes and goes.
//!
//! What a press does follows from one question: can you see the window? If
//! you can, it goes away. If you cannot, it comes to you.
//!
//! No GTK here, so all of it is unit tests.

use std::collections::HashMap;

use swayipc::{Node, NodeType, ScratchpadState};

use super::ipc::WorkspaceInfo;

/// The compositor's own name for the workspace that holds the hidden ones.
pub const WORKSPACE: &str = "__i3_scratch";

/// One window of the scratchpad, or one container of several that were put
/// away together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PutAway {
    /// The container that was put away. It names the entry, and it is the
    /// same however the focus moves inside it.
    pub con_id: i64,
    /// The window that stands for it: the one used last. Commands go to this
    /// one, and both sway and Poise take them for the whole container.
    pub window: i64,
    /// `app_id`, or the X11 class, for the icon.
    pub app: String,
    pub title: String,
    /// `foreign_toplevel_identifier`, which a live picture is found by.
    pub identifier: Option<String>,
    pub size: (i32, i32),
    /// The process it is of, when no window outside of the entry is of the
    /// same one: then what that process plays is this entry's.
    pub pid: Option<i32>,
    /// How many windows are in it.
    pub windows: usize,
    /// One of them asks for attention. Sway marks no workspace for a window
    /// that is hidden here, so this is the only place that says it.
    pub urgent: bool,
    pub place: Place,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// In the scratchpad, out of sight.
    Hidden,
    /// On a workspace that no screen shows now.
    Elsewhere,
    /// On a screen, under another window.
    Covered { workspace: String },
    /// On a screen, where you can see it.
    InSight,
}

/// What a press on a window's mark does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Show,
    Raise,
    PutAway,
}

impl PutAway {
    pub fn in_sight(&self) -> bool {
        self.place == Place::InSight
    }

    pub fn press(&self) -> Press {
        match self.place {
            Place::Hidden | Place::Elsewhere => Press::Show,
            Place::Covered { .. } => Press::Raise,
            Place::InSight => Press::PutAway,
        }
    }

    /// The command for [`Self::press`]. `output` is the screen whose bar was
    /// pressed: a window comes to the workspace with the focus, so that
    /// screen gets the focus first.
    pub fn press_command(&self, output: Option<&str>) -> String {
        match &self.place {
            Place::Hidden | Place::Elsewhere => self.show_command(output),
            Place::Covered { .. } => format!("[con_id={}] focus", self.window),
            Place::InSight => format!("[con_id={}] move scratchpad", self.window),
        }
    }

    /// Bring it to the workspace on `output`. Not for one that is there
    /// already: `scratchpad show` hides that.
    fn show_command(&self, output: Option<&str>) -> String {
        let show = format!("[con_id={}] scratchpad show", self.window);
        match output.filter(|name| !name.contains(['"', '\\'])) {
            Some(output) => format!("focus output \"{output}\"; {show}"),
            None => show,
        }
    }

    /// The command that brings it before you, wherever it is. Unlike
    /// [`Self::press_command`] it never puts the window away.
    pub fn bring_command(&self, output: Option<&str>) -> String {
        match self.place {
            Place::Hidden | Place::Elsewhere => self.show_command(output),
            Place::Covered { .. } | Place::InSight => format!("[con_id={}] focus", self.window),
        }
    }

    /// Bring it out of the scratchpad for good, among the tiles.
    pub fn tile_command(&self, output: Option<&str>) -> String {
        let tile = format!("[con_id={}] floating disable", self.window);
        match self.place {
            Place::Hidden | Place::Elsewhere => format!("{}; {tile}", self.show_command(output)),
            Place::Covered { .. } | Place::InSight => tile,
        }
    }

    pub fn close_command(&self) -> String {
        format!("[con_id={}] kill", self.window)
    }
}

/// The scratchpad's windows, in tree order.
pub(super) fn read(root: &Node, workspaces: &[WorkspaceInfo]) -> Vec<PutAway> {
    let mut found = Vec::new();
    let mut of_process: HashMap<i32, usize> = HashMap::new();
    super::tree::for_each(root, |node, _| {
        if let Some(pid) = node.pid.filter(|_| node.nodes.is_empty()) {
            *of_process.entry(pid).or_default() += 1;
        }
    });
    let alone = |node: &Node, pid: i32| of_process.get(&pid) == Some(&with_pid(node, pid));
    for output in &root.nodes {
        for ws in &output.nodes {
            if ws.node_type != NodeType::Workspace {
                continue;
            }
            let name = ws.name.as_deref().unwrap_or_default();
            let hidden = name == WORKSPACE;
            let shows = workspaces.iter().any(|w| w.visible && w.name == name);
            for (at, node) in ws.floating_nodes.iter().enumerate() {
                let member = !matches!(node.scratchpad_state, None | Some(ScratchpadState::None));
                if !(hidden || member) {
                    continue;
                }
                let place = if hidden {
                    Place::Hidden
                } else if !shows {
                    Place::Elsewhere
                } else if is_covered(ws, at) {
                    Place::Covered {
                        workspace: name.to_string(),
                    }
                } else {
                    Place::InSight
                };
                found.extend(entry(node, place, &alone));
            }
        }
    }
    found
}

/// Whether another window lies over the floating window `at`: one above it
/// that overlaps it, or one that fills the screen.
fn is_covered(ws: &Node, at: usize) -> bool {
    let node = &ws.floating_nodes[at];
    if holds(node, &|n| n.focused) || fills(node) {
        return false;
    }
    let above = &ws.floating_nodes[at + 1..];
    above.iter().any(|n| overlap(&n.rect, &node.rect))
        || ws.nodes.iter().chain(&ws.floating_nodes).any(fills)
}

fn fills(node: &Node) -> bool {
    holds(node, &|n| n.fullscreen_mode.unwrap_or(0) != 0)
}

fn overlap(a: &swayipc::Rect, b: &swayipc::Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// Whether `node` or anything in it is `what`.
fn holds(node: &Node, what: &impl Fn(&Node) -> bool) -> bool {
    what(node) || node.nodes.iter().any(|n| holds(n, what))
}

fn entry(node: &Node, place: Place, alone: &impl Fn(&Node, i32) -> bool) -> Option<PutAway> {
    let front = front(node)?;
    let props = front.window_properties.as_ref();
    Some(PutAway {
        con_id: node.id,
        window: front.id,
        app: front
            .app_id
            .clone()
            .or_else(|| props.and_then(|p| p.class.clone()))
            .unwrap_or_default(),
        title: front.name.clone().unwrap_or_default(),
        identifier: front.foreign_toplevel_identifier.clone(),
        size: (front.window_rect.width, front.window_rect.height),
        pid: front.pid.filter(|pid| alone(node, *pid)),
        windows: leaves(node),
        urgent: holds(node, &|n| n.urgent),
        place,
    })
}

/// The window used last in `node`, which is `node` itself for a window.
fn front(node: &Node) -> Option<&Node> {
    if node.nodes.is_empty() {
        let view = node.pid.is_some() || node.app_id.is_some() || node.window_properties.is_some();
        return view.then_some(node);
    }
    (node.focus.iter())
        .find_map(|id| node.nodes.iter().find(|n| n.id == *id))
        .or_else(|| node.nodes.first())
        .and_then(front)
}

fn leaves(node: &Node) -> usize {
    if node.nodes.is_empty() {
        1
    } else {
        node.nodes.iter().map(leaves).sum()
    }
}

/// How many windows of the process `pid` are in `node`.
fn with_pid(node: &Node, pid: i32) -> usize {
    if node.nodes.is_empty() {
        usize::from(node.pid == Some(pid))
    } else {
        node.nodes.iter().map(|n| with_pid(n, pid)).sum()
    }
}

/// `now` in the order that `before` had, and what is new at the end.
///
/// The compositor's own order turns as `scratchpad show` cycles through it.
/// A mark that moved under the pointer would be the wrong one.
pub(super) fn in_order(before: &[PutAway], mut now: Vec<PutAway>) -> Vec<PutAway> {
    let place = |p: &PutAway| before.iter().position(|b| b.con_id == p.con_id);
    now.sort_by_key(|p| place(p).unwrap_or(usize::MAX));
    now
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn node(extra: Value) -> Value {
        let rect = json!({"x": 0, "y": 0, "width": 100, "height": 100});
        let mut base = json!({
            "id": 1, "type": "con", "border": "none", "current_border_width": 0,
            "layout": "none", "orientation": "none", "rect": rect, "window_rect": rect,
            "deco_rect": rect, "geometry": rect, "urgent": false, "focused": false,
            "focus": [], "nodes": [], "floating_nodes": [], "sticky": false,
        });
        (base.as_object_mut().unwrap()).extend(extra.as_object().unwrap().clone());
        base
    }

    /// A floating window; `extra` over it.
    fn window(id: i64, app: &str, extra: Value) -> Value {
        let mut w = json!({"id": id, "type": "floating_con", "app_id": app, "pid": id,
            "name": format!("{app} {id}"), "scratchpad_state": "fresh"});
        (w.as_object_mut().unwrap()).extend(extra.as_object().unwrap().clone());
        node(w)
    }

    fn at(x: i32) -> Value {
        json!({"rect": {"x": x, "y": 0, "width": 100, "height": 100}})
    }

    /// Workspace 1 shows and 2 does not.
    fn read_with(
        hidden: Vec<Value>,
        one: Vec<Value>,
        tiles: Vec<Value>,
        two: Vec<Value>,
    ) -> Vec<PutAway> {
        let ws = |name: &str, tiles: Vec<Value>, floating: Vec<Value>| {
            node(
                json!({"type": "workspace", "name": name, "nodes": tiles, "floating_nodes": floating}),
            )
        };
        let out = |name: &str, nodes: Vec<Value>| {
            node(json!({"type": "output", "name": name, "nodes": nodes}))
        };
        let root: Node = serde_json::from_value(node(json!({"type": "root", "nodes": [
            out("__i3", vec![ws("__i3_scratch", vec![], hidden)]),
            out("eDP-1", vec![ws("1", tiles, one), ws("2", vec![], two)]),
        ]})))
        .unwrap();
        let info = |num: i32, visible| WorkspaceInfo {
            id: num.into(),
            num,
            name: num.to_string(),
            output: "eDP-1".into(),
            focused: visible,
            urgent: false,
            visible,
        };
        read(&root, &[info(1, true), info(2, false)])
    }

    #[test]
    fn an_empty_scratchpad_is_an_empty_list() {
        let plain = window(5, "calc", json!({"scratchpad_state": "none"}));
        assert_eq!(read_with(vec![], vec![plain], vec![], vec![]), []);
    }

    #[test]
    fn a_hidden_window_comes_to_the_screen_that_was_pressed() {
        let all = read_with(
            vec![window(5, "notes", json!({"urgent": true}))],
            vec![],
            vec![],
            vec![],
        );
        let [w] = &all[..] else { panic!("{all:?}") };
        assert_eq!((w.app.as_str(), w.title.as_str()), ("notes", "notes 5"));
        assert_eq!((&w.place, w.urgent, w.windows), (&Place::Hidden, true, 1));
        assert_eq!(
            w.press_command(Some("DP-1")),
            "focus output \"DP-1\"; [con_id=5] scratchpad show"
        );
        // A name that could end the quote is left out.
        assert_eq!(
            w.press_command(Some("a\"; exit")),
            "[con_id=5] scratchpad show"
        );
    }

    #[test]
    fn one_you_can_see_goes_away_on_any_screen() {
        // Without the focus, and beside another floating window.
        let all = read_with(
            vec![],
            vec![window(5, "notes", at(0)), window(6, "calc", at(100))],
            vec![],
            vec![],
        );
        assert!(all.iter().all(PutAway::in_sight), "{all:?}");
        assert_eq!(
            all[0].press_command(Some("DP-1")),
            "[con_id=5] move scratchpad"
        );
    }

    #[test]
    fn one_under_another_window_comes_to_the_front() {
        let all = read_with(
            vec![],
            vec![window(5, "notes", at(0)), window(6, "calc", at(50))],
            vec![],
            vec![],
        );
        assert_eq!(all[0].press(), Press::Raise);
        assert_eq!(all[0].press_command(Some("DP-1")), "[con_id=5] focus");
        assert_eq!(all[1].press(), Press::PutAway, "the one on top");
        // Something fullscreen lies over it as well.
        let full = node(json!({"id": 9, "app_id": "film", "pid": 9, "fullscreen_mode": 1}));
        let all = read_with(
            vec![],
            vec![window(5, "notes", json!({}))],
            vec![full],
            vec![],
        );
        assert_eq!(all[0].press(), Press::Raise);
    }

    #[test]
    fn the_window_with_the_focus_is_in_sight() {
        let mut lower = at(0);
        lower["focused"] = json!(true);
        let all = read_with(
            vec![],
            vec![window(5, "notes", lower), window(6, "calc", at(50))],
            vec![],
            vec![],
        );
        assert_eq!(all[0].press(), Press::PutAway);
    }

    #[test]
    fn one_left_on_another_workspace_comes_here() {
        let all = read_with(vec![], vec![], vec![], vec![window(5, "notes", json!({}))]);
        assert_eq!(all[0].place, Place::Elsewhere);
        assert_eq!(all[0].press_command(None), "[con_id=5] scratchpad show");
    }

    #[test]
    fn tiling_shows_a_hidden_window_first() {
        let all = read_with(
            vec![window(5, "notes", json!({}))],
            vec![window(6, "calc", json!({}))],
            vec![],
            vec![],
        );
        assert_eq!(
            all[0].tile_command(None),
            "[con_id=5] scratchpad show; [con_id=5] floating disable"
        );
        assert_eq!(
            all[1].tile_command(Some("DP-1")),
            "[con_id=6] floating disable"
        );
        assert_eq!(all[0].close_command(), "[con_id=5] kill");
    }

    #[test]
    fn a_container_of_several_is_one_entry_with_the_window_used_last() {
        let inner = |id: i64| {
            node(
                json!({"id": id, "app_id": "term", "pid": id, "name": format!("t{id}"), "scratchpad_state": "fresh", "urgent": id == 21}),
            )
        };
        let group = node(
            json!({"id": 20, "type": "floating_con", "layout": "splith", "scratchpad_state": "fresh",
            "focus": [22, 21], "nodes": [inner(21), inner(22)]}),
        );
        let all = read_with(vec![group], vec![], vec![], vec![]);
        let [w] = &all[..] else { panic!("{all:?}") };
        assert_eq!((w.con_id, w.window, w.windows, w.urgent), (20, 22, 2, true));
    }

    #[test]
    fn a_process_with_a_window_elsewhere_names_no_entry() {
        let of = |id: i64, pid: i32| window(id, "web", json!({"pid": pid}));
        let all = read_with(vec![of(5, 70), of(6, 80)], vec![], vec![of(7, 70)], vec![]);
        assert_eq!((all[0].pid, all[1].pid), (None, Some(80)));
    }

    #[test]
    fn a_mark_keeps_its_place_and_a_new_one_comes_last() {
        let list = |ids: &[i64]| {
            read_with(
                ids.iter().map(|id| window(*id, "a", json!({}))).collect(),
                vec![],
                vec![],
                vec![],
            )
        };
        let ids = |l: Vec<PutAway>| l.iter().map(|w| w.con_id).collect::<Vec<_>>();
        // `scratchpad show` turned the compositor's list round.
        assert_eq!(
            ids(in_order(&list(&[1, 2, 3]), list(&[3, 4, 1, 2]))),
            [1, 2, 3, 4]
        );
        assert_eq!(ids(in_order(&list(&[1, 2, 3]), list(&[3, 1]))), [1, 3]);
        assert_eq!(ids(in_order(&[], list(&[7, 5]))), [7, 5]);
    }
}
