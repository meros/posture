//! The installed apps: the name and the icon behind a window's `app_id`.

use std::collections::HashMap;

use gio::prelude::*;

/// Name and icon per app, by the ids a window may give.
pub type Apps = HashMap<String, (String, String)>;

/// The installed apps, by desktop file name.
pub fn installed() -> Apps {
    let mut apps = Apps::new();
    for app in gio::AppInfo::all() {
        let Some(id) = app.id() else { continue };
        let id = id.trim_end_matches(".desktop").to_lowercase();
        let icon = app
            .icon()
            .and_then(|i| IconExt::to_string(&i))
            .map(|s| s.to_string())
            .unwrap_or_default();
        let entry = (app.name().to_string(), icon);
        // `org.mozilla.firefox` also answers to `firefox`, unless something
        // is called just that.
        if let Some((_, tail)) = id.rsplit_once('.') {
            apps.entry(tail.to_string())
                .or_insert_with(|| entry.clone());
        }
        apps.insert(id, entry);
    }
    apps
}

/// The name and the icon for a window's `app_id`.
pub fn of(apps: &Apps, app_id: &str) -> (String, String) {
    let id = app_id.to_lowercase();
    let tail = id.rsplit('.').next().unwrap_or(&id);
    if let Some(found) = apps.get(&id).or_else(|| apps.get(tail)) {
        return found.clone();
    }
    // Not installed: its own word for itself, and an icon of that name if
    // the theme has one.
    let word = app_id.rsplit('.').next().unwrap_or(app_id);
    let mut chars = word.chars();
    let name = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    (name, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_named_by_its_app_or_by_its_own_word() {
        let firefox = ("Firefox".to_string(), "firefox-icon".to_string());
        let apps = Apps::from([
            ("org.mozilla.firefox".to_string(), firefox.clone()),
            ("firefox".to_string(), firefox.clone()),
        ]);
        assert_eq!(of(&apps, "org.mozilla.Firefox"), firefox);
        assert_eq!(of(&apps, "firefox"), firefox);
        // Not installed.
        assert_eq!(of(&apps, "com.example.notes").0, "Notes");
        assert_eq!(of(&apps, "").0, "");
    }
}
