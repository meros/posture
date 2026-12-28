//! The chat apps the bar's Messages cluster knows.

use serde::{Deserialize, Serialize};

use posture_base_core::clients::{Client, built_in};

/// One chat app: a new one, or a change to one Posture knows
/// (`posture_base_core::clients::built_in`), which keeps what is left out here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ChatApp {
    /// `slack`, `teams`, `discord` and `telegram` are the known ones.
    pub id: String,
    /// What the tooltip calls it. The id for a new app without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its windows: a Wayland `app_id` or an X11 class, whole, or the start
    /// of one when it ends in `-`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<Vec<String>>,
    /// What the id of its tray icon starts with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tray: Option<Vec<String>>,
    /// Words in the sender's name or desktop entry of its notifications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notifications: Option<Vec<String>>,
    /// The desktop files that start it, without `.desktop`, the preferred
    /// one first; a `-` at the end as for `windows`. The first that is
    /// installed also gives the icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop: Option<Vec<String>>,
}

/// The Messages cluster's list. `bar.messages` says whether it shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Messages {
    #[serde(default)]
    pub apps: Vec<ChatApp>,
}

impl Messages {
    /// The known apps with these changes, then the new ones in this order.
    pub fn clients(&self) -> Vec<Client> {
        let mut clients = built_in();
        for app in &self.apps {
            let at = clients
                .iter()
                .position(|c| c.id == app.id)
                .unwrap_or_else(|| {
                    clients.push(Client {
                        id: app.id.clone(),
                        name: app.id.clone(),
                        window_ids: Vec::new(),
                        sni_prefixes: Vec::new(),
                        notify_names: Vec::new(),
                        desktop_ids: Vec::new(),
                    });
                    clients.len() - 1
                });
            let client = &mut clients[at];
            // The matchers compare in lowercase; a desktop file's name is a
            // file's name.
            let lower = |list: &[String]| list.iter().map(|s| s.to_lowercase()).collect();
            if let Some(name) = &app.name {
                client.name = name.clone();
            }
            if let Some(windows) = &app.windows {
                client.window_ids = lower(windows);
            }
            if let Some(tray) = &app.tray {
                client.sni_prefixes = lower(tray);
            }
            if let Some(notifications) = &app.notifications {
                client.notify_names = lower(notifications);
            }
            if let Some(desktop) = &app.desktop {
                client.desktop_ids = desktop.clone();
            }
        }
        clients
    }

    /// Drop an app without an id, and empty words: one of those is in every
    /// notification and starts every tray id.
    pub(super) fn sanitized(self) -> Messages {
        let words = |list: Option<Vec<String>>| {
            list.map(|l| l.into_iter().filter(|s| !s.trim().is_empty()).collect())
        };
        Messages {
            apps: self
                .apps
                .into_iter()
                .filter(|app| !app.id.trim().is_empty())
                .map(|app| ChatApp {
                    name: app.name.filter(|n| !n.trim().is_empty()),
                    windows: words(app.windows),
                    tray: words(app.tray),
                    notifications: words(app.notifications),
                    desktop: words(app.desktop),
                    ..app
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(json: serde_json::Value) -> Messages {
        serde_json::from_value::<Messages>(json)
            .unwrap()
            .sanitized()
    }

    #[test]
    fn a_known_app_keeps_what_the_entry_leaves_out() {
        let file = "chrome-cifhbcnohmdccbgoicgdjpfamggdegmo-Profile_1";
        let list = messages(serde_json::json!({"apps": [{"id": "teams", "desktop": [file]}]}));
        let clients = list.clients();
        let known = built_in();
        assert_eq!(clients.len(), known.len());
        for (now, before) in clients.iter().zip(&known) {
            if now.id == "teams" {
                assert_eq!(now.desktop_ids, [file]);
                assert_eq!(now.window_ids, before.window_ids);
                assert_eq!(now.name, "Teams");
            } else {
                assert_eq!(now, before);
            }
        }
    }

    #[test]
    fn a_new_app_comes_last_and_matches_its_windows() {
        let list = messages(serde_json::json!({"apps": [{
            "id": "messenger",
            "name": "Messenger",
            "windows": ["chrome-www.Messenger.com__-"],
            "notifications": ["messenger", ""],
            "desktop": ["messenger-pwa"],
        }, {"id": " "}]}));
        let clients = list.clients();
        assert_eq!(clients.len(), built_in().len() + 1);
        let new = clients.last().unwrap();
        assert_eq!(
            (new.id.as_str(), new.name.as_str()),
            ("messenger", "Messenger")
        );
        // The `app_id` Chrome gives `--app=https://www.messenger.com/`.
        let owns = |app_id| new.owns_window(Some(app_id), None, None);
        assert!(owns("chrome-www.messenger.com__-Default"));
        // A tab of the site in a browser window is not the app.
        assert!(!owns("google-chrome"));
        assert_eq!(new.notify_names, ["messenger"]);
        assert_eq!(messages(serde_json::json!({})).clients(), built_in());
    }
}
