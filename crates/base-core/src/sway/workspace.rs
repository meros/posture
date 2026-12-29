//! What a sway workspace is called, and how to go to it: the labels the bar
//! draws and the keybinding sheet shows, and the
//! command every surface switches with. Shared domain data, so it lives with
//! sway rather than with any one surface that draws it.

use std::collections::BTreeMap;
use std::sync::RwLock;

/// The names the user gave workspaces, by the whole name in the compositor.
static NAMES: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());

/// Use these from now on (the setting `names.workspaces`).
pub fn set_names(names: BTreeMap<String, String>) {
    *NAMES.write().unwrap_or_else(|e| e.into_inner()) = names;
}

fn given(name: &str) -> Option<String> {
    let names = NAMES.read().unwrap_or_else(|e| e.into_inner());
    names.get(name).cloned()
}

/// The label every surface shows for a workspace: the user's, else the name
/// the compositor has.
pub fn label(name: &str) -> String {
    given(name).unwrap_or_else(|| name.to_string())
}

/// Each name mapped to the label the bar draws for it, as one JSON object. Behind
/// `posture workspace-labels NAME...`, for a program that lists workspaces under the
/// names the bar shows.
pub fn labels_json(names: impl IntoIterator<Item = String>) -> serde_json::Value {
    serde_json::Value::Object(
        names
            .into_iter()
            .map(|name| {
                let label = label(&name);
                (name, serde_json::Value::String(label))
            })
            .collect(),
    )
}

/// `posture workspace-labels NAME...`: standalone, no GTK.
pub fn labels_cli(args: impl Iterator<Item = String>) {
    println!("{}", labels_json(args));
}

/// Numbered workspaces switch by number, so "5:web" and a bare "5" resolve
/// to the same target (matches waybar and the sway keybindings);
/// named-only ones by quoted name. The bar's buttons and the popover session
/// rows' focus path (bar/popover.rs) use it.
pub fn switch_command(num: i32, name: &str) -> String {
    if num >= 0 {
        format!("workspace number {num}")
    } else {
        format!("workspace {}", quoted(name))
    }
}

/// `text` as one word of a command, whatever is in it.
pub fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers mean nothing but themselves, whatever name they come with.
    #[test]
    fn a_workspace_is_shown_under_its_own_name() {
        for name in ["1", "10", "2:web", "1:first", "mail"] {
            assert_eq!(label(name), name);
        }
    }

    #[test]
    fn a_name_of_the_users_goes_first() {
        // Names no other test asks for: they share the process.
        set_names(BTreeMap::from([("7:mail".to_string(), "Mail".to_string())]));
        assert_eq!(label("7:mail"), "Mail");
        assert_eq!(label("8:chat"), "8:chat");
    }

    #[test]
    fn switch_command_targets_number_or_quoted_name() {
        assert_eq!(switch_command(5, "5:web"), "workspace number 5");
        assert_eq!(switch_command(-1, "mail"), "workspace \"mail\"");
        assert_eq!(
            switch_command(-1, "we\"ird\\ws"),
            "workspace \"we\\\"ird\\\\ws\""
        );
    }

    #[test]
    fn a_quoted_text_is_one_word() {
        assert_eq!(quoted("3: a \"b\" \\c"), r#""3: a \"b\" \\c""#);
    }

    #[test]
    fn labels_json_maps_each_name_to_its_bar_label() {
        let json = labels_json(["24:web".to_string(), "mail".to_string()]);
        assert_eq!(json["24:web"], "24:web");
        assert_eq!(json["mail"], "mail");
    }
}
