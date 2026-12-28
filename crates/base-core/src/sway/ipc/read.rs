//! The compositor's tree as our own types.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use swayipc::{Node, NodeType};

use crate::clients::{ClientWindow, client_for_window};

use super::{OutputInfo, WorkspaceInfo};

/// Every window that belongs to a messaging client, in tree order.
pub(super) fn client_windows(root: &Node) -> Vec<ClientWindow> {
    let mut found = Vec::new();
    crate::sway::tree::for_each(root, |node, workspace| {
        if !matches!(node.node_type, NodeType::Con | NodeType::FloatingCon)
            || !node.nodes.is_empty()
        {
            return;
        }
        let props = node.window_properties.as_ref();
        let Some(client) = client_for_window(
            node.app_id.as_deref(),
            props.and_then(|p| p.class.as_deref()),
            props.and_then(|p| p.instance.as_deref()),
        ) else {
            return;
        };
        let scratchpad = workspace == Some("__i3_scratch");
        found.push(ClientWindow {
            client: &client.id,
            con_id: node.id,
            title: node.name.clone().unwrap_or_default(),
            workspace: workspace
                .filter(|name| !name.starts_with("__"))
                .map(str::to_string),
            focused: node.focused,
            scratchpad,
        });
    });
    found
}

/// A hash of every window's workspace, identity and place: what a live
/// picture of a workspace (`jump::pin`) is built from, and titles left out.
pub(super) fn windows_signature(root: &Node) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    crate::sway::tree::for_each(root, |node, workspace| {
        if let Some(ident) = &node.foreign_toplevel_identifier {
            let r = &node.rect;
            let w = &node.window_rect;
            (
                workspace,
                node.id,
                ident,
                node.visible,
                node.fullscreen_mode,
            )
                .hash(&mut hasher);
            (r.x, r.y, r.width, r.height, w.x, w.y, w.width, w.height).hash(&mut hasher);
        }
    });
    hasher.finish()
}

pub(super) fn workspace_infos(reply: Vec<swayipc::Workspace>) -> Vec<WorkspaceInfo> {
    reply
        .into_iter()
        .map(|w| WorkspaceInfo {
            id: w.id,
            num: w.num,
            name: w.name,
            output: w.output,
            focused: w.focused,
            urgent: w.urgent,
            visible: w.visible,
        })
        .collect()
}

/// The tree's output children, minus sway's `__i3` pseudo-output (which
/// hosts the scratchpad and has no place on any desk).
pub(super) fn output_infos(root: &Node) -> Vec<OutputInfo> {
    root.nodes
        .iter()
        .filter(|n| n.node_type == NodeType::Output)
        .filter_map(|n| {
            let name = n.name.clone().filter(|s| !s.starts_with("__"))?;
            Some(OutputInfo {
                name,
                x: n.rect.x,
                y: n.rect.y,
            })
        })
        .collect()
}

/// Walk the layout tree once, collecting a pid → workspace map.
pub(super) fn index_tree(root: &Node) -> HashMap<i32, String> {
    let mut pids = HashMap::new();
    crate::sway::tree::for_each(root, |node, workspace| {
        // The scratchpad is a pseudo-workspace named __i3_scratch; its
        // views are off screen and must stay out of the task map.
        let workspace = workspace.filter(|name| *name != "__i3_scratch");
        if let (Some(pid), Some(ws)) = (node.pid, workspace) {
            pids.insert(pid, ws.to_string());
        }
    });
    pids
}

/// True when the focused node is fullscreen (`fullscreen_mode` 1 =
/// workspace, 2 = global; sway reports 0/absent otherwise).
pub(super) fn focused_fullscreen(node: &Node) -> bool {
    if node.focused && node.fullscreen_mode.unwrap_or(0) != 0 {
        return true;
    }
    node.nodes
        .iter()
        .chain(&node.floating_nodes)
        .any(focused_fullscreen)
}

/// A view is fullscreen on the output that holds the focused workspace: on
/// a workspace visible there, or anywhere as a global fullscreen. The view
/// need not have focus. The panel, a layer surface, takes the keyboard
/// without entering the tree, and a floating window can sit on top of the
/// fullscreen one; the screen is still showing it.
pub(super) fn fullscreen_on_focused_output(root: &Node, workspaces: &[WorkspaceInfo]) -> bool {
    let Some(output) = workspaces.iter().find(|w| w.focused).map(|w| &w.output) else {
        return false;
    };
    let visible: Vec<&str> = workspaces
        .iter()
        .filter(|w| w.visible && &w.output == output)
        .map(|w| w.name.as_str())
        .collect();
    crate::sway::tree::walk(root, &mut |node, workspace| {
        let view = matches!(node.node_type, NodeType::Con | NodeType::FloatingCon);
        let here = workspace.is_some_and(|w| visible.contains(&w));
        match node.fullscreen_mode.unwrap_or(0) {
            2 if view => std::ops::ControlFlow::Break(()),
            1 if view && here => std::ops::ControlFlow::Break(()),
            _ => std::ops::ControlFlow::Continue(()),
        }
    })
    .is_some()
}

/// wl-mirror's app id: the usual way to mirror an output on sway, which has
/// no mirroring of its own.
pub(super) const WL_MIRROR: &str = "at.yrlf.wl_mirror";

/// Two outputs overlap in the layout, so both show the same pixels (the
/// way to duplicate a display with sway's own configuration), or a
/// wl-mirror window is open.
pub(super) fn mirrored(root: &Node) -> bool {
    let rects: Vec<&swayipc::Rect> = root
        .nodes
        .iter()
        .filter(|n| n.node_type == NodeType::Output)
        .filter(|n| n.name.as_deref().is_some_and(|s| !s.starts_with("__")))
        .map(|n| &n.rect)
        .collect();
    let overlap = |a: &swayipc::Rect, b: &swayipc::Rect| {
        a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
    };
    let overlapping = rects
        .iter()
        .enumerate()
        .any(|(i, a)| rects[i + 1..].iter().any(|b| overlap(a, b)));
    overlapping
        || crate::sway::tree::walk(root, &mut |node, _| {
            if node.app_id.as_deref() == Some(WL_MIRROR) {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            }
        })
        .is_some()
}
