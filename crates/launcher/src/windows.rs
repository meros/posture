//! The open windows the launcher offers: "Go to" rows above an app that is
//! already running, and every window of an app on Tab.
//!
//! Both read sway's tree over IPC, so both run on a worker (`run_search`,
//! `show_windows_of`), never on a keystroke's frame.

use posture_base_core::sway::put_away;
use posture_jump::jump::scene::{self, Window, WindowTarget, workspaces_in_order};
use posture_system::apps::{own_word, same_name};
use swayipc::Node;

use crate::elephant::SearchResult;

use super::{MAX_WINDOW_ROWS, WINDOW_PROVIDER};

/// Rich open-window metadata for CinemaScope's panoramic deck and 1:1 Spatial
/// Zoom (backed by `jump::scene::window_targets` and `put_away_targets`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowEntry {
    pub con_id: i64,
    pub toplevel_id: Option<String>,
    pub app_id: String,
    pub app_name: String,
    /// A name in the icon theme, or a file.
    pub app_icon: String,
    pub title: String,
    /// `put_away::WORKSPACE` for one that is out of sight in the scratchpad.
    pub workspace: String,
    pub output: String,
    pub local_rect: (i32, i32, i32, i32),
    pub output_size: (i32, i32),
}

impl WindowEntry {
    fn from_target(t: WindowTarget, app: Option<&SearchResult>) -> Self {
        let (app_name, app_icon) = match app {
            Some(app) => (app.text.clone(), app.icon.clone()),
            None => (own_word(&t.window.app), t.window.app.to_lowercase()),
        };
        Self {
            con_id: t.window.con_id,
            toplevel_id: t.window.id,
            app_id: t.window.app,
            app_name,
            app_icon,
            title: t.title,
            workspace: t.workspace,
            output: t.output,
            local_rect: t.local_rect,
            output_size: t.output_size,
        }
    }
}

/// Parse the Sway container id from a `WINDOW_PROVIDER` result identifier
/// (`"<con_id> <toplevel_id>"`).
pub fn parse_con_id(identifier: &str) -> Option<i64> {
    identifier.split_whitespace().next()?.parse().ok()
}

/// Every window there is, with its workspace and title: the ones on a
/// workspace, then the ones that are put away.
fn every_window(tree: &Node) -> impl Iterator<Item = (Window, String, String)> {
    (scene::all_windows(tree).into_iter())
        .chain(scene::put_away_windows(tree))
        .filter(|(w, _, _)| w.id.is_some())
}

/// The windows already open for the best application match, as rows. Their
/// identifier is `<con_id> <foreign toplevel identifier>`: the first to go
/// there, the second to show it.
pub(super) fn running_windows<'a>(
    query: &str,
    mut apps: impl Iterator<Item = &'a SearchResult>,
) -> Vec<SearchResult> {
    let app = apps.next();
    let names = app.map(app_names).unwrap_or_default();
    let words = title_words(query);
    if names.is_empty() && words.is_empty() {
        return Vec::new();
    }
    let Some(tree) = posture_base_core::sway::ipc::connect()
        .ok()
        .and_then(|mut c| c.get_tree().ok())
    else {
        return Vec::new();
    };
    window_rows(&tree, &words, app, crate::apps::of_window)
}

/// [`running_windows`], from what was read: the compositor's tree, and
/// `installed`, the app a window's app_id belongs to.
fn window_rows(
    tree: &Node,
    words: &[String],
    app: Option<&SearchResult>,
    installed: impl Fn(&str) -> Option<SearchResult>,
) -> Vec<SearchResult> {
    // Going to the window one is in does nothing, and as the first row it
    // would take Enter from the app itself.
    let front = scene::front_window(tree);
    let windows: Vec<_> = every_window(tree)
        .filter(|(w, _, _)| Some(w.con_id) != front)
        .collect();
    // A window whose title has the query in it comes first: that is the one
    // being asked for by name. Then the windows of the app that matched.
    let by_title = windows
        .iter()
        .filter(|(_, _, title)| title_matches(words, title));
    let by_app = windows.iter().filter(|(w, _, title)| {
        !title_matches(words, title) && app.is_some_and(|a| is_app_of(a, &w.app))
    });
    by_title
        .chain(by_app)
        .take(MAX_WINDOW_ROWS)
        .map(|(w, ws, title)| {
            let of = app
                .filter(|a| is_app_of(a, &w.app))
                .cloned()
                .or_else(|| installed(&w.app));
            window_result(w, ws, title, of.as_ref())
        })
        .collect()
}

/// The words a window title has to contain, lowercased. None for a query
/// under two characters, which would match nearly every title.
fn title_words(query: &str) -> Vec<String> {
    let query = query.trim().to_lowercase();
    if query.chars().count() < 2 {
        return Vec::new();
    }
    query.split_whitespace().map(str::to_string).collect()
}

/// Whether every query word is in the title, in any case.
fn title_matches(words: &[String], title: &str) -> bool {
    if words.is_empty() {
        return false;
    }
    let title = title.to_lowercase();
    words.iter().all(|w| title.contains(w.as_str()))
}

/// What an application result could be called as a window's app_id: its
/// desktop entry and its icon name, lowercased, without `.desktop`.
fn app_names(result: &SearchResult) -> Vec<String> {
    let mut names = Vec::new();
    for raw in [&result.identifier, &result.icon] {
        let base = raw.rsplit('/').next().unwrap_or(raw);
        let name = base.strip_suffix(".desktop").unwrap_or(base).to_lowercase();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Whether one of `app`'s names is `app_id`, by [`same_name`].
pub(crate) fn is_named(app: &SearchResult, app_id: &str) -> bool {
    app_names(app).iter().any(|n| same_name(n, app_id))
}

/// Whether `app` is the application a window with `app_id` is of.
fn is_app_of(app: &SearchResult, app_id: &str) -> bool {
    is_named(app, app_id) || crate::apps::owns_window(&app.identifier, app_id)
}

/// The app ids of every window open now, read once per open on a worker:
/// what the foot's Tab hint is decided from, without a count.
pub(super) fn open_app_ids() -> Vec<String> {
    let Some(tree) = posture_base_core::sway::ipc::connect()
        .ok()
        .and_then(|mut c| c.get_tree().ok())
    else {
        return Vec::new();
    };
    every_window(&tree).map(|(w, _, _)| w.app).collect()
}

/// How many open windows in `open` belong to `app` (for `Tab ▸ N` badges).
pub(super) fn open_window_count(app: &SearchResult, open: &[String]) -> usize {
    open.iter().filter(|id| is_app_of(app, id)).count()
}

/// Every window of the app `app` is a result for, for Tab on its row. Empty
/// when none is open.
pub(super) fn windows_of_app(app: &SearchResult) -> Vec<SearchResult> {
    let names = app_names(app);
    if names.is_empty() {
        return Vec::new();
    }
    let Some(tree) = posture_base_core::sway::ipc::connect()
        .ok()
        .and_then(|mut c| c.get_tree().ok())
    else {
        return Vec::new();
    };
    every_window(&tree)
        .filter(|(w, _, _)| is_app_of(app, &w.app))
        .map(|(w, ws, title)| window_result(&w, &ws, &title, Some(app)))
        .collect()
}

/// The workspaces and the windows in `tree`, both with the put-away ones last.
/// The scratchpad is a workspace here only when one of `wanted` is in it.
fn deck(tree: &Node, wanted: impl Fn(&WindowTarget) -> bool) -> (Vec<String>, Vec<WindowTarget>) {
    let mut workspaces = workspaces_in_order(tree);
    let mut targets = scene::window_targets(tree);
    targets.extend(scene::put_away_targets(tree));
    targets.retain(wanted);
    if targets.iter().any(|t| t.workspace == put_away::WORKSPACE) {
        workspaces.push(put_away::WORKSPACE.to_string());
    }
    (workspaces, targets)
}

/// Snapshot of the workspaces and rich [`WindowEntry`] targets
/// for an application (CinemaScope drilldown on `Tab` from a running app row).
pub(super) fn windows_of_app_entries(app: &SearchResult) -> (Vec<String>, Vec<WindowEntry>) {
    let names = app_names(app);
    if names.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let Some(tree) = posture_base_core::sway::ipc::connect()
        .ok()
        .and_then(|mut c| c.get_tree().ok())
    else {
        return (Vec::new(), Vec::new());
    };
    let (workspaces, targets) = deck(&tree, |t| is_app_of(app, &t.window.app));
    let entries = (targets.into_iter())
        .map(|t| WindowEntry::from_target(t, Some(app)))
        .collect();
    (workspaces, entries)
}

/// Snapshot of the workspaces and every open Sway window,
/// ordered with title/query matches first and an optional `focus_con_id` moved
/// to the front (CinemaScope drilldown on a direct window match or global deck).
pub(super) fn all_window_entries(
    query: &str,
    focus_con_id: Option<i64>,
) -> (Vec<String>, Vec<WindowEntry>) {
    let Some(tree) = posture_base_core::sway::ipc::connect()
        .ok()
        .and_then(|mut c| c.get_tree().ok())
    else {
        return (Vec::new(), Vec::new());
    };
    let words = title_words(query);
    let (workspaces, all) = deck(&tree, |_| true);

    let mut entries: Vec<WindowEntry> = all
        .into_iter()
        .map(|t| {
            let app = crate::apps::of_window(&t.window.app);
            WindowEntry::from_target(t, app.as_ref())
        })
        .collect();

    if !words.is_empty() {
        let mut matched = Vec::new();
        let mut rest = Vec::new();
        for e in entries {
            let hit = title_matches(&words, &e.title)
                || title_matches(&words, &e.app_id)
                || focus_con_id == Some(e.con_id);
            if hit {
                matched.push(e);
            } else {
                rest.push(e);
            }
        }
        // When a specific query matched windows, show those matches cleanly;
        // otherwise keep all open windows so CinemaScope is never blank.
        entries = if matched.is_empty() { rest } else { matched };
    }

    if let Some(con_id) = focus_con_id
        && let Some(pos) = entries.iter().position(|e| e.con_id == con_id)
        && pos > 0
    {
        let target = entries.remove(pos);
        entries.insert(0, target);
    }

    (workspaces, entries)
}

fn window_result(w: &Window, ws: &str, title: &str, app: Option<&SearchResult>) -> SearchResult {
    // Of no installed app: its own word for itself, as its name and as an
    // icon, which a theme may have.
    let name = app.map_or_else(|| own_word(&w.app), |a| a.text.clone());
    let icon = app.map_or(w.app.as_str(), |a| a.icon.as_str());
    let place = if ws == put_away::WORKSPACE {
        "put away".to_string()
    } else {
        format!("open on workspace {ws}")
    };
    SearchResult {
        identifier: format!("{} {}", w.con_id, w.id.clone().unwrap_or_default()),
        text: format!("Go to {}", if title.is_empty() { &w.app } else { title }),
        subtext: format!("{name} \u{00b7} {place}"),
        icon: icon.to_string(),
        provider: WINDOW_PROVIDER.to_string(),
        score: 0,
        actions: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_matches_every_query_word_in_any_case() {
        let words = title_words("dreaded Board");
        assert!(title_matches(
            &words,
            "The dreaded board view · The project - Google Chrome"
        ));
        assert!(!title_matches(&words, "The dreaded list view"));
        assert!(title_matches(
            &title_words("youtube"),
            "(238) YouTube - Google Chrome"
        ));
    }

    #[test]
    fn a_one_letter_query_matches_no_title() {
        assert!(!title_matches(
            &title_words("y"),
            "(238) YouTube - Google Chrome"
        ));
        assert!(!title_matches(&title_words(" "), "anything"));
    }

    fn app(identifier: &str, icon: &str) -> SearchResult {
        SearchResult {
            identifier: identifier.into(),
            text: String::new(),
            subtext: String::new(),
            icon: icon.into(),
            provider: "desktopapplications".into(),
            score: 0,
            actions: Vec::new(),
        }
    }

    /// Workspace 1 with two foot windows and a browser, `front` focused.
    fn desk(front: i64) -> Node {
        desk_and_away(front, &[])
    }

    /// [`desk`], and the windows `away` (id, app, title) in the scratchpad.
    fn desk_and_away(front: i64, away: &[(i64, &str, &str)]) -> Node {
        let rect = serde_json::json!({"x": 0, "y": 0, "width": 1280, "height": 800});
        let node = |extra: serde_json::Value| {
            let mut n = serde_json::json!({
                "id": 0, "type": "con", "focus": [], "nodes": [], "floating_nodes": [],
                "border": "none", "current_border_width": 0, "layout": "none",
                "orientation": "none", "percent": null, "rect": rect, "window_rect": rect,
                "deco_rect": rect, "geometry": rect, "urgent": false, "focused": false,
                "marks": [], "sticky": false,
            });
            for (k, v) in extra.as_object().unwrap() {
                n[k] = v.clone();
            }
            n
        };
        let window = |id: i64, app: &str, title: &str| {
            node(serde_json::json!({
                "id": id, "pid": 1, "app_id": app, "name": title,
                "foreign_toplevel_identifier": format!("t{id}"),
            }))
        };
        let mut focus = vec![10, 11, 12];
        focus.sort_by_key(|id| *id != front);
        let ws = node(serde_json::json!({
            "id": 3, "type": "workspace", "name": "1", "num": 1, "focus": focus,
            "nodes": [
                window(10, "foot", "alice: ~"),
                window(11, "foot", "alice: notes"),
                window(12, "org.mozilla.firefox", "foot, the terminal - Mozilla Firefox"),
            ],
        }));
        let output = node(serde_json::json!({
            "id": 2, "type": "output", "name": "eDP-1", "focus": [3], "nodes": [ws],
        }));
        let away: Vec<_> = away.iter().map(|(i, a, t)| window(*i, a, t)).collect();
        let scratch = node(serde_json::json!({
            "id": 5, "type": "workspace", "name": "__i3_scratch", "floating_nodes": away,
        }));
        let hidden = node(serde_json::json!({
            "id": 4, "type": "output", "name": "__i3", "nodes": [scratch],
        }));
        let root = node(serde_json::json!({
            "id": 1, "type": "root", "name": "root", "focus": [2], "nodes": [hidden, output],
        }));
        serde_json::from_value(root).unwrap()
    }

    fn firefox(app_id: &str) -> Option<SearchResult> {
        let mut row = app("org.mozilla.firefox.desktop", "firefox");
        row.text = "Firefox".into();
        is_app_of(&row, app_id).then_some(row)
    }

    #[test]
    fn the_window_in_front_is_no_place_to_go() {
        let foot = app("foot.desktop", "foot");
        let ids = |front, query: &str| -> Vec<i64> {
            window_rows(&desk(front), &title_words(query), Some(&foot), firefox)
                .iter()
                .filter_map(|r| parse_con_id(&r.identifier))
                .collect()
        };
        assert_eq!(ids(10, "foot"), [12, 11]);
        assert_eq!(ids(11, "foot"), [12, 10]);
        // Neither when it is the title that matches.
        assert_eq!(ids(12, "foot"), [10, 11]);
        assert!(ids(12, "mozilla").iter().all(|id| *id != 12));
    }

    #[test]
    fn a_window_that_is_put_away_is_found_after_the_open_ones() {
        let foot = app("foot.desktop", "foot");
        let tree = desk_and_away(10, &[(20, "foot", "alice: logs"), (21, "calc", "Sums")]);
        let said = |query: &str, app: Option<&SearchResult>| -> Vec<(i64, String)> {
            window_rows(&tree, &title_words(query), app, firefox)
                .into_iter()
                .filter_map(|r| Some((parse_con_id(&r.identifier)?, r.subtext)))
                .collect()
        };
        let foots = said("foot", Some(&foot));
        let ids: Vec<_> = foots.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, [12, 11, 20]);
        assert_eq!(
            said("sums", None),
            [(21, "Calc \u{00b7} put away".to_string())]
        );
    }

    #[test]
    fn the_scratchpad_is_a_place_in_the_deck_only_with_a_window_in_it() {
        let tree = desk_and_away(10, &[(20, "foot", "alice: logs")]);
        let of = |app: &'static str| {
            let (places, windows) = deck(&tree, move |t| t.window.app == app);
            let ids: Vec<_> = windows.iter().map(|t| t.window.con_id).collect();
            (places, ids)
        };
        let (places, ids) = of("foot");
        assert_eq!(places, ["1", put_away::WORKSPACE]);
        assert_eq!(ids, [10, 11, 20]);
        assert_eq!(of("org.mozilla.firefox"), (vec!["1".into()], vec![12]));
    }

    #[test]
    fn a_window_row_has_the_name_and_icon_of_its_own_app() {
        let mut foot = app("foot.desktop", "foot-icon");
        foot.text = "Foot".into();
        let rows = window_rows(&desk(10), &title_words("foot"), Some(&foot), firefox);
        let said: Vec<_> = rows
            .iter()
            .map(|r| (r.subtext.as_str(), r.icon.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("Firefox \u{00b7} open on workspace 1", "firefox"),
                ("Foot \u{00b7} open on workspace 1", "foot-icon"),
            ]
        );
        // Of no installed app: what it calls itself.
        let rows = window_rows(&desk(10), &title_words("mozilla"), None, |_| None);
        assert_eq!(rows[0].icon, "org.mozilla.firefox");
    }

    #[test]
    fn an_application_is_named_by_its_entry_and_its_icon() {
        let names = app_names(&app(
            "/usr/share/applications/org.mozilla.firefox.desktop",
            "firefox",
        ));
        assert_eq!(names, ["org.mozilla.firefox", "firefox"]);
        assert_eq!(
            app_names(&app("Alacritty.desktop", "Alacritty")),
            ["alacritty"]
        );
    }

    #[test]
    fn a_window_matches_by_app_id_or_its_reverse_dns_tail() {
        assert!(same_name("alacritty", "Alacritty"));
        assert!(same_name("org.mozilla.firefox", "firefox"));
        assert!(same_name("firefox", "org.mozilla.firefox"));
        assert!(!same_name("code", "claude"));
    }
}
