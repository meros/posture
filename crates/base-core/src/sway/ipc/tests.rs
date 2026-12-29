//! The order of sockets and commands, and the tree as our types.

use std::path::PathBuf;
use std::time::SystemTime;

use swayipc::Node;

use super::bindings::panel_words;
use super::command::{names_sway, ordered_worker_loop_with};
use super::connect::{first_live, order_candidates};
use super::keyboard::short_layout_code;
use super::read::{
    WL_MIRROR, focused_fullscreen, fullscreen_on_focused_output, index_tree, mirrored,
    workspace_infos,
};
use super::*;

#[test]
fn only_sway_is_taken_for_sway() {
    assert!(names_sway("1.12.0"));
    assert!(names_sway("0.6.2 (based on sway 1.12.0)"));
    assert!(names_sway("swayfx version 0.6.2"));
    assert!(!names_sway("poise 0.9.0"));
    assert!(!names_sway(""));
}

#[test]
fn panel_words_reads_only_our_nop() {
    assert_eq!(
        panel_words("nop posture toggle"),
        Some(vec!["toggle".into()])
    );
    assert_eq!(
        panel_words("nop posture pin region"),
        Some(vec!["pin".into(), "region".into()])
    );
    assert_eq!(panel_words("nop posture"), Some(vec![]));
    assert_eq!(
        panel_words("nop posture osd --caps-lock; mode default"),
        Some(vec!["osd".into(), "--caps-lock".into()])
    );
    assert_eq!(panel_words("exec posture toggle"), None);
    assert_eq!(panel_words("nop"), None);
    assert_eq!(panel_words("nop something else"), None);
    assert_eq!(panel_words("workspace 1"), None);
}

use serde_json::{Value, json};

/// Minimal valid node JSON with `extra` merged over it — swayipc's
/// `Node` is `#[non_exhaustive]`, so fixtures go through serde like the
/// real replies do.
fn node(extra: Value) -> Value {
    let rect = json!({"x": 0, "y": 0, "width": 0, "height": 0});
    let mut base = json!({
        "id": 1,
        "type": "con",
        "border": "none",
        "current_border_width": 0,
        "layout": "splith",
        "orientation": "none",
        "rect": rect,
        "window_rect": rect,
        "deco_rect": rect,
        "geometry": rect,
        "urgent": false,
        "focused": false,
        "focus": [],
        "floating_nodes": [],
        "sticky": false,
    });
    let Value::Object(extra) = extra else {
        panic!("extra must be an object")
    };
    base.as_object_mut().unwrap().extend(extra);
    base
}

fn tree(v: Value) -> Node {
    serde_json::from_value(v).expect("valid node fixture")
}

fn workspace_reply(v: Value) -> Vec<swayipc::Workspace> {
    serde_json::from_value(v).expect("valid workspace fixture")
}

/// Root → one output → two workspaces; "1" holds a tiled kitty and a
/// floating pavucontrol, "2" holds a firefox.
fn contract() -> Node {
    tree(node(json!({
        "type": "root",
        "nodes": [node(json!({
            "type": "output",
            "name": "eDP-1",
            "nodes": [
                node(json!({
                    "type": "workspace",
                    "name": "1",
                    "num": 1,
                    "nodes": [node(json!({
                        "id": 10, "pid": 100, "name": "kitty", "focused": true,
                    }))],
                    "floating_nodes": [node(json!({
                        "id": 11, "type": "floating_con", "pid": 101,
                        "name": "pavucontrol",
                    }))],
                })),
                node(json!({
                    "type": "workspace",
                    "name": "2",
                    "num": 2,
                    "nodes": [node(json!({
                        "id": 12, "pid": 102, "name": "firefox",
                    }))],
                })),
            ],
        }))],
    })))
}

#[test]
fn pid_map_covers_tiled_and_floating_views() {
    let pids = index_tree(&contract());
    assert_eq!(pids.get(&100).map(String::as_str), Some("1"));
    assert_eq!(pids.get(&101).map(String::as_str), Some("1"));
    assert_eq!(pids.get(&102).map(String::as_str), Some("2"));
    assert_eq!(pids.len(), 3);
}

#[test]
fn scratchpad_views_stay_out_of_the_pid_map() {
    let root = tree(node(json!({
        "type": "root",
        "nodes": [node(json!({
            "type": "output",
            "name": "__i3",
            "nodes": [node(json!({
                "type": "workspace",
                "name": "__i3_scratch",
                "floating_nodes": [node(json!({"pid": 200, "name": "stash"}))],
            }))],
        }))],
    })));
    assert!(index_tree(&root).is_empty());
}

#[test]
fn fullscreen_flag_follows_the_focused_node_only() {
    // The contract tree's focused kitty is not fullscreen.
    assert!(!focused_fullscreen(&contract()));

    let fs = |focused: bool, mode: u8| {
        tree(node(json!({
            "type": "root",
            "nodes": [node(json!({
                "type": "workspace",
                "name": "1",
                "nodes": [node(json!({
                    "id": 10, "pid": 100, "name": "mpv",
                    "focused": focused, "fullscreen_mode": mode,
                }))],
            }))],
        })))
    };
    assert!(focused_fullscreen(&fs(true, 1)));
    // Global fullscreen counts too.
    assert!(focused_fullscreen(&fs(true, 2)));
    // Fullscreen but not focused: the OSD may still use the bar.
    assert!(!focused_fullscreen(&fs(false, 1)));
    assert!(!focused_fullscreen(&fs(true, 0)));
}

fn ws(name: &str, output: &str, focused: bool, visible: bool) -> WorkspaceInfo {
    WorkspaceInfo {
        id: 0,
        num: name.parse().unwrap_or(-1),
        name: name.into(),
        output: output.into(),
        focused,
        urgent: false,
        visible,
    }
}

/// Two outputs; workspace 1 on eDP-1, 2 and 3 on DP-1 (2 visible). The
/// fullscreen view sits on `on` with `mode`.
fn two_outputs(on: &str, mode: u8) -> Node {
    let view = |ws: &str, id: i64| {
        let mode = if ws == on { mode } else { 0 };
        node(json!({ "id": id, "pid": id, "name": "v", "fullscreen_mode": mode }))
    };
    let workspace = |name: &str, id: i64| {
        node(json!({ "type": "workspace", "name": name, "nodes": [view(name, id)] }))
    };
    tree(node(json!({
        "type": "root",
        "nodes": [
            node(json!({ "type": "output", "name": "eDP-1",
                         "rect": {"x": 0, "y": 0, "width": 1920, "height": 1200},
                         "nodes": [workspace("1", 10)] })),
            node(json!({ "type": "output", "name": "DP-1",
                         "rect": {"x": 1920, "y": 0, "width": 2560, "height": 1440},
                         "nodes": [workspace("2", 20), workspace("3", 30)] })),
        ],
    })))
}

#[test]
fn fullscreen_counts_on_the_focused_output_only_and_only_where_visible() {
    let focused_on_edp = [
        ws("1", "eDP-1", true, true),
        ws("2", "DP-1", false, true),
        ws("3", "DP-1", false, false),
    ];
    assert!(fullscreen_on_focused_output(
        &two_outputs("1", 1),
        &focused_on_edp
    ));
    // A video fullscreen on the other screen does not quiet this one.
    assert!(!fullscreen_on_focused_output(
        &two_outputs("2", 1),
        &focused_on_edp
    ));
    // Global fullscreen covers every output.
    assert!(fullscreen_on_focused_output(
        &two_outputs("2", 2),
        &focused_on_edp
    ));

    let focused_on_dp = [
        ws("1", "eDP-1", false, true),
        ws("2", "DP-1", true, true),
        ws("3", "DP-1", false, false),
    ];
    assert!(fullscreen_on_focused_output(
        &two_outputs("2", 1),
        &focused_on_dp
    ));
    // Workspace 3 is on the focused output but not showing.
    assert!(!fullscreen_on_focused_output(
        &two_outputs("3", 1),
        &focused_on_dp
    ));
    assert!(!fullscreen_on_focused_output(
        &two_outputs("2", 0),
        &focused_on_dp
    ));
}

#[test]
fn overlapping_outputs_or_wl_mirror_count_as_mirrored() {
    assert!(!mirrored(&two_outputs("1", 0)));
    let same_place = tree(node(json!({
        "type": "root",
        "nodes": [
            node(json!({ "type": "output", "name": "eDP-1",
                         "rect": {"x": 0, "y": 0, "width": 1920, "height": 1200} })),
            node(json!({ "type": "output", "name": "HDMI-A-1",
                         "rect": {"x": 0, "y": 0, "width": 1920, "height": 1080} })),
        ],
    })));
    assert!(mirrored(&same_place));
    let wl_mirror = tree(node(json!({
        "type": "root",
        "nodes": [node(json!({ "type": "output", "name": "HDMI-A-1",
            "nodes": [node(json!({ "type": "workspace", "name": "9",
                "nodes": [node(json!({ "id": 5, "app_id": WL_MIRROR }))] }))] }))],
    })));
    assert!(mirrored(&wl_mirror));
}

#[test]
fn workspace_reply_maps_fields_through() {
    let rect = json!({"x": 0, "y": 0, "width": 0, "height": 0});
    let infos = workspace_infos(workspace_reply(json!([
        {
            "id": 1, "num": 1, "name": "1", "visible": true, "focused": true,
            "urgent": false, "rect": rect, "output": "eDP-1",
        },
        {
            // Named workspace: sway reports num -1.
            "id": 2, "num": -1, "name": "mail", "visible": false,
            "focused": false, "urgent": true, "rect": rect, "output": "DP-3",
        },
    ])));
    assert_eq!(
        infos,
        vec![
            WorkspaceInfo {
                id: 1,
                num: 1,
                name: "1".into(),
                output: "eDP-1".into(),
                focused: true,
                urgent: false,
                visible: true,
            },
            WorkspaceInfo {
                id: 2,
                num: -1,
                name: "mail".into(),
                output: "DP-3".into(),
                focused: false,
                urgent: true,
                visible: false,
            },
        ]
    );
}

#[test]
fn candidates_try_the_environment_then_the_newest_socket() {
    let t = |secs| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    let env = vec![PathBuf::from("/run/user/1000/sway-ipc.1000.100.sock")];
    let found = vec![
        (
            t(10),
            PathBuf::from("/run/user/1000/sway-ipc.1000.100.sock"),
        ),
        (
            t(20),
            PathBuf::from("/run/user/1000/sway-ipc.1000.300.sock"),
        ),
        (
            t(15),
            PathBuf::from("/run/user/1000/sway-ipc.1000.200.sock"),
        ),
    ];
    assert_eq!(
        order_candidates(env, found),
        vec![
            // The stale environment path goes first and only once...
            PathBuf::from("/run/user/1000/sway-ipc.1000.100.sock"),
            // ...then the live sockets, newest sway first.
            PathBuf::from("/run/user/1000/sway-ipc.1000.300.sock"),
            PathBuf::from("/run/user/1000/sway-ipc.1000.200.sock"),
        ]
    );
}

#[test]
fn short_layout_codes_cover_common_xkb_names() {
    assert_eq!(short_layout_code("Swedish"), "SE");
    assert_eq!(short_layout_code("Swedish (Dvorak)"), "SE");
    assert_eq!(short_layout_code("English (US)"), "US");
    assert_eq!(short_layout_code("English (UK)"), "GB");
    assert_eq!(short_layout_code("German"), "DE");
    assert_eq!(short_layout_code("Icelandic"), "IC");
}

#[test]
fn ordered_queue_runs_commands_in_strict_fifo_order() {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
    let handle = std::thread::spawn(move || {
        let mut log = Vec::<String>::new();
        ordered_worker_loop_with(rx, &mut log, |log, cmd| log.push(cmd.to_string()));
        log
    });

    tx.send(vec!["workspace_transform \"1\" 1 1 0 0".into()])
        .unwrap();
    tx.send(vec![
        "workspace_transform \"1\" 0.965 0.82 0 0".into(),
        "workspace_transform \"1\" 1 1 0 0".into(),
    ])
    .unwrap();
    drop(tx);

    let log = handle
        .join()
        .expect("worker drains queued commands and exits on drop");
    assert_eq!(
        log,
        vec![
            "workspace_transform \"1\" 1 1 0 0",
            "workspace_transform \"1\" 0.965 0.82 0 0",
            "workspace_transform \"1\" 1 1 0 0",
        ]
    );
}

/// The environment can name the compositor of the login before: its socket is
/// gone, or lies there with nobody behind it.
#[test]
fn the_socket_is_the_one_somebody_answers_on() {
    let dir = std::env::temp_dir().join(format!("posture-live-socket-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name);
    drop(std::os::unix::net::UnixListener::bind(path("dead")).unwrap());
    let _live = std::os::unix::net::UnixListener::bind(path("live")).unwrap();

    let found = first_live(vec![path("gone"), path("dead"), path("live")]);
    let none = first_live(vec![path("gone"), path("dead")]);
    std::fs::remove_dir_all(&dir).unwrap();

    assert_eq!(found.unwrap().0, path("live"));
    assert!(none.is_err());
}
