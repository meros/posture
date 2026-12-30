//! The windows that the compositor keeps out of shares (Poise's
//! `poise_private`). swayipc's `Node` drops the field, so this reads the
//! tree as the compositor sends it. Sway has no such windows.

use std::collections::HashSet;

/// The private windows now, by identifier; `None` when the compositor does
/// not say. Blocks on its socket.
pub fn read() -> Option<HashSet<String>> {
    super::ipc::tree_json()
        .inspect_err(|e| log::info!("private windows: {e}"))
        .ok()
        .map(|tree| windows(&tree))
}

/// The private windows of a tree, by identifier.
pub fn windows(tree: &serde_json::Value) -> HashSet<String> {
    let mut found = HashSet::new();
    find(tree, &mut found);
    found
}

/// The identifiers of the windows that say `poise_private`, whatever its
/// value: a level this build does not know is private too.
fn find(node: &serde_json::Value, out: &mut HashSet<String>) {
    let says = node.get("poise_private").is_some_and(|v| !v.is_null());
    if says && let Some(id) = node["foreign_toplevel_identifier"].as_str() {
        out.insert(id.to_string());
    }
    for list in ["nodes", "floating_nodes"] {
        for child in node[list].as_array().into_iter().flatten() {
            find(child, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn private_windows_are_found_wherever_they_are() {
        let view = |id: &str, private: serde_json::Value| {
            json!({"foreign_toplevel_identifier": id, "poise_private": private,
                "nodes": [], "floating_nodes": []})
        };
        let ws = json!({
            "nodes": [view("p-1", json!("on")), view("p-3", json!(null))],
            "floating_nodes": [view("p-2", json!("a level to come"))],
        });
        assert_eq!(
            windows(&json!({"nodes": [ws]})),
            HashSet::from(["p-1".into(), "p-2".into()])
        );
    }
}
